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
    testutil::{pair, temp_dir},
};

fn daemon_in(dir: &Path) -> Result<Daemon> {
    Daemon::new(
        JsonFile::new(dir.join("cfg/config.json")),
        JsonFile::new(dir.join("state/state.json")),
    )
}

// The config validates delay >= 60 s. Tests schedule short delays directly.
fn arm(daemon: &mut Daemon, from: &Path, to: &Path, delay: u64) {
    let pair = ResolvedPair {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        direction: Direction::Single,
        delay,
    };
    daemon.schedule.replace(vec![pair], Instant::now());
    daemon.watcher.sync(&daemon.schedule.roots());
}

// Same as `step`, but checks `done` before sleeping so a finished test never blocks.
fn drive(daemon: &mut Daemon, done: impl Fn(&Daemon) -> bool, timeout: Duration) -> Result<()> {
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

fn sides(name: &str) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let dir = temp_dir(name)?;
    let (from, to) = (dir.join("from"), dir.join("to"));
    fs::create_dir_all(&from)?;
    fs::create_dir_all(&to)?;
    Ok((dir, from, to))
}

#[test]
fn syncs_after_the_quiet_period() -> Result<()> {
    let (dir, from, to) = sides("daemon-sync")?;
    fs::write(from.join("a.txt"), "a")?;
    let mut daemon = daemon_in(&dir)?;
    arm(&mut daemon, &from, &to, 300);

    drive(
        &mut daemon,
        |_| to.join("a.txt").exists(),
        Duration::from_secs(5),
    )?;

    assert_eq!(fs::read_to_string(to.join("a.txt"))?, "a");
    assert!(daemon.schedule.next_deadline().is_none());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn constant_writes_postpone_the_sync() -> Result<()> {
    let (dir, from, to) = sides("daemon-postpone")?;
    let mut daemon = daemon_in(&dir)?;
    arm(&mut daemon, &from, &to, 400);

    let file = from.join("a.txt");
    let writer = thread::spawn(move || -> Result<Instant> {
        for i in 0..6 {
            fs::write(&file, i.to_string())?;
            thread::sleep(Duration::from_millis(100));
        }
        Ok(Instant::now())
    });
    drive(
        &mut daemon,
        |_| to.join("a.txt").exists(),
        Duration::from_secs(10),
    )?;
    let synced = Instant::now();
    let writing_ended = writer.join().expect("writer panicked")?;

    assert!(synced.duration_since(writing_ended) >= Duration::from_millis(250));
    assert_eq!(fs::read_to_string(to.join("a.txt"))?, "5");
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn lost_events_postpone_every_pair() -> Result<()> {
    let (dir, from, to) = sides("daemon-rescan")?;
    let mut daemon = daemon_in(&dir)?;
    arm(&mut daemon, &from, &to, 400);
    let before = daemon.schedule.next_deadline().expect("armed");

    thread::sleep(Duration::from_millis(100));
    daemon.handle(Wake::Rescan);

    assert!(daemon.schedule.next_deadline().expect("armed") > before);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn failed_sync_is_retried() -> Result<()> {
    let dir = temp_dir("daemon-retry")?;
    let mut daemon = daemon_in(&dir)?;
    arm(&mut daemon, &dir.join("unmounted"), &dir.join("to"), 100);

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    assert!(daemon.schedule.next_deadline().is_some());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn both_diverged_is_retried_and_touches_nothing() -> Result<()> {
    let (dir, from, to) = sides("daemon-diverged")?;
    fs::write(from.join("only-from.txt"), "x")?;
    fs::write(to.join("only-to.txt"), "y")?;
    let mut daemon = daemon_in(&dir)?;
    let pair = ResolvedPair {
        from: from.clone(),
        to: to.clone(),
        direction: Direction::Both,
        delay: 100,
    };
    daemon.schedule.replace(vec![pair], Instant::now());

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    assert!(daemon.schedule.next_deadline().is_some());
    assert!(!from.join("only-to.txt").exists());
    assert!(!to.join("only-from.txt").exists());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn state_is_saved_after_a_sync() -> Result<()> {
    let (dir, from, to) = sides("daemon-state")?;
    fs::write(from.join("a.txt"), "a")?;
    let mut daemon = daemon_in(&dir)?;
    let pair = ResolvedPair {
        from,
        to,
        direction: Direction::Both,
        delay: 100,
    };
    let key = pair.key();
    daemon.schedule.replace(vec![pair], Instant::now());

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    let saved = JsonFile::<State>::new(dir.join("state/state.json")).load()?;
    assert!(saved.contains_key(&key));
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn reload_picks_up_config_changes() -> Result<()> {
    let dir = temp_dir("daemon-reload")?;
    let mut daemon = daemon_in(&dir)?;
    assert_eq!(daemon.schedule.len(), 0);

    let mut config = Config::default();
    config.add(pair(dir.join("f1"), dir.join("t1"), MIN_DELAY_MS))?;
    config.add(pair(dir.join("f2"), dir.join("t2"), MIN_DELAY_MS))?;
    daemon.config_file.save(&config)?;

    drive(
        &mut daemon,
        |d| d.schedule.len() == 2,
        Duration::from_secs(5),
    )?;

    config.remove(&dir.join("f1"), &dir.join("t1"))?;
    daemon.config_file.save(&config)?;
    drive(
        &mut daemon,
        |d| d.schedule.len() == 1,
        Duration::from_secs(5),
    )?;
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn broken_config_keeps_the_old_pairs() -> Result<()> {
    let dir = temp_dir("daemon-broken")?;
    let file = JsonFile::<Config>::new(dir.join("cfg/config.json"));
    let mut config = Config::default();
    config.add(pair(dir.join("f"), dir.join("t"), MIN_DELAY_MS))?;
    file.save(&config)?;
    let mut daemon = daemon_in(&dir)?;
    assert_eq!(daemon.schedule.len(), 1);

    fs::write(dir.join("cfg/config.json"), "{not json")?;
    daemon.wait_once()?;

    assert_eq!(daemon.schedule.len(), 1);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn invalid_pairs_in_config_are_skipped() -> Result<()> {
    let dir = temp_dir("daemon-invalid")?;
    let file = JsonFile::<Config>::new(dir.join("cfg/config.json"));
    let config = Config {
        paths: vec![
            pair(dir.join("f"), dir.join("t"), MIN_DELAY_MS),
            pair(dir.join("f"), dir.join("f/inside"), MIN_DELAY_MS),
            pair(dir.join("f"), dir.join("t2"), 1),
        ],
    };
    file.save(&config)?;

    let daemon = daemon_in(&dir)?;

    assert_eq!(daemon.schedule.len(), 1);
    fs::remove_dir_all(dir)?;
    Ok(())
}
