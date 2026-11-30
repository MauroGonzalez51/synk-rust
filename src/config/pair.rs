use std::{
    fmt, fs,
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

/// Which pair, by its resolved ends. Data, not a joined string: state, status and the
/// running record are all keyed by this.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PairId {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// For people to read (logs, status). Never parse it back.
impl fmt::Display for PairId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} -> {}", self.from.display(), self.to.display())
    }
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

    pub fn id(&self) -> PairId {
        PairId {
            from: self.from.clone(),
            to: self.to.clone(),
        }
    }

    pub fn label(&self) -> String {
        self.id().to_string()
    }

    /// The first end that is certainly not there, e.g. an unmounted disk.
    /// An end that cannot be checked (permissions) does not count.
    pub fn missing_end(&self) -> Option<&Path> {
        [self.from.as_path(), self.to.as_path()]
            .into_iter()
            .find(|end| matches!(end.try_exists(), Ok(false)))
    }

    fn validate(&self) -> Result<()> {
        if self.delay < MIN_DELAY_MS {
            bail!(
                "{}: delay {} ms below minimum {MIN_DELAY_MS} ms",
                self.label(),
                self.delay
            );
        }
        if self.from.starts_with(&self.to) || self.to.starts_with(&self.from) {
            bail!("{}: paths must not be equal or nested", self.label());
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
    fn missing_end_names_the_end_that_is_not_there() -> Result<()> {
        let dir = temp_dir("pair-missing-end")?;
        let (a, b) = (dir.join("a"), dir.join("b"));
        let ends = || pair(&a, &b, MIN_DELAY_MS).resolve();

        assert_eq!(ends()?.missing_end(), Some(a.as_path()));
        fs::create_dir_all(&a)?;
        assert_eq!(ends()?.missing_end(), Some(b.as_path()));
        fs::create_dir_all(&b)?;
        assert_eq!(ends()?.missing_end(), None);
        fs::remove_dir_all(dir)?;
        Ok(())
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

    #[test]
    fn id_is_the_two_resolved_ends() -> Result<()> {
        let resolved = pair("/a", "/b", MIN_DELAY_MS).resolve()?;
        assert_eq!(
            resolved.id(),
            PairId {
                from: PathBuf::from("/a"),
                to: PathBuf::from("/b"),
            }
        );
        Ok(())
    }

    #[test]
    fn ids_that_would_print_alike_stay_different() -> Result<()> {
        let tricky = pair("/a -> /b", "/c", MIN_DELAY_MS).resolve()?;
        let plain = pair("/a", "/b -> /c", MIN_DELAY_MS).resolve()?;
        assert_eq!(tricky.label(), plain.label());
        assert_ne!(tricky.id(), plain.id());
        Ok(())
    }

    #[test]
    fn label_reads_from_arrow_to() -> Result<()> {
        assert_eq!(
            pair("/a", "/b", MIN_DELAY_MS).resolve()?.label(),
            "/a -> /b"
        );
        Ok(())
    }

    #[test]
    fn id_serializes_as_an_object_with_both_ends() -> Result<()> {
        let id = pair("/a", "/b", MIN_DELAY_MS).resolve()?.id();
        assert_eq!(serde_json::to_string(&id)?, r#"{"from":"/a","to":"/b"}"#);
        Ok(())
    }
}
