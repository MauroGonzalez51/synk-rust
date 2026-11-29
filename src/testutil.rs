use std::{fs, path::PathBuf};

use anyhow::Result;

/// Fresh empty dir under the system temp dir. `name` must be unique across tests.
pub fn temp_dir(name: &str) -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("synk-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Single-direction pair with the given ends, as typed in the config.
pub fn pair(
    from: impl AsRef<std::path::Path>,
    to: impl AsRef<std::path::Path>,
    delay: u64,
) -> crate::config::Pair {
    crate::config::Pair {
        from: from.as_ref().to_path_buf(),
        to: to.as_ref().to_path_buf(),
        direction: crate::config::Direction::Single,
        delay,
    }
}
