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

/// Outcome of a pair's last attempt, `at` in unix seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub at: u64,
    pub health: Health,
}

/// What the daemon last did per pair, for `synk daemon status`. Keyed by `ResolvedPair::key`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Status {
    pub pairs: BTreeMap<String, Entry>,
}

impl Status {
    pub fn record(&mut self, key: String, health: Health, at: u64) {
        self.pairs.insert(key, Entry { at, health });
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
        status.record("a -> b".into(), retrying("boom"), 10);
        status.record("a -> b".into(), Health::Synced, 20);
        let entry = status.get("a -> b").expect("recorded");
        assert_eq!((entry.at, &entry.health), (20, &Health::Synced));
    }

    #[test]
    fn retain_drops_pairs_that_left_the_config() {
        let mut status = Status::default();
        status.record("a -> b".into(), Health::Synced, 1);
        status.record("c -> d".into(), Health::Synced, 1);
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
        status.record("a -> b".into(), retrying("boom"), 5);
        let json = serde_json::to_string(&status)?;
        assert!(json.contains(r#""result":"retrying""#));
        let back: Status = serde_json::from_str(&json)?;
        assert_eq!(back.get("a -> b"), status.get("a -> b"));
        Ok(())
    }
}
