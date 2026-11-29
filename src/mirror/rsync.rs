use std::{ffi::OsString, path::Path, process::Command};

use anyhow::{Context, Result, bail};

pub(super) fn rsync(src: &Path, dst: &Path) -> Result<()> {
    let status = Command::new("rsync")
        .arg("-a")
        .arg("--delete")
        .arg(dir_arg(src))
        .arg(dir_arg(dst))
        .status()
        .context("run rsync")?;
    if !status.success() {
        bail!("rsync failed: {status}");
    }
    Ok(())
}

// Trailing slash: copy contents of src into dst, not src itself.
fn dir_arg(path: &Path) -> OsString {
    let mut arg = path.as_os_str().to_owned();
    arg.push("/");
    arg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_arg_adds_trailing_slash() {
        assert_eq!(dir_arg(Path::new("/a/b")), OsString::from("/a/b/"));
    }
}
