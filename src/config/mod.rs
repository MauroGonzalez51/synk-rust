mod pair;

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::store::JsonFile;

pub use pair::{Direction, MIN_DELAY_MS, Pair, PairId, ResolvedPair};

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub paths: Vec<Pair>,
}

impl Config {
    pub fn add(&mut self, pair: Pair) -> Result<()> {
        let resolved = pair.resolve()?;
        if self
            .paths
            .iter()
            .any(|p| p.matches(&resolved.from, &resolved.to))
        {
            bail!("{}: already configured", resolved.label());
        }
        self.paths.push(pair);
        Ok(())
    }

    pub fn remove(&mut self, from: &Path, to: &Path) -> Result<()> {
        let before = self.paths.len();
        self.paths.retain(|p| !p.matches(from, to));
        if self.paths.len() == before {
            bail!("{} -> {}: not configured", from.display(), to.display());
        }
        Ok(())
    }
}

pub fn file() -> Result<JsonFile<Config>> {
    let base = dirs::config_dir().context("no config directory")?;
    Ok(JsonFile::new(base.join("synk.d").join("config.json")))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::testutil::pair;

    #[test]
    fn add_rejects_duplicates_but_allows_second_replica() -> Result<()> {
        let mut config = Config::default();
        config.add(pair("/a", "/b", MIN_DELAY_MS))?;
        assert!(config.add(pair("/a", "/b", MIN_DELAY_MS)).is_err());
        config.add(pair("/a", "/c", MIN_DELAY_MS))?;
        assert_eq!(config.paths.len(), 2);
        Ok(())
    }

    #[test]
    fn add_rejects_invalid_pair() {
        let mut config = Config::default();
        assert!(config.add(pair("/a", "/a/b", MIN_DELAY_MS)).is_err());
        assert!(config.paths.is_empty());
    }

    #[test]
    fn add_detects_duplicate_across_spellings() -> Result<()> {
        let home = dirs::home_dir().context("no home")?;
        let mut config = Config::default();
        config.add(pair("~/synk-x", "/b", MIN_DELAY_MS))?;
        assert!(
            config
                .add(pair(home.join("synk-x"), "/b", MIN_DELAY_MS))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn remove_matches_both_ends() -> Result<()> {
        let mut config = Config::default();
        config.add(pair("/a", "/b", MIN_DELAY_MS))?;
        config.add(pair("/a", "/c", MIN_DELAY_MS))?;
        config.remove(Path::new("/a"), Path::new("/b"))?;
        assert_eq!(config.paths.len(), 1);
        assert!(config.remove(Path::new("/a"), Path::new("/b")).is_err());
        Ok(())
    }

    #[test]
    fn remove_accepts_another_spelling() -> Result<()> {
        let home = dirs::home_dir().context("no home")?;
        let mut config = Config::default();
        config.add(pair("~/synk-x", "/b", MIN_DELAY_MS))?;
        config.remove(&home.join("synk-x"), Path::new("/b"))?;
        assert!(config.paths.is_empty());
        Ok(())
    }

    #[test]
    fn config_keeps_paths_as_typed() -> Result<()> {
        let mut config = Config::default();
        config.add(pair("~/synk-x", "/b", MIN_DELAY_MS))?;
        assert_eq!(config.paths[0].from, PathBuf::from("~/synk-x"));
        Ok(())
    }
}
