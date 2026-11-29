use std::time::{Duration, Instant};

use crate::{
    mirror::{Observer, Progress, Transfer},
    running::{Run, Running},
    status,
    store::JsonFile,
};

/// Keeps `running.json` in step with the rsync the daemon is waiting on. Progress is
/// written at most once per `every`, since rsync reports far more often than anyone reads.
pub(super) struct Recorder<'a> {
    file: &'a JsonFile<Running>,
    pair: String,
    every: Duration,
    run: Option<Run>,
    started_at: Option<Instant>,
    last_write: Instant,
}

impl<'a> Recorder<'a> {
    pub(super) fn new(file: &'a JsonFile<Running>, pair: String, every: Duration) -> Self {
        Self {
            file,
            pair,
            every,
            run: None,
            started_at: None,
            last_write: Instant::now(),
        }
    }

    /// The sync is over, however it went: nothing is in flight any more. Returns how long
    /// rsync ran, or None if it never started, in which case an interrupted record from
    /// before a restart is left alone.
    pub(super) fn finish(self) -> Option<Duration> {
        let started_at = self.started_at?;
        self.write(&Running::default());
        Some(started_at.elapsed())
    }

    fn write(&self, running: &Running) {
        if let Err(e) = self.file.save(running) {
            eprintln!("synk: running save failed: {e:#}");
        }
    }

    fn save_current(&mut self) {
        self.last_write = Instant::now();
        let running = Running {
            current: self.run.clone(),
        };
        self.write(&running);
    }
}

impl Observer for Recorder<'_> {
    fn started(&mut self, transfer: Transfer, pid: u32) {
        self.started_at = Some(Instant::now());
        self.run = Some(Run {
            pair: self.pair.clone(),
            transfer,
            pid,
            since: status::now_secs(),
            progress: None,
        });
        self.save_current();
    }

    fn progress(&mut self, progress: Progress) {
        let Some(run) = &mut self.run else {
            return;
        };
        run.progress = Some(progress);
        if self.last_write.elapsed() >= self.every {
            self.save_current();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    const PAIR: &str = "/a -> /b";

    fn progress(percent: u8) -> Progress {
        Progress {
            percent,
            bytes: 1,
            bytes_per_sec: 1,
            eta_secs: Some(1),
        }
    }

    fn current(file: &JsonFile<Running>) -> Option<Run> {
        file.load().expect("loads").current
    }

    #[test]
    fn started_records_the_run_right_away() -> anyhow::Result<()> {
        let dir = temp_dir("recorder-started")?;
        let file = JsonFile::new(dir.join("running.json"));
        let mut recorder = Recorder::new(&file, PAIR.into(), Duration::from_secs(60));

        recorder.started(Transfer::Pull, 42);

        let run = current(&file).expect("recorded");
        assert_eq!(
            (run.pair.as_str(), run.transfer, run.pid),
            (PAIR, Transfer::Pull, 42)
        );
        assert_eq!(run.progress, None);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn progress_is_written_at_most_once_per_interval() -> anyhow::Result<()> {
        let dir = temp_dir("recorder-throttle")?;
        let file = JsonFile::new(dir.join("running.json"));
        let mut recorder = Recorder::new(&file, PAIR.into(), Duration::from_secs(3600));
        recorder.started(Transfer::Push, 1);

        recorder.progress(progress(10));
        recorder.progress(progress(20));

        assert_eq!(current(&file).expect("recorded").progress, None);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn progress_is_written_once_the_interval_has_passed() -> anyhow::Result<()> {
        let dir = temp_dir("recorder-interval")?;
        let file = JsonFile::new(dir.join("running.json"));
        let mut recorder = Recorder::new(&file, PAIR.into(), Duration::ZERO);
        recorder.started(Transfer::Push, 1);

        recorder.progress(progress(10));
        assert_eq!(
            current(&file).expect("recorded").progress,
            Some(progress(10))
        );
        recorder.progress(progress(20));
        assert_eq!(
            current(&file).expect("recorded").progress,
            Some(progress(20))
        );
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn progress_before_start_is_ignored() -> anyhow::Result<()> {
        let dir = temp_dir("recorder-early")?;
        let file = JsonFile::new(dir.join("running.json"));
        let mut recorder = Recorder::new(&file, PAIR.into(), Duration::ZERO);

        recorder.progress(progress(10));

        assert!(!dir.join("running.json").exists());
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn finish_clears_what_it_recorded() -> anyhow::Result<()> {
        let dir = temp_dir("recorder-finish")?;
        let file = JsonFile::new(dir.join("running.json"));
        let mut recorder = Recorder::new(&file, PAIR.into(), Duration::ZERO);
        recorder.started(Transfer::Push, 1);

        assert!(recorder.finish().is_some());

        assert!(current(&file).is_none());
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn finish_without_a_start_leaves_an_older_record_alone() -> anyhow::Result<()> {
        let dir = temp_dir("recorder-untouched")?;
        let file = JsonFile::new(dir.join("running.json"));
        let older = Run {
            pair: "/other -> /pair".into(),
            transfer: Transfer::Push,
            pid: 9,
            since: 1,
            progress: None,
        };
        file.save(&Running {
            current: Some(older.clone()),
        })?;

        assert_eq!(
            Recorder::new(&file, PAIR.into(), Duration::ZERO).finish(),
            None
        );

        assert_eq!(current(&file), Some(older));
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
