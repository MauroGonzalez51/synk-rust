mod lock;
mod schedule;
#[cfg(test)]
mod tests;
mod watch;

use std::{fs, fs::File, path::PathBuf, time::Instant};

use anyhow::{Context, Result};

use crate::{
    config::{self, Config, ResolvedPair},
    mirror::{self, Outcome, Transfer},
    running::{self, Run, Running},
    state::{self, State},
    status::{self, Health, Status},
    store::JsonFile,
};
use schedule::Schedule;
use watch::{Wake, Watcher};

/// Every file the daemon reads or writes.
struct Files {
    config: JsonFile<Config>,
    state: JsonFile<State>,
    status: JsonFile<Status>,
    running: JsonFile<Running>,
    lock: PathBuf,
}

impl Files {
    fn standard() -> Result<Self> {
        Ok(Self {
            config: config::file()?,
            state: state::file()?,
            status: status::file()?,
            running: running::file()?,
            lock: state::dir()?.join("daemon.lock"),
        })
    }
}

enum Gate {
    /// Go ahead, finishing this interrupted direction if there is one.
    Go(Option<Transfer>),
    /// An rsync from before the restart is still copying this pair.
    StillRunning(u32),
}

struct Daemon {
    // Held for as long as the daemon lives.
    _lock: File,
    config_file: JsonFile<Config>,
    // The config last applied, to ignore reloads that change nothing.
    config: Config,
    state_file: JsonFile<State>,
    state: State,
    status_file: JsonFile<Status>,
    status: Status,
    running_file: JsonFile<Running>,
    // The sync the previous daemon was in the middle of, until its pair runs again.
    interrupted: Option<Run>,
    schedule: Schedule,
    watcher: Watcher,
}

pub fn run() -> Result<()> {
    let mut daemon = Daemon::new(Files::standard()?)?;
    eprintln!("synk: daemon started");
    loop {
        daemon.step()?;
    }
}

impl Daemon {
    fn new(files: Files) -> Result<Self> {
        let lock = lock::acquire(&files.lock)?;
        let config_dir = files
            .config
            .path()
            .parent()
            .context("config path has no parent")?;
        fs::create_dir_all(config_dir)?;
        let mut watcher = Watcher::new()?;
        watcher.watch_dir(config_dir)?;

        let config = files.config.load()?;
        let mut daemon = Self {
            _lock: lock,
            config_file: files.config,
            config: Config::default(),
            state: files.state.load()?,
            state_file: files.state,
            status: files.status.load()?,
            status_file: files.status,
            interrupted: files.running.load()?.current,
            running_file: files.running,
            schedule: Schedule::default(),
            watcher,
        };
        daemon.apply(config);
        if let Some(run) = &daemon.interrupted {
            eprintln!("synk: {}: sync was interrupted, resuming", run.pair);
        }
        eprintln!("synk: watching {} pair(s)", daemon.schedule.len());
        Ok(daemon)
    }

    // Fire due pairs, then sleep until the next change or deadline.
    fn step(&mut self) -> Result<()> {
        self.run_due();
        self.wait_once()
    }

    fn wait_once(&mut self) -> Result<()> {
        let wake = self.watcher.wait(self.schedule.next_deadline())?;
        self.handle(wake);
        Ok(())
    }

    fn handle(&mut self, wake: Wake) {
        match wake {
            Wake::Deadline => {}
            Wake::Rescan => self.schedule.touch_all(Instant::now()),
            Wake::Change(paths) if paths.iter().any(|p| p == self.config_file.path()) => {
                self.reload();
            }
            Wake::Change(paths) => self.schedule.touch(&paths, Instant::now()),
        }
    }

    fn apply(&mut self, config: Config) {
        let pairs = resolved(&config);
        let keys: Vec<String> = pairs.iter().map(ResolvedPair::key).collect();
        self.schedule.replace(pairs, Instant::now());
        self.status.retain(&keys);
        if self
            .interrupted
            .as_ref()
            .is_some_and(|r| !keys.contains(&r.pair))
        {
            self.interrupted = None;
        }
        self.persist();
        self.watcher.sync(&self.schedule.roots());
        self.config = config;
    }

    // True when the config changed and was applied. One save can fire several events.
    fn reload(&mut self) -> bool {
        let config = match self.config_file.load() {
            Ok(config) => config,
            Err(e) => {
                eprintln!("synk: config reload failed, keeping old: {e:#}");
                return false;
            }
        };
        if config == self.config {
            return false;
        }
        self.apply(config);
        eprintln!(
            "synk: config reloaded, watching {} pair(s)",
            self.schedule.len()
        );
        true
    }

    fn run_due(&mut self) {
        let due = self.schedule.take_due(Instant::now());
        if due.is_empty() {
            return;
        }
        for pair in &due {
            if !self.sync_once(pair) {
                self.schedule.retry(pair, Instant::now());
            }
            self.persist();
        }
        // A disk that was unmounted at startup may be back by now.
        self.watcher.sync(&self.schedule.roots());
    }

    // True when the pair is settled. False means try again after another delay.
    fn sync_once(&mut self, pair: &ResolvedPair) -> bool {
        let key = pair.key();
        let health = match self.gate(pair) {
            Gate::StillRunning(pid) => Health::Retrying {
                message: format!("rsync from before the restart (pid {pid}) is still running"),
            },
            Gate::Go(resume) => self.attempt(pair, resume),
        };
        match &health {
            Health::Synced => eprintln!("synk: {key}: in sync"),
            Health::Retrying { message } => eprintln!("synk: {key}: {message}, retrying"),
        }
        let settled = health == Health::Synced;
        self.status.record(key, health, status::now_secs());
        settled
    }

    fn gate(&mut self, pair: &ResolvedPair) -> Gate {
        let Some(run) = self.interrupted.as_ref().filter(|r| r.pair == pair.key()) else {
            return Gate::Go(None);
        };
        if running::rsync_alive(run.pid) {
            return Gate::StillRunning(run.pid);
        }
        let transfer = run.transfer;
        self.interrupted = None;
        Gate::Go(Some(transfer))
    }

    // rsync is recorded while it runs. A daemon killed meanwhile never gets to clear it.
    fn attempt(&mut self, pair: &ResolvedPair, resume: Option<Transfer>) -> Health {
        let key = pair.key();
        let running_file = &self.running_file;
        let mut started = false;
        let mut on_start = |transfer, pid| {
            started = true;
            let run = Run {
                pair: key.clone(),
                transfer,
                pid,
                since: status::now_secs(),
            };
            if let Err(e) = running_file.save(&Running { current: Some(run) }) {
                eprintln!("synk: running save failed: {e:#}");
            }
        };
        let result = mirror::run(pair, &mut self.state, resume, &mut on_start);
        if started && let Err(e) = self.running_file.save(&Running::default()) {
            eprintln!("synk: running save failed: {e:#}");
        }
        match result {
            Ok(Outcome::Settled) => Health::Synced,
            Ok(Outcome::Raced) => Health::Retrying {
                message: "changed during sync".to_string(),
            },
            Err(e) => Health::Retrying {
                message: format!("{e:#}"),
            },
        }
    }

    fn persist(&self) {
        if let Err(e) = self.state_file.save(&self.state) {
            eprintln!("synk: state save failed: {e:#}");
        }
        if let Err(e) = self.status_file.save(&self.status) {
            eprintln!("synk: status save failed: {e:#}");
        }
    }
}

fn resolved(config: &Config) -> Vec<ResolvedPair> {
    config
        .paths
        .iter()
        .filter_map(|pair| match pair.resolve() {
            Ok(resolved) => Some(resolved),
            Err(e) => {
                eprintln!("synk: skipping pair: {e:#}");
                None
            }
        })
        .collect()
}
