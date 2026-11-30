mod lock;
mod recorder;
mod schedule;
#[cfg(test)]
mod tests;
mod watch;

use std::{
    fs,
    fs::File,
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

use crate::{
    config::{self, Config, PairId, ResolvedPair},
    mirror::{self, Outcome, Transfer},
    running::{self, Run, Running},
    state::{self, State},
    status::{self, Health, LastCopy, Status},
    store::JsonFile,
};
use recorder::Recorder;
use schedule::Schedule;
use watch::{Wake, Watcher};

/// How often the progress of a running rsync is written to disk.
const PROGRESS_EVERY: Duration = Duration::from_secs(2);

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
            status: files.status.load_or_reset(),
            status_file: files.status,
            interrupted: files.running.load_or_reset().current,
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
        let ids: Vec<PairId> = pairs.iter().map(ResolvedPair::id).collect();
        self.schedule.replace(pairs, Instant::now());
        self.status.retain(&ids);
        if self
            .interrupted
            .as_ref()
            .is_some_and(|r| !ids.contains(&r.pair))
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
        let label = pair.label();
        let was_waiting = self.is_waiting(&pair.id());
        let (health, rsync_took) = self.check(pair);
        match &health {
            Health::Synced => eprintln!("synk: {label}: in sync"),
            Health::Retrying { message } => eprintln!("synk: {label}: {message}, retrying"),
            // Said once: every retry of an unmounted disk would repeat it.
            Health::Waiting { path } if !was_waiting => {
                eprintln!("synk: {label}: {} not found, waiting", path.display());
            }
            Health::Waiting { .. } => {}
        }
        let settled = health == Health::Synced;
        let now = status::now_secs();
        // Only a copy that went through counts as the pair's last copy.
        let copy = rsync_took.filter(|_| settled).map(|took| LastCopy {
            finished_at: now,
            took_secs: took.as_secs(),
        });
        self.status.record(pair.id(), health, now, copy);
        settled
    }

    fn is_waiting(&self, pair: &PairId) -> bool {
        self.status
            .get(pair)
            .is_some_and(|entry| matches!(entry.health, Health::Waiting { .. }))
    }

    // A missing end comes first: nothing runs, and an interrupted sync stays pending.
    fn check(&mut self, pair: &ResolvedPair) -> (Health, Option<Duration>) {
        if let Some(path) = pair.missing_end() {
            let path = path.to_path_buf();
            return (Health::Waiting { path }, None);
        }
        match self.gate(pair) {
            Gate::StillRunning(pid) => (
                Health::Retrying {
                    message: format!("rsync from before the restart (pid {pid}) is still running"),
                },
                None,
            ),
            Gate::Go(resume) => self.attempt(pair, resume),
        }
    }

    fn gate(&mut self, pair: &ResolvedPair) -> Gate {
        let Some(run) = self.interrupted.as_ref().filter(|r| r.pair == pair.id()) else {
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
    // Also returns how long rsync ran, if it ran at all.
    fn attempt(
        &mut self,
        pair: &ResolvedPair,
        resume: Option<Transfer>,
    ) -> (Health, Option<Duration>) {
        let mut recorder = Recorder::new(&self.running_file, pair.id(), PROGRESS_EVERY);
        let result = mirror::run(pair, &mut self.state, resume, &mut recorder);
        let rsync_took = recorder.finish();
        let health = match result {
            Ok(Outcome::Settled) => Health::Synced,
            Ok(Outcome::Raced) => Health::Retrying {
                message: "changed during sync".to_string(),
            },
            Err(e) => Health::Retrying {
                message: format!("{e:#}"),
            },
        };
        (health, rsync_took)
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
