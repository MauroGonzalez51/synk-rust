use super::*;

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
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn status_records_why_a_sync_is_retrying() -> Result<()> {
    let dir = temp_dir("daemon-status-fail")?;
    let mut daemon = daemon_in(&dir)?;
    let key = arm(&mut daemon, &dir.join("unmounted"), &dir.join("to"), 100);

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
fn status_forgets_pairs_removed_from_the_config() -> Result<()> {
    let dir = temp_dir("daemon-status-prune")?;
    let mut daemon = daemon_in(&dir)?;
    daemon
        .status
        .record("gone -> pair".into(), Health::Synced, 1);

    daemon.apply(&Config::default());

    assert!(daemon.status.get("gone -> pair").is_none());
    let saved = JsonFile::<Status>::new(dir.join("state/status.json")).load()?;
    assert!(saved.get("gone -> pair").is_none());
    fs::remove_dir_all(dir)?;
    Ok(())
}
