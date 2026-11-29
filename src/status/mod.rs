use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::{state, store::JsonFile};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "lowercase")]
pub enum Health {
    Synced,
    Retrying { message: String },
}

/// The last time rsync really copied something for a pair. Checks that find nothing to
/// copy leave it alone, so it says when data last moved and how long that took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastCopy {
    /// Unix seconds.
    pub finished_at: u64,
    pub took_secs: u64,
}

/// Outcome of a pair's last attempt, `at` in unix seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub at: u64,
    pub health: Health,
    /// This attempt copied something. False for a check that found nothing to do.
    #[serde(default)]
    pub copied: bool,
    #[serde(default)]
    pub last_copy: Option<LastCopy>,
}

/// What the daemon last did per pair, for `synk daemon status`. Keyed by `ResolvedPair::key`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Status {
    pub pairs: BTreeMap<String, Entry>,
}

impl Status {
    /// `copy` is set when this attempt moved data and succeeded. Otherwise the previous
    /// last copy stays: a check or a failure does not erase it.
    pub fn record(&mut self, key: String, health: Health, at: u64, copy: Option<LastCopy>) {
        let last_copy = copy.or_else(|| self.pairs.get(&key).and_then(|entry| entry.last_copy));
        let copied = copy.is_some();
        self.pairs.insert(
            key,
            Entry {
                at,
                health,
                copied,
                last_copy,
            },
        );
    }

    /// Forget pairs that left the config.
    pub fn retain(&mut self, keys: &[String]) {
        self.pairs.retain(|key, _| keys.contains(key));
    }

    pub fn get(&self, key: &str) -> Option<&Entry> {
        self.pairs.get(key)
    }
}

pub fn file() -> Result<JsonFile<Status>> {
    Ok(JsonFile::new(state::dir()?.join("status.json")))
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn retrying(message: &str) -> Health {
        Health::Retrying {
            message: message.to_string(),
        }
    }

    #[test]
    fn record_keeps_only_the_latest_outcome() {
        let mut status = Status::default();
        status.record("a -> b".into(), retrying("boom"), 10, None);
        status.record("a -> b".into(), Health::Synced, 20, None);
        let entry = status.get("a -> b").expect("recorded");
        assert_eq!((entry.at, &entry.health), (20, &Health::Synced));
    }

    #[test]
    fn retain_drops_pairs_that_left_the_config() {
        let mut status = Status::default();
        status.record("a -> b".into(), Health::Synced, 1, None);
        status.record("c -> d".into(), Health::Synced, 1, None);
        status.retain(&["a -> b".to_string()]);
        assert!(status.get("a -> b").is_some());
        assert!(status.get("c -> d").is_none());
    }

    #[test]
    fn unknown_pair_has_no_entry() {
        assert!(Status::default().get("x -> y").is_none());
    }

    #[test]
    fn serializes_with_a_readable_tag() -> Result<()> {
        let mut status = Status::default();
        status.record("a -> b".into(), retrying("boom"), 5, None);
        let json = serde_json::to_string(&status)?;
        assert!(json.contains(r#""result":"retrying""#));
        let back: Status = serde_json::from_str(&json)?;
        assert_eq!(back.get("a -> b"), status.get("a -> b"));
        Ok(())
    }

    const COPY: LastCopy = LastCopy {
        finished_at: 100,
        took_secs: 60,
    };

    #[test]
    fn a_copy_is_remembered_and_flagged_on_its_own_attempt() {
        let mut status = Status::default();
        status.record("a -> b".into(), Health::Synced, 100, Some(COPY));
        let entry = status.get("a -> b").expect("recorded");
        assert!(entry.copied);
        assert_eq!(entry.last_copy, Some(COPY));
    }

    #[test]
    fn a_check_without_a_copy_keeps_the_last_copy() {
        let mut status = Status::default();
        status.record("a -> b".into(), Health::Synced, 100, Some(COPY));

        status.record("a -> b".into(), Health::Synced, 500, None);

        let entry = status.get("a -> b").expect("recorded");
        assert_eq!((entry.at, entry.copied), (500, false));
        assert_eq!(entry.last_copy, Some(COPY));
    }

    #[test]
    fn a_failure_keeps_the_last_copy_too() {
        let mut status = Status::default();
        status.record("a -> b".into(), Health::Synced, 100, Some(COPY));

        status.record("a -> b".into(), retrying("boom"), 500, None);

        assert_eq!(
            status.get("a -> b").expect("recorded").last_copy,
            Some(COPY)
        );
    }

    #[test]
    fn a_newer_copy_replaces_the_older_one() {
        let mut status = Status::default();
        status.record("a -> b".into(), Health::Synced, 100, Some(COPY));
        let newer = LastCopy {
            finished_at: 900,
            took_secs: 5,
        };

        status.record("a -> b".into(), Health::Synced, 900, Some(newer));

        assert_eq!(
            status.get("a -> b").expect("recorded").last_copy,
            Some(newer)
        );
    }

    #[test]
    fn an_entry_from_before_copies_were_tracked_still_loads() -> Result<()> {
        let old = r#"{"pairs":{"a -> b":{"at":5,"health":{"result":"synced"}}}}"#;
        let status: Status = serde_json::from_str(old)?;
        let entry = status.get("a -> b").expect("loaded");
        assert!(!entry.copied);
        assert_eq!(entry.last_copy, None);
        Ok(())
    }
}
