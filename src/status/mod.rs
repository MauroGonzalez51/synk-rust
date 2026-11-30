use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::{config::PairId, state, store::JsonFile};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "lowercase")]
pub enum Health {
    Synced,
    Retrying {
        message: String,
    },
    /// An end of the pair is not there, e.g. an unmounted disk. Not a failure.
    Waiting {
        path: PathBuf,
    },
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
    pub pair: PairId,
    pub at: u64,
    pub health: Health,
    /// This attempt copied something. False for a check that found nothing to do.
    #[serde(default)]
    pub copied: bool,
    #[serde(default)]
    pub last_copy: Option<LastCopy>,
}

/// What the daemon last did per pair, for `synk daemon status`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Status {
    #[serde(default)]
    entries: Vec<Entry>,
}

impl Status {
    /// `copy` is set when this attempt moved data and succeeded. Otherwise the previous
    /// last copy stays: a check or a failure does not erase it.
    pub fn record(&mut self, pair: PairId, health: Health, at: u64, copy: Option<LastCopy>) {
        let last_copy = copy.or_else(|| self.get(&pair).and_then(|entry| entry.last_copy));
        let entry = Entry {
            pair,
            at,
            health,
            copied: copy.is_some(),
            last_copy,
        };
        match self
            .entries
            .iter_mut()
            .find(|known| known.pair == entry.pair)
        {
            Some(known) => *known = entry,
            None => self.entries.push(entry),
        }
    }

    /// Forget pairs that left the config.
    pub fn retain(&mut self, pairs: &[PairId]) {
        self.entries.retain(|entry| pairs.contains(&entry.pair));
    }

    pub fn get(&self, pair: &PairId) -> Option<&Entry> {
        self.entries.iter().find(|entry| &entry.pair == pair)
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
    use crate::testutil::id;

    const COPY: LastCopy = LastCopy {
        finished_at: 100,
        took_secs: 60,
    };

    fn retrying(message: &str) -> Health {
        Health::Retrying {
            message: message.to_string(),
        }
    }

    fn ab() -> PairId {
        id("/a", "/b")
    }

    #[test]
    fn record_keeps_only_the_latest_outcome() {
        let mut status = Status::default();
        status.record(ab(), retrying("boom"), 10, None);
        status.record(ab(), Health::Synced, 20, None);
        let entry = status.get(&ab()).expect("recorded");
        assert_eq!((entry.at, &entry.health), (20, &Health::Synced));
        assert_eq!(status.entries.len(), 1);
    }

    #[test]
    fn retain_drops_pairs_that_left_the_config() {
        let mut status = Status::default();
        status.record(ab(), Health::Synced, 1, None);
        status.record(id("/c", "/d"), Health::Synced, 1, None);
        status.retain(&[ab()]);
        assert!(status.get(&ab()).is_some());
        assert!(status.get(&id("/c", "/d")).is_none());
    }

    #[test]
    fn unknown_pair_has_no_entry() {
        assert!(Status::default().get(&id("/x", "/y")).is_none());
    }

    #[test]
    fn replicas_of_one_source_are_separate_entries() {
        let mut status = Status::default();
        status.record(id("/a", "/b"), Health::Synced, 1, None);
        status.record(id("/a", "/c"), retrying("boom"), 2, None);
        assert_eq!(status.get(&id("/a", "/b")).expect("b").at, 1);
        assert_eq!(status.get(&id("/a", "/c")).expect("c").at, 2);
    }

    #[test]
    fn serializes_with_a_readable_tag_and_both_ends() -> Result<()> {
        let mut status = Status::default();
        status.record(ab(), retrying("boom"), 5, None);
        let json = serde_json::to_string(&status)?;
        assert!(json.contains(r#""result":"retrying""#));
        assert!(json.contains(r#""pair":{"from":"/a","to":"/b"}"#));
        let back: Status = serde_json::from_str(&json)?;
        assert_eq!(back.get(&ab()), status.get(&ab()));
        Ok(())
    }

    #[test]
    fn a_copy_is_remembered_and_flagged_on_its_own_attempt() {
        let mut status = Status::default();
        status.record(ab(), Health::Synced, 100, Some(COPY));
        let entry = status.get(&ab()).expect("recorded");
        assert!(entry.copied);
        assert_eq!(entry.last_copy, Some(COPY));
    }

    #[test]
    fn a_check_without_a_copy_keeps_the_last_copy() {
        let mut status = Status::default();
        status.record(ab(), Health::Synced, 100, Some(COPY));

        status.record(ab(), Health::Synced, 500, None);

        let entry = status.get(&ab()).expect("recorded");
        assert_eq!((entry.at, entry.copied), (500, false));
        assert_eq!(entry.last_copy, Some(COPY));
    }

    #[test]
    fn a_failure_keeps_the_last_copy_too() {
        let mut status = Status::default();
        status.record(ab(), Health::Synced, 100, Some(COPY));

        status.record(ab(), retrying("boom"), 500, None);

        assert_eq!(status.get(&ab()).expect("recorded").last_copy, Some(COPY));
    }

    #[test]
    fn a_newer_copy_replaces_the_older_one() {
        let mut status = Status::default();
        status.record(ab(), Health::Synced, 100, Some(COPY));
        let newer = LastCopy {
            finished_at: 900,
            took_secs: 5,
        };

        status.record(ab(), Health::Synced, 900, Some(newer));

        assert_eq!(status.get(&ab()).expect("recorded").last_copy, Some(newer));
    }

    #[test]
    fn the_old_keyed_by_text_file_loads_as_empty() -> Result<()> {
        let old = r#"{"pairs":{"/a -> /b":{"at":5,"health":{"result":"synced"}}}}"#;
        let status: Status = serde_json::from_str(old)?;
        assert!(status.get(&ab()).is_none());
        Ok(())
    }
}
