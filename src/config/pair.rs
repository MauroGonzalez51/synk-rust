use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

pub const MIN_DELAY_MS: u64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Single,
    Both,
}

/// A pair as written in the config file: paths exactly as the user typed them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pair {
    pub from: PathBuf,
    pub to: PathBuf,
    pub direction: Direction,
    /// Quiet time in ms: no change anywhere under the watched dirs before syncing.
    pub delay: u64,
}

/// A validated pair for runtime: absolute, `~` expanded, symlinks resolved when the path exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPair {
    pub from: PathBuf,
    pub to: PathBuf,
    pub direction: Direction,
    pub delay: u64,
}

impl Pair {
    pub fn resolve(&self) -> Result<ResolvedPair> {
        let resolved = ResolvedPair {
            from: expand(&self.from)?,
            to: expand(&self.to)?,
            direction: self.direction,
            delay: self.delay,
        };
        resolved.validate()?;
        Ok(resolved)
    }

    /// Same pair ends, whatever the spelling (`~/x` vs `/home/me/x`).
    pub(super) fn matches(&self, from: &Path, to: &Path) -> bool {
        same(&self.from, from) && same(&self.to, to)
    }
}

impl ResolvedPair {
    pub fn delay(&self) -> Duration {
        Duration::from_millis(self.delay)
    }

    pub fn key(&self) -> String {
        format!("{} -> {}", self.from.display(), self.to.display())
    }

    fn validate(&self) -> Result<()> {
        if self.delay < MIN_DELAY_MS {
            bail!(
                "{}: delay {} ms below minimum {MIN_DELAY_MS} ms",
                self.key(),
                self.delay
            );
        }
        if self.from.starts_with(&self.to) || self.to.starts_with(&self.from) {
            bail!("{}: paths must not be equal or nested", self.key());
        }
        Ok(())
    }
}

fn expand(path: &Path) -> Result<PathBuf> {
    let expanded = match path.strip_prefix("~") {
        Ok(rest) => dirs::home_dir().context("no home directory")?.join(rest),
        Err(_) => path.to_path_buf(),
    };
    if !expanded.is_absolute() {
        bail!("{}: path must be absolute or start with ~", path.display());
    }
    // Missing path (unmounted replica disk) stays as written.
    Ok(fs::canonicalize(&expanded).unwrap_or(expanded))
}

fn same(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    matches!((expand(a), expand(b)), (Ok(a), Ok(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{pair, temp_dir};

    #[test]
    fn rejects_short_delay() {
        assert!(pair("/a", "/b", MIN_DELAY_MS - 1).resolve().is_err());
        assert!(pair("/a", "/b", MIN_DELAY_MS).resolve().is_ok());
    }

    #[test]
    fn rejects_equal_or_nested_paths() {
        assert!(pair("/a", "/a", MIN_DELAY_MS).resolve().is_err());
        assert!(pair("/a", "/a/b", MIN_DELAY_MS).resolve().is_err());
        assert!(pair("/a/b", "/a", MIN_DELAY_MS).resolve().is_err());
        assert!(pair("/a", "/ab", MIN_DELAY_MS).resolve().is_ok());
    }

    #[test]
    fn rejects_relative_paths() {
        assert!(pair("a", "/b", MIN_DELAY_MS).resolve().is_err());
        assert!(pair("/a", "../b", MIN_DELAY_MS).resolve().is_err());
    }

    #[test]
    fn tilde_expands_to_home() -> Result<()> {
        let home = dirs::home_dir().context("no home")?;
        let resolved = pair("~/synk-no-such-dir", "/b", MIN_DELAY_MS).resolve()?;
        assert_eq!(resolved.from, home.join("synk-no-such-dir"));
        Ok(())
    }

    #[test]
    fn symlinked_nesting_is_caught() -> Result<()> {
        let dir = temp_dir("pair-symlink")?;
        let real = dir.join("real");
        fs::create_dir_all(real.join("sub"))?;
        let link = dir.join("link");
        std::os::unix::fs::symlink(&real, &link)?;

        assert!(
            pair(&link, real.join("sub"), MIN_DELAY_MS)
                .resolve()
                .is_err()
        );
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn direction_serializes_lowercase() -> Result<()> {
        assert_eq!(serde_json::to_string(&Direction::Both)?, "\"both\"");
        Ok(())
    }
}
