use super::*;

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

#[test]
fn reload_ignores_a_config_that_did_not_change() -> Result<()> {
    let dir = temp_dir("daemon-reload-same")?;
    let file = JsonFile::<Config>::new(dir.join("cfg/config.json"));
    let mut config = Config::default();
    config.add(pair(dir.join("f"), dir.join("t"), MIN_DELAY_MS))?;
    file.save(&config)?;
    let mut daemon = daemon_in(&dir)?;
    assert!(!daemon.reload(), "same file as at startup");

    file.save(&Config::default())?;
    assert!(daemon.reload(), "pair removed");
    assert_eq!(daemon.schedule.len(), 0);
    assert!(!daemon.reload(), "second event for the same save");
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn reload_with_a_broken_config_reports_no_change() -> Result<()> {
    let dir = temp_dir("daemon-reload-broken-flag")?;
    let mut daemon = daemon_in(&dir)?;
    fs::write(dir.join("cfg/config.json"), "{not json")?;
    assert!(!daemon.reload());
    fs::remove_dir_all(dir)?;
    Ok(())
}
