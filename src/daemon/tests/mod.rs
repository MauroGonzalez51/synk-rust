mod reload;
mod status;
mod sync;

use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, bail};

use super::*;
use crate::{
    config::{Direction, MIN_DELAY_MS},
    status::Entry,
    testutil::{pair, temp_dir},
};

pub(super) fn daemon_in(dir: &Path) -> Result<Daemon> {
    Daemon::new(
        JsonFile::new(dir.join("cfg/config.json")),
        JsonFile::new(dir.join("state/state.json")),
        JsonFile::new(dir.join("state/status.json")),
    )
}

// The config validates delay >= 60 s. Tests schedule short delays directly.
pub(super) fn arm(daemon: &mut Daemon, from: &Path, to: &Path, delay: u64) -> String {
    let pair = ResolvedPair {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        direction: Direction::Single,
        delay,
    };
    let key = pair.key();
    daemon.schedule.replace(vec![pair], Instant::now());
    daemon.watcher.sync(&daemon.schedule.roots());
    key
}

// Same as `step`, but checks `done` before sleeping so a finished test never blocks.
pub(super) fn drive(
    daemon: &mut Daemon,
    done: impl Fn(&Daemon) -> bool,
    timeout: Duration,
) -> Result<()> {
    let start = Instant::now();
    loop {
        daemon.run_due();
        if done(daemon) {
            return Ok(());
        }
        if start.elapsed() > timeout {
            bail!("timed out");
        }
        daemon.wait_once()?;
    }
}

pub(super) fn sides(name: &str) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let dir = temp_dir(name)?;
    let (from, to) = (dir.join("from"), dir.join("to"));
    fs::create_dir_all(&from)?;
    fs::create_dir_all(&to)?;
    Ok((dir, from, to))
}
