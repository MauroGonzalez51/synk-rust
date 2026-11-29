use std::collections::HashMap;

use anyhow::{Context, Result};

use crate::store::JsonFile;

// Pair key -> manifest hash of the last successful sync.
pub type State = HashMap<String, String>;

pub fn file() -> Result<JsonFile<State>> {
    let base = dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .context("no state directory")?;
    Ok(JsonFile::new(base.join("synk").join("state.json")))
}
