use std::fs;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::{
    config::PairId,
    mirror::{Progress, Transfer},
    state,
    store::JsonFile,
};

/// An rsync the daemon started, so a restart can tell what it cut short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub pair: PairId,
    pub transfer: Transfer,
    /// rsync's pid.
    pub pid: u32,
    /// Unix seconds.
    pub since: u64,
    /// Latest rsync progress. Absent until rsync reports one.
    #[serde(default)]
    pub progress: Option<Progress>,
}

/// `current` is set while rsync runs and cleared when it finishes. Found set at startup,
/// the previous daemon died mid-sync.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Running {
    pub current: Option<Run>,
}

pub fn file() -> Result<JsonFile<Running>> {
    Ok(JsonFile::new(state::dir()?.join("running.json")))
}

/// Is `pid` still an rsync? Checking the name guards against a reused pid.
pub fn rsync_alive(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|name| name.trim() == "rsync")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{id, slow_rsync, temp_dir};

    #[test]
    fn missing_process_is_not_alive() {
        assert!(!rsync_alive(u32::MAX));
    }

    #[test]
    fn other_processes_are_not_rsync() {
        assert!(!rsync_alive(std::process::id()));
    }

    #[test]
    fn a_running_rsync_is_alive_until_it_ends() -> Result<()> {
        let dir = temp_dir("running-alive")?;
        let mut child = slow_rsync(&dir)?;
        assert!(rsync_alive(child.id()));

        child.kill()?;
        child.wait()?;
        assert!(!rsync_alive(child.id()));
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn round_trips_through_json() -> Result<()> {
        let running = Running {
            current: Some(Run {
                pair: id("/a", "/b"),
                transfer: Transfer::Pull,
                pid: 42,
                since: 7,
                progress: None,
            }),
        };
        let json = serde_json::to_string(&running)?;
        assert!(json.contains(r#""transfer":"pull""#));
        let back: Running = serde_json::from_str(&json)?;
        assert_eq!(back.current, running.current);
        Ok(())
    }

    #[test]
    fn idle_is_the_default() {
        assert!(Running::default().current.is_none());
    }

    #[test]
    fn a_record_from_before_progress_existed_still_loads() -> Result<()> {
        let old =
            r#"{"current":{"pair":{"from":"/a","to":"/b"},"transfer":"push","pid":42,"since":7}}"#;
        let running: Running = serde_json::from_str(old)?;
        assert_eq!(running.current.expect("current").progress, None);
        Ok(())
    }

    #[test]
    fn progress_survives_the_json_round_trip() -> Result<()> {
        let progress = Progress {
            percent: 61,
            bytes: 1000,
            bytes_per_sec: 2048,
            eta_secs: Some(90),
        };
        let run = Run {
            pair: id("/a", "/b"),
            transfer: Transfer::Push,
            pid: 1,
            since: 2,
            progress: Some(progress),
        };
        let back: Run = serde_json::from_str(&serde_json::to_string(&run)?)?;
        assert_eq!(back.progress, Some(progress));
        Ok(())
    }

    #[test]
    fn the_old_text_pair_is_not_understood_so_callers_reset() {
        let old = r#"{"current":{"pair":"/a -> /b","transfer":"push","pid":42,"since":7}}"#;
        assert!(serde_json::from_str::<Running>(old).is_err());
    }
}
