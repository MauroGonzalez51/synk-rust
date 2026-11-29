use super::*;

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
    let id = pair.id();
    daemon.schedule.replace(vec![pair], Instant::now());

    thread::sleep(Duration::from_millis(150));
    daemon.run_due();

    let saved = JsonFile::<State>::new(dir.join("state/state.json")).load()?;
    assert!(saved.baseline(&id).is_some());
    fs::remove_dir_all(dir)?;
    Ok(())
}
