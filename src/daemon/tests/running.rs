use super::*;
use crate::{
    config::Pair,
    testutil::{id, slow_rsync},
};

fn both_pair(from: &Path, to: &Path) -> Pair {
    Pair {
        direction: Direction::Both,
        ..pair(from, to, MIN_DELAY_MS)
    }
}

// The interrupted pair must be in the config, or the daemon forgets the record.
fn save_config(dir: &Path, pairs: Vec<Pair>) -> Result<()> {
    files_in(dir).config.save(&Config { paths: pairs })
}

fn save_run(dir: &Path, pair: PairId, transfer: Transfer, pid: u32) -> Result<()> {
    let run = Run {
        pair,
        transfer,
        pid,
        since: 1,
        progress: None,
    };
    files_in(dir).running.save(&Running { current: Some(run) })
}

fn id_of(from: &Path, to: &Path) -> PairId {
    PairId {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
    }
}

fn saved_status(dir: &Path) -> Result<Status> {
    files_in(dir).status.load()
}

#[test]
fn a_second_daemon_is_refused() -> Result<()> {
    let dir = temp_dir("daemon-lock")?;
    let _first = daemon_in(&dir)?;

    let error = daemon_in(&dir).err().expect("lock is taken").to_string();

    assert!(error.starts_with("daemon already running (pid "));
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn the_lock_goes_away_with_the_daemon() -> Result<()> {
    let dir = temp_dir("daemon-lock-release")?;
    drop(daemon_in(&dir)?);
    let _next = daemon_in(&dir)?;
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn running_record_is_cleared_once_rsync_ends() -> Result<()> {
    let (dir, from, to) = sides("daemon-running-clear")?;
    fs::write(from.join("a.txt"), "a")?;
    let mut daemon = daemon_in(&dir)?;
    arm(&mut daemon, &from, &to, 100);

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    assert!(to.join("a.txt").exists());
    assert!(files_in(&dir).running.load()?.current.is_none());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn nothing_to_copy_never_touches_the_running_file() -> Result<()> {
    let (dir, from, to) = sides("daemon-running-untouched")?;
    let mut daemon = daemon_in(&dir)?;
    arm(&mut daemon, &from, &to, 100);

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    assert!(!dir.join("state/running.json").exists());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn interrupted_push_is_resumed_instead_of_reported_as_divergence() -> Result<()> {
    let (dir, from, to) = sides("daemon-resume")?;
    fs::write(from.join("new.txt"), "n")?;
    fs::write(to.join("half-copied.txt"), "h")?;
    save_config(&dir, vec![both_pair(&from, &to)])?;
    save_run(&dir, id_of(&from, &to), Transfer::Push, u32::MAX)?;
    let mut daemon = daemon_in(&dir)?;
    assert!(daemon.interrupted.is_some());
    arm_as(&mut daemon, &from, &to, 100, Direction::Both);

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    assert_eq!(fs::read_to_string(to.join("new.txt"))?, "n");
    assert!(!to.join("half-copied.txt").exists());
    assert!(daemon.interrupted.is_none());
    let status = saved_status(&dir)?;
    assert_eq!(
        status.get(&id_of(&from, &to)).expect("recorded").health,
        Health::Synced
    );
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn without_a_record_the_same_state_is_a_divergence() -> Result<()> {
    let (dir, from, to) = sides("daemon-no-resume")?;
    fs::write(from.join("new.txt"), "n")?;
    fs::write(to.join("other.txt"), "o")?;
    let mut daemon = daemon_in(&dir)?;
    arm_as(&mut daemon, &from, &to, 100, Direction::Both);

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    assert!(daemon.schedule.next_deadline().is_some(), "retrying");
    assert!(!to.join("new.txt").exists());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn record_of_a_pair_that_left_the_config_is_dropped() -> Result<()> {
    let dir = temp_dir("daemon-resume-gone")?;
    save_run(&dir, id("/gone", "/pair"), Transfer::Push, u32::MAX)?;

    let daemon = daemon_in(&dir)?;

    assert!(daemon.interrupted.is_none());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn an_orphan_rsync_blocks_the_pair_until_it_ends() -> Result<()> {
    let (dir, from, to) = sides("daemon-orphan")?;
    fs::write(from.join("a.txt"), "a")?;
    let mut orphan = slow_rsync(&dir)?;
    save_config(&dir, vec![pair(&from, &to, MIN_DELAY_MS)])?;
    save_run(&dir, id_of(&from, &to), Transfer::Push, orphan.id())?;
    let mut daemon = daemon_in(&dir)?;
    arm(&mut daemon, &from, &to, 100);

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    let status = saved_status(&dir)?;
    let entry = status.get(&id_of(&from, &to)).expect("recorded");
    assert!(
        matches!(&entry.health, Health::Retrying { message } if message.contains("still running"))
    );
    assert!(!to.join("a.txt").exists(), "must not start a second rsync");

    orphan.kill()?;
    orphan.wait()?;
    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    assert_eq!(fs::read_to_string(to.join("a.txt"))?, "a");
    assert!(daemon.interrupted.is_none());
    fs::remove_dir_all(dir)?;
    Ok(())
}
