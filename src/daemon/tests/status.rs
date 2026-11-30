use super::*;
use crate::testutil::id;

#[test]
fn status_records_a_successful_sync() -> Result<()> {
    let (dir, from, to) = sides("daemon-status-ok")?;
    fs::write(from.join("a.txt"), "a")?;
    let mut daemon = daemon_in(&dir)?;
    let key = arm(&mut daemon, &from, &to, 100);

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    let saved = JsonFile::<Status>::new(dir.join("state/status.json")).load()?;
    let entry = saved.get(&key).expect("recorded");
    assert_eq!(entry.health, Health::Synced);
    assert!(entry.copied, "rsync ran, so this attempt copied");
    let copy = entry.last_copy.expect("last copy recorded");
    assert_eq!(copy.finished_at, entry.at);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn a_later_check_keeps_when_data_last_moved() -> Result<()> {
    let (dir, from, to) = sides("daemon-status-check")?;
    fs::write(from.join("a.txt"), "a")?;
    let mut daemon = daemon_in(&dir)?;
    let key = arm(&mut daemon, &from, &to, 100);
    thread::sleep(Duration::from_millis(150));
    daemon.run_due();
    let copied = daemon.status.get(&key).expect("recorded").last_copy;
    assert!(copied.is_some());

    // Nothing changed, so this pass finds nothing to copy.
    daemon.schedule.touch_all(Instant::now());
    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    let entry = daemon.status.get(&key).expect("recorded");
    assert!(!entry.copied, "no rsync, no copy");
    assert_eq!(entry.last_copy, copied);
    assert_eq!(entry.health, Health::Synced);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn a_failed_attempt_is_not_a_copy() -> Result<()> {
    let dir = temp_dir("daemon-status-no-copy")?;
    let mut daemon = daemon_in(&dir)?;
    let key = arm(&mut daemon, &dir.join("unmounted"), &dir.join("to"), 100);

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    let entry = daemon.status.get(&key).expect("recorded");
    assert!(!entry.copied);
    assert_eq!(entry.last_copy, None);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn status_records_why_a_sync_is_retrying() -> Result<()> {
    let (dir, from, to) = sides("daemon-status-fail")?;
    fs::write(from.join("only-from.txt"), "x")?;
    fs::write(to.join("only-to.txt"), "y")?;
    let mut daemon = daemon_in(&dir)?;
    let key = arm_as(&mut daemon, &from, &to, 100, Direction::Both);

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    let saved = JsonFile::<Status>::new(dir.join("state/status.json")).load()?;
    let Some(Entry {
        health: Health::Retrying { message },
        ..
    }) = saved.get(&key)
    else {
        panic!("expected a retrying entry");
    };
    assert!(!message.is_empty());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn a_missing_end_is_waiting_and_touches_nothing() -> Result<()> {
    let (dir, from, _) = sides("daemon-status-waiting")?;
    fs::write(from.join("a.txt"), "a")?;
    let unmounted = dir.join("unmounted");
    let mut daemon = daemon_in(&dir)?;
    let key = arm(&mut daemon, &from, &unmounted, 100);

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    let entry = daemon.status.get(&key).expect("recorded");
    assert_eq!(
        entry.health,
        Health::Waiting {
            path: unmounted.clone()
        }
    );
    assert!(!unmounted.exists(), "rsync never ran");
    assert!(daemon.schedule.next_deadline().is_some());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn the_pair_syncs_once_the_missing_end_is_back() -> Result<()> {
    let (dir, from, _) = sides("daemon-status-back")?;
    fs::write(from.join("a.txt"), "a")?;
    let disk = dir.join("disk");
    let mut daemon = daemon_in(&dir)?;
    let key = arm(&mut daemon, &from, &disk, 100);
    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    fs::create_dir_all(&disk)?;
    drive(
        &mut daemon,
        |d| {
            d.status
                .get(&key)
                .is_some_and(|e| e.health == Health::Synced)
        },
        Duration::from_secs(5),
    )?;

    assert_eq!(fs::read_to_string(disk.join("a.txt"))?, "a");
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn status_forgets_pairs_removed_from_the_config() -> Result<()> {
    let dir = temp_dir("daemon-status-prune")?;
    let mut daemon = daemon_in(&dir)?;
    daemon
        .status
        .record(id("gone", "pair"), Health::Synced, 1, None);

    daemon.apply(Config::default());

    assert!(daemon.status.get(&id("gone", "pair")).is_none());
    let saved = JsonFile::<Status>::new(dir.join("state/status.json")).load()?;
    assert!(saved.get(&id("gone", "pair")).is_none());
    fs::remove_dir_all(dir)?;
    Ok(())
}
