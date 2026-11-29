use std::{collections::HashMap, path::PathBuf};

use anyhow::{Context, Result};

use crate::store::JsonFile;

// Pair key -> manifest hash of the last successful sync.
pub type State = HashMap<String, String>;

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
