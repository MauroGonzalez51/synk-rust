use std::{
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use anyhow::{Context, Result};
use walkdir::WalkDir;

// (relative path, size, mtime in whole seconds). Contents are never read:
// borg repos are huge and segments are immutable.
type Entry = (PathBuf, u64, u64);

pub fn hash_dir(root: &Path) -> Result<String> {
    let mut entries = collect(root)?;
    entries.sort();
    Ok(digest(&entries))
}

pub fn empty_hash() -> String {
    digest(&[])
}

fn collect(root: &Path) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for entry in WalkDir::new(root) {
        let entry = entry.with_context(|| format!("walk {}", root.display()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let meta = entry.metadata()?;
        let rel = entry.path().strip_prefix(root)?.to_path_buf();
        entries.push((rel, meta.len(), mtime_secs(&meta)?));
    }
    Ok(entries)
}

fn mtime_secs(meta: &fs::Metadata) -> Result<u64> {
    Ok(meta.modified()?.duration_since(UNIX_EPOCH)?.as_secs())
}

fn digest(entries: &[Entry]) -> String {
    let mut hasher = blake3::Hasher::new();
    for (rel, len, mtime) in entries {
        hasher.update(rel.as_os_str().as_encoded_bytes());
        hasher.update(&[0]);
        hasher.update(&len.to_le_bytes());
        hasher.update(&mtime.to_le_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::testutil::temp_dir;

    fn write(root: &Path, rel: &str, content: &str, mtime: Duration) -> Result<()> {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().context("no parent")?)?;
        fs::write(&path, content)?;
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(UNIX_EPOCH + mtime)?;
        Ok(())
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn empty_dir_hashes_to_empty_hash() -> Result<()> {
        let dir = temp_dir("manifest-empty")?;
        assert_eq!(hash_dir(&dir)?, empty_hash());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn same_layout_in_different_roots_hashes_equal() -> Result<()> {
        let one = temp_dir("manifest-root-one")?;
        let two = temp_dir("manifest-root-two")?;
        for root in [&one, &two] {
            write(root, "data/0", "abc", secs(100))?;
            write(root, "index.1", "xyz", secs(200))?;
        }
        assert_eq!(hash_dir(&one)?, hash_dir(&two)?);
        fs::remove_dir_all(one)?;
        fs::remove_dir_all(two)?;
        Ok(())
    }

    #[test]
    fn creation_order_does_not_matter() -> Result<()> {
        let one = temp_dir("manifest-order-one")?;
        let two = temp_dir("manifest-order-two")?;
        write(&one, "a", "1", secs(1))?;
        write(&one, "b", "2", secs(2))?;
        write(&two, "b", "2", secs(2))?;
        write(&two, "a", "1", secs(1))?;
        assert_eq!(hash_dir(&one)?, hash_dir(&two)?);
        fs::remove_dir_all(one)?;
        fs::remove_dir_all(two)?;
        Ok(())
    }

    #[test]
    fn detects_add_remove_resize_and_new_mtime() -> Result<()> {
        let dir = temp_dir("manifest-changes")?;
        write(&dir, "a", "x", secs(100))?;
        let base = hash_dir(&dir)?;

        write(&dir, "b", "y", secs(100))?;
        let added = hash_dir(&dir)?;
        assert_ne!(added, base);

        fs::remove_file(dir.join("b"))?;
        assert_eq!(hash_dir(&dir)?, base);

        write(&dir, "a", "xx", secs(100))?;
        assert_ne!(hash_dir(&dir)?, base);

        write(&dir, "a", "x", secs(101))?;
        assert_ne!(hash_dir(&dir)?, base);

        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn detects_rename_and_move_between_dirs() -> Result<()> {
        let dir = temp_dir("manifest-rename")?;
        write(&dir, "a", "x", secs(100))?;
        let base = hash_dir(&dir)?;

        fs::rename(dir.join("a"), dir.join("b"))?;
        let renamed = hash_dir(&dir)?;
        assert_ne!(renamed, base);

        fs::create_dir_all(dir.join("sub"))?;
        fs::rename(dir.join("b"), dir.join("sub/b"))?;
        assert_ne!(hash_dir(&dir)?, renamed);

        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn sub_second_mtime_is_ignored() -> Result<()> {
        let one = temp_dir("manifest-subsec-one")?;
        let two = temp_dir("manifest-subsec-two")?;
        write(&one, "a", "x", secs(100))?;
        write(&two, "a", "x", secs(100) + Duration::from_millis(500))?;
        assert_eq!(hash_dir(&one)?, hash_dir(&two)?);
        fs::remove_dir_all(one)?;
        fs::remove_dir_all(two)?;
        Ok(())
    }

    #[test]
    fn empty_dirs_and_symlinks_are_ignored() -> Result<()> {
        let dir = temp_dir("manifest-ignored")?;
        write(&dir, "a", "x", secs(100))?;
        let base = hash_dir(&dir)?;

        fs::create_dir_all(dir.join("empty"))?;
        std::os::unix::fs::symlink(dir.join("a"), dir.join("link"))?;
        assert_eq!(hash_dir(&dir)?, base);

        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn missing_root_is_an_error() -> Result<()> {
        let dir = temp_dir("manifest-missing")?;
        assert!(hash_dir(&dir.join("nope")).is_err());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn mtime_before_epoch_is_an_error() -> Result<()> {
        let dir = temp_dir("manifest-pre-epoch")?;
        let path = dir.join("a");
        fs::write(&path, "x")?;
        let before = SystemTime::UNIX_EPOCH - Duration::from_secs(10);
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(before)?;
        assert!(hash_dir(&dir).is_err());
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
