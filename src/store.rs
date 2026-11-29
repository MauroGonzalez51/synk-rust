use std::{
    fs,
    io::ErrorKind,
    marker::PhantomData,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};

/// A JSON file holding one `T`. Missing file loads as `T::default()`.
pub struct JsonFile<T> {
    path: PathBuf,
    _marker: PhantomData<T>,
}

impl<T: Serialize + DeserializeOwned + Default> JsonFile<T> {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            _marker: PhantomData,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<T> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("parse {}", self.path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(T::default()),
            Err(e) => Err(e).with_context(|| format!("read {}", self.path.display())),
        }
    }

    /// For files that only cache what the daemon learned: if unreadable, say so and start
    /// empty instead of refusing to run.
    pub fn load_or_reset(&self) -> T {
        self.load().unwrap_or_else(|e| {
            eprintln!("synk: ignoring {}: {e:#}", self.path.display());
            T::default()
        })
    }

    // Write to a temp file then rename: readers never see a half-written file.
    pub fn save(&self, value: &T) -> Result<()> {
        let parent = self.path.parent().context("path has no parent")?;
        fs::create_dir_all(parent)?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(value)?)
            .with_context(|| format!("write {}", tmp.display()))?;
        fs::rename(&tmp, &self.path).with_context(|| format!("rename to {}", self.path.display()))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::testutil::temp_dir;

    type Map = HashMap<String, String>;

    #[test]
    fn missing_file_loads_default() -> Result<()> {
        let dir = temp_dir("store-missing")?;
        let file = JsonFile::<Map>::new(dir.join("nope.json"));
        assert!(file.load()?.is_empty());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn save_then_load_roundtrips_and_creates_parents() -> Result<()> {
        let dir = temp_dir("store-roundtrip")?;
        let file = JsonFile::<Map>::new(dir.join("deep/er/f.json"));
        let value = Map::from([("k".to_string(), "v".to_string())]);
        file.save(&value)?;
        assert_eq!(file.load()?, value);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn save_leaves_no_temp_file() -> Result<()> {
        let dir = temp_dir("store-tmpfile")?;
        let file = JsonFile::<Map>::new(dir.join("f.json"));
        file.save(&Map::new())?;
        assert!(!dir.join("f.json.tmp").exists());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn corrupt_file_is_an_error() -> Result<()> {
        let dir = temp_dir("store-corrupt")?;
        let path = dir.join("f.json");
        fs::write(&path, b"{not json")?;
        assert!(JsonFile::<Map>::new(path).load().is_err());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn load_or_reset_starts_empty_on_a_corrupt_file() -> Result<()> {
        let dir = temp_dir("store-reset")?;
        let path = dir.join("f.json");
        fs::write(&path, b"{not json")?;
        assert!(JsonFile::<Map>::new(path).load_or_reset().is_empty());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn load_or_reset_keeps_a_good_file() -> Result<()> {
        let dir = temp_dir("store-keep")?;
        let file = JsonFile::<Map>::new(dir.join("f.json"));
        let value = Map::from([("k".to_string(), "v".to_string())]);
        file.save(&value)?;
        assert_eq!(file.load_or_reset(), value);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
