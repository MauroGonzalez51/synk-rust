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

/// An rsync throttled to ~1 KB/s, so it stays alive. The caller kills it.
pub fn slow_rsync(dir: &std::path::Path) -> Result<std::process::Child> {
    use std::process::{Command, Stdio};

    let src = dir.join("big");
    fs::write(&src, vec![0u8; 5_000_000])?;
    let dst = dir.join("slow-dst");
    fs::create_dir_all(&dst)?;
    Ok(Command::new("rsync")
        .arg("--bwlimit=1")
        .arg(&src)
        .arg(&dst)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?)
}

/// A pair id for tests.
pub fn id(from: &str, to: &str) -> crate::config::PairId {
    crate::config::PairId {
        from: from.into(),
        to: to.into(),
    }
}
