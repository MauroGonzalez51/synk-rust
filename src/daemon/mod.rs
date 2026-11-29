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
    store::JsonFile,
};
use schedule::Schedule;
use watch::{Wake, Watcher};

struct Daemon {
    config_file: JsonFile<Config>,
    state_file: JsonFile<State>,
    state: State,
    schedule: Schedule,
    watcher: Watcher,
}

pub fn run() -> Result<()> {
    let mut daemon = Daemon::new(config::file()?, state::file()?)?;
    eprintln!("synk: daemon started");
    loop {
        daemon.step()?;
    }
}

impl Daemon {
    fn new(config_file: JsonFile<Config>, state_file: JsonFile<State>) -> Result<Self> {
        let config_dir = config_file
            .path()
            .parent()
            .context("config path has no parent")?;
        fs::create_dir_all(config_dir)?;
        let mut watcher = Watcher::new()?;
        watcher.watch_dir(config_dir)?;

        let state = state_file.load()?;
        let config = config_file.load()?;
        let mut daemon = Self {
            config_file,
            state_file,
            state,
            schedule: Schedule::default(),
            watcher,
        };
        daemon.apply(&config);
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

    fn apply(&mut self, config: &Config) {
        self.schedule.replace(resolved(config), Instant::now());
        self.watcher.sync(&self.schedule.roots());
    }

    fn reload(&mut self) {
        match self.config_file.load() {
            Ok(config) => {
                self.apply(&config);
                eprintln!(
                    "synk: config reloaded, watching {} pair(s)",
                    self.schedule.len()
                );
            }
            Err(e) => eprintln!("synk: config reload failed, keeping old: {e:#}"),
        }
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
            if let Err(e) = self.state_file.save(&self.state) {
                eprintln!("synk: state save failed: {e:#}");
            }
        }
        // A disk that was unmounted at startup may be back by now.
        self.watcher.sync(&self.schedule.roots());
    }

    // True when the pair is settled. False means try again after another delay.
    fn sync_once(&mut self, pair: &ResolvedPair) -> bool {
        let key = pair.key();
        match mirror::run(pair, &mut self.state) {
            Ok(Outcome::Settled) => {
                eprintln!("synk: {key}: in sync");
                true
            }
            Ok(Outcome::Raced) => {
                eprintln!("synk: {key}: changed during sync, retrying");
                false
            }
            Err(e) => {
                eprintln!("synk: {key}: {e:#}, retrying");
                false
            }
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
