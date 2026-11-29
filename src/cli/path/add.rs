use std::fs;

use anyhow::{Context, Result, bail};

use crate::{
    config::{Config, Pair},
    store::JsonFile,
};

/// Saves the pair. Returns true when the destination did not exist and was created.
pub(super) fn add(file: &JsonFile<Config>, pair: Pair) -> Result<bool> {
    let resolved = pair.resolve()?;
    if !resolved.from.is_dir() {
        bail!("source {} is not a directory", resolved.from.display());
    }

    let mut config = file.load()?;
    config.add(pair)?;
    let created = !resolved.to.exists();
    fs::create_dir_all(&resolved.to)
        .with_context(|| format!("create {}", resolved.to.display()))?;
    file.save(&config)?;
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::MIN_DELAY_MS,
        testutil::{pair, temp_dir},
    };

    #[test]
    fn saves_pair_and_creates_destination() -> Result<()> {
        let dir = temp_dir("add-ok")?;
        let from = dir.join("from");
        let to = dir.join("replicas/to");
        fs::create_dir_all(&from)?;
        let file = JsonFile::new(dir.join("config.json"));

        assert!(add(&file, pair(&from, &to, MIN_DELAY_MS))?);

        assert!(to.is_dir());
        assert_eq!(file.load()?.paths.len(), 1);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn existing_destination_is_not_reported_as_created() -> Result<()> {
        let dir = temp_dir("add-existing-to")?;
        let (from, to) = (dir.join("from"), dir.join("to"));
        fs::create_dir_all(&from)?;
        fs::create_dir_all(&to)?;
        let file = JsonFile::new(dir.join("config.json"));

        assert!(!add(&file, pair(&from, &to, MIN_DELAY_MS))?);

        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn rejects_missing_source_and_creates_nothing() -> Result<()> {
        let dir = temp_dir("add-missing")?;
        let to = dir.join("to");
        let file = JsonFile::new(dir.join("config.json"));

        assert!(add(&file, pair(dir.join("nope"), &to, MIN_DELAY_MS)).is_err());

        assert!(!to.exists());
        assert!(file.load()?.paths.is_empty());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn rejects_file_as_source() -> Result<()> {
        let dir = temp_dir("add-file-source")?;
        let from = dir.join("file.txt");
        fs::write(&from, "x")?;
        let file = JsonFile::new(dir.join("config.json"));

        assert!(add(&file, pair(&from, dir.join("to"), MIN_DELAY_MS)).is_err());

        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn rejects_invalid_pair_and_creates_nothing() -> Result<()> {
        let dir = temp_dir("add-invalid")?;
        let from = dir.join("from");
        fs::create_dir_all(&from)?;
        let nested = from.join("replica");
        let file = JsonFile::new(dir.join("config.json"));

        assert!(add(&file, pair(&from, &nested, MIN_DELAY_MS)).is_err());

        assert!(!nested.exists());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn rejects_duplicate() -> Result<()> {
        let dir = temp_dir("add-dup")?;
        let from = dir.join("from");
        fs::create_dir_all(&from)?;
        let to = dir.join("to");
        let file = JsonFile::new(dir.join("config.json"));

        add(&file, pair(&from, &to, MIN_DELAY_MS))?;
        assert!(add(&file, pair(&from, &to, MIN_DELAY_MS)).is_err());

        assert_eq!(file.load()?.paths.len(), 1);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
