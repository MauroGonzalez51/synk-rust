use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{config::PairId, store::JsonFile};

/// The manifest hash of each `both` pair at its last sync, to tell which side moved.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    baselines: Vec<Baseline>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Baseline {
    pair: PairId,
    hash: String,
}

impl State {
    pub fn baseline(&self, pair: &PairId) -> Option<&str> {
        self.baselines
            .iter()
            .find(|b| &b.pair == pair)
            .map(|b| b.hash.as_str())
    }

    pub fn set(&mut self, pair: PairId, hash: String) {
        match self.baselines.iter_mut().find(|b| b.pair == pair) {
            Some(known) => known.hash = hash,
            None => self.baselines.push(Baseline { pair, hash }),
        }
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.baselines.is_empty()
    }
}

/// Where the daemon keeps what it learns at runtime (state and status files).
pub fn dir() -> Result<PathBuf> {
    let base = dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .context("no state directory")?;
    Ok(base.join("synk"))
}

pub fn file() -> Result<JsonFile<State>> {
    Ok(JsonFile::new(dir()?.join("state.json")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::id;

    #[test]
    fn unknown_pair_has_no_baseline() {
        assert_eq!(State::default().baseline(&id("/a", "/b")), None);
    }

    #[test]
    fn set_then_read_back() {
        let mut state = State::default();
        state.set(id("/a", "/b"), "h1".into());
        assert_eq!(state.baseline(&id("/a", "/b")), Some("h1"));
        assert_eq!(state.baseline(&id("/a", "/c")), None);
    }

    #[test]
    fn set_replaces_instead_of_duplicating() {
        let mut state = State::default();
        state.set(id("/a", "/b"), "h1".into());
        state.set(id("/a", "/b"), "h2".into());
        assert_eq!(state.baseline(&id("/a", "/b")), Some("h2"));
        assert_eq!(state.baselines.len(), 1);
    }

    #[test]
    fn replicas_of_one_source_keep_their_own_baselines() {
        let mut state = State::default();
        state.set(id("/a", "/b"), "hb".into());
        state.set(id("/a", "/c"), "hc".into());
        assert_eq!(state.baseline(&id("/a", "/b")), Some("hb"));
        assert_eq!(state.baseline(&id("/a", "/c")), Some("hc"));
    }

    #[test]
    fn json_lists_each_pair_with_its_ends() -> Result<()> {
        let mut state = State::default();
        state.set(id("/a", "/b"), "h".into());
        assert_eq!(
            serde_json::to_string(&state)?,
            r#"{"baselines":[{"pair":{"from":"/a","to":"/b"},"hash":"h"}]}"#
        );
        Ok(())
    }

    #[test]
    fn the_old_keyed_by_text_file_loads_as_empty() -> Result<()> {
        let old = r#"{"/a -> /b":"h"}"#;
        assert!(serde_json::from_str::<State>(old)?.is_empty());
        assert!(serde_json::from_str::<State>("{}")?.is_empty());
        Ok(())
    }
}
