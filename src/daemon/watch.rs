use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    time::Instant,
};

use anyhow::Result;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher as _};

pub enum Wake {
    Change(Vec<PathBuf>),
    /// The kernel queue overflowed: events were lost, anything may have changed.
    Rescan,
    Deadline,
}

/// Recursive watches on a set of roots, plus one flat watch on the config dir.
pub struct Watcher {
    inner: RecommendedWatcher,
    rx: Receiver<notify::Result<Event>>,
    watched: BTreeSet<PathBuf>,
}

impl Watcher {
    pub fn new() -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        Ok(Self {
            inner: notify::recommended_watcher(tx)?,
            rx,
            watched: BTreeSet::new(),
        })
    }

    /// Not part of `sync`, so reloads never drop it.
    pub fn watch_dir(&mut self, dir: &Path) -> Result<()> {
        self.inner.watch(dir, RecursiveMode::NonRecursive)?;
        Ok(())
    }

    /// Make the watched roots equal to `wanted`. Roots that fail (unmounted disk) are
    /// logged and tried again on the next call.
    pub fn sync(&mut self, wanted: &BTreeSet<PathBuf>) {
        let gone: Vec<_> = self.watched.difference(wanted).cloned().collect();
        for root in gone {
            let _ = self.inner.unwatch(&root);
            self.watched.remove(&root);
        }
        let missing: Vec<_> = wanted.difference(&self.watched).cloned().collect();
        for root in missing {
            match self.inner.watch(&root, RecursiveMode::Recursive) {
                Ok(()) => {
                    self.watched.insert(root);
                }
                Err(e) => eprintln!("synk: cannot watch {}: {e}", root.display()),
            }
        }
    }

    /// Next change, or `Deadline` once it passes. Reads (access events) never wake it.
    pub fn wait(&self, deadline: Option<Instant>) -> Result<Wake> {
        loop {
            let event = match deadline {
                None => self.rx.recv()?,
                Some(deadline) => match self.next_before(deadline)? {
                    Some(event) => event,
                    None => return Ok(Wake::Deadline),
                },
            };
            match event {
                Ok(event) if event.need_rescan() => return Ok(Wake::Rescan),
                Ok(event) if !event.kind.is_access() => return Ok(Wake::Change(event.paths)),
                Ok(_) => {}
                Err(e) => eprintln!("synk: watch error: {e}"),
            }
        }
    }

    // Checks the clock first: a flood of ignored events must not hide the deadline.
    fn next_before(&self, deadline: Instant) -> Result<Option<notify::Result<Event>>> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        match self.rx.recv_timeout(left) {
            Ok(event) => Ok(Some(event)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use super::*;
    use crate::testutil::temp_dir;

    fn roots(paths: &[&Path]) -> BTreeSet<PathBuf> {
        paths.iter().map(|p| p.to_path_buf()).collect()
    }

    fn soon() -> Option<Instant> {
        Some(Instant::now() + Duration::from_secs(2))
    }

    fn short() -> Option<Instant> {
        Some(Instant::now() + Duration::from_millis(300))
    }

    fn is_deadline(wake: Wake) -> bool {
        matches!(wake, Wake::Deadline)
    }

    #[test]
    fn reports_changes_under_a_watched_root() -> Result<()> {
        let dir = temp_dir("watch-change")?;
        let mut watcher = Watcher::new()?;
        watcher.sync(&roots(&[&dir]));

        fs::write(dir.join("new.txt"), "x")?;

        let Wake::Change(paths) = watcher.wait(soon())? else {
            panic!("expected a change");
        };
        assert!(paths.iter().any(|p| p.ends_with("new.txt")));
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn sees_changes_in_subdirectories() -> Result<()> {
        let dir = temp_dir("watch-recursive")?;
        fs::create_dir_all(dir.join("deep"))?;
        let mut watcher = Watcher::new()?;
        watcher.sync(&roots(&[&dir]));

        fs::write(dir.join("deep/new.txt"), "x")?;

        let mut seen = false;
        while let Wake::Change(paths) = watcher.wait(soon())? {
            seen |= paths.iter().any(|p| p.ends_with("deep/new.txt"));
            if seen {
                break;
            }
        }
        assert!(seen);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn no_events_means_deadline() -> Result<()> {
        let dir = temp_dir("watch-quiet")?;
        let mut watcher = Watcher::new()?;
        watcher.sync(&roots(&[&dir]));
        assert!(is_deadline(watcher.wait(short())?));
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn past_deadline_returns_immediately() -> Result<()> {
        let watcher = Watcher::new()?;
        assert!(is_deadline(watcher.wait(Some(Instant::now()))?));
        Ok(())
    }

    #[test]
    fn reads_do_not_wake() -> Result<()> {
        let dir = temp_dir("watch-reads")?;
        fs::write(dir.join("a.txt"), "x")?;
        let mut watcher = Watcher::new()?;
        watcher.sync(&roots(&[&dir]));

        fs::read_to_string(dir.join("a.txt"))?;

        assert!(is_deadline(watcher.wait(short())?));
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn dropped_roots_stop_reporting() -> Result<()> {
        let (keep, drop) = (temp_dir("watch-keep")?, temp_dir("watch-drop")?);
        let mut watcher = Watcher::new()?;
        watcher.sync(&roots(&[&keep, &drop]));
        watcher.sync(&roots(&[&keep]));

        fs::write(drop.join("a.txt"), "x")?;

        assert!(is_deadline(watcher.wait(short())?));
        fs::remove_dir_all(keep)?;
        fs::remove_dir_all(drop)?;
        Ok(())
    }

    #[test]
    fn missing_root_is_retried_on_the_next_sync() -> Result<()> {
        let dir = temp_dir("watch-retry")?;
        let later = dir.join("mounted-later");
        let mut watcher = Watcher::new()?;

        watcher.sync(&roots(&[&later]));
        fs::create_dir_all(&later)?;
        watcher.sync(&roots(&[&later]));
        fs::write(later.join("a.txt"), "x")?;

        assert!(matches!(watcher.wait(soon())?, Wake::Change(_)));
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn watch_dir_survives_sync() -> Result<()> {
        let (cfg, root) = (temp_dir("watch-cfg")?, temp_dir("watch-cfg-root")?);
        let mut watcher = Watcher::new()?;
        watcher.watch_dir(&cfg)?;
        watcher.sync(&roots(&[&root]));
        watcher.sync(&roots(&[]));

        fs::write(cfg.join("config.json"), "{}")?;

        assert!(matches!(watcher.wait(soon())?, Wake::Change(_)));
        fs::remove_dir_all(cfg)?;
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
