use std::path::Path;

use anyhow::Result;

use crate::{config::Config, store::JsonFile};

pub(super) fn remove(file: &JsonFile<Config>, from: &Path, to: &Path) -> Result<()> {
    let mut config = file.load()?;
    config.remove(from, to)?;
    file.save(&config)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{
        config::MIN_DELAY_MS,
        testutil::{pair, temp_dir},
    };

    #[test]
    fn deletes_only_the_matching_pair() -> Result<()> {
        let dir = temp_dir("remove-one")?;
        let (from, one, two) = (dir.join("from"), dir.join("one"), dir.join("two"));
        let file = JsonFile::new(dir.join("config.json"));
        let mut config = Config::default();
        config.add(pair(&from, &one, MIN_DELAY_MS))?;
        config.add(pair(&from, &two, MIN_DELAY_MS))?;
        file.save(&config)?;

        remove(&file, &from, &one)?;

        let paths = file.load()?.paths;
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].to, two);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn unknown_pair_fails_and_keeps_config() -> Result<()> {
        let dir = temp_dir("remove-unknown")?;
        let file = JsonFile::new(dir.join("config.json"));
        let mut config = Config::default();
        config.add(pair("/a", "/b", MIN_DELAY_MS))?;
        file.save(&config)?;

        assert!(remove(&file, Path::new("/a"), Path::new("/c")).is_err());

        assert_eq!(file.load()?.paths.len(), 1);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
