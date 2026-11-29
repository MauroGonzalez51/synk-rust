use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::Write,
    path::Path,
};

use anyhow::{Result, bail};

/// One daemon at a time. The kernel drops the lock when the process dies, so it never
/// goes stale. The pid in the file is only there to name the holder.
pub(super) fn acquire(path: &Path) -> Result<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => bail!("daemon already running (pid {})", holder(path)),
        Err(TryLockError::Error(e)) => return Err(e.into()),
    }
    file.set_len(0)?;
    write!(file, "{}", std::process::id())?;
    Ok(file)
}

fn holder(path: &Path) -> String {
    match fs::read_to_string(path) {
        Ok(pid) if !pid.trim().is_empty() => pid.trim().to_string(),
        _ => "unknown".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    #[test]
    fn second_holder_is_refused_and_names_the_first() -> Result<()> {
        let dir = temp_dir("lock-second")?;
        let path = dir.join("daemon.lock");
        let _first = acquire(&path)?;

        let error = acquire(&path).expect_err("lock is taken").to_string();

        assert_eq!(
            error,
            format!("daemon already running (pid {})", std::process::id())
        );
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn lock_is_released_when_the_holder_goes_away() -> Result<()> {
        let dir = temp_dir("lock-release")?;
        let path = dir.join("daemon.lock");
        drop(acquire(&path)?);
        let _again = acquire(&path)?;
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn creates_missing_parent_directories() -> Result<()> {
        let dir = temp_dir("lock-parents")?;
        let _lock = acquire(&dir.join("a/b/daemon.lock"))?;
        assert!(dir.join("a/b/daemon.lock").exists());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn unknown_holder_when_the_file_is_empty() -> Result<()> {
        let dir = temp_dir("lock-unknown")?;
        let path = dir.join("daemon.lock");
        fs::write(&path, "")?;
        assert_eq!(holder(&path), "unknown");
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
