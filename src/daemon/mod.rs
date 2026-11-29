mod schedule;
#[cfg(test)]
mod tests;
mod watch;

use std::{fs, time::Instant};

use anyhow::{Context, Result};

use crate::{
    config::{self, Config, ResolvedPair},
    mirror::{self, Outcome},
    state::{self, State},
    status::{self, Health, Status},
    store::JsonFile,
};
use schedule::Schedule;
use watch::{Wake, Watcher};

struct Daemon {
    config_file: JsonFile<Config>,
    // The config last applied, to ignore reloads that change nothing.
    config: Config,
    state_file: JsonFile<State>,
    state: State,
    status_file: JsonFile<Status>,
    status: Status,
    schedule: Schedule,
    watcher: Watcher,
}

pub fn run() -> Result<()> {
    let mut daemon = Daemon::new(config::file()?, state::file()?, status::file()?)?;
    eprintln!("synk: daemon started");
    loop {
        daemon.step()?;
    }
}

impl Daemon {
    fn new(
        config_file: JsonFile<Config>,
        state_file: JsonFile<State>,
        status_file: JsonFile<Status>,
    ) -> Result<Self> {
        let config_dir = config_file
            .path()
            .parent()
            .context("config path has no parent")?;
        fs::create_dir_all(config_dir)?;
        let mut watcher = Watcher::new()?;
        watcher.watch_dir(config_dir)?;

        let state = state_file.load()?;
        let status = status_file.load()?;
        let config = config_file.load()?;
        let mut daemon = Self {
            config_file,
            config: Config::default(),
            state_file,
            state,
            status_file,
            status,
            schedule: Schedule::default(),
            watcher,
        };
        daemon.apply(config);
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
        let health = match mirror::run(pair, &mut self.state) {
            Ok(Outcome::Settled) => Health::Synced,
            Ok(Outcome::Raced) => Health::Retrying {
                message: "changed during sync".to_string(),
            },
            Err(e) => Health::Retrying {
                message: format!("{e:#}"),
            },
        };
        match &health {
            Health::Synced => eprintln!("synk: {key}: in sync"),
            Health::Retrying { message } => eprintln!("synk: {key}: {message}, retrying"),
        }
        let settled = health == Health::Synced;
        self.status.record(key, health, status::now_secs());
        settled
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
