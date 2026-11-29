use std::{ffi::OsString, path::Path, process::Command};

use anyhow::{Context, Result, bail};

/// Runs rsync and waits. `on_start` gets the child's pid as soon as it exists.
pub(super) fn rsync(src: &Path, dst: &Path, on_start: &mut dyn FnMut(u32)) -> Result<()> {
    let mut child = Command::new("rsync")
        .arg("-a")
        .arg("--delete")
        .arg(dir_arg(src))
        .arg(dir_arg(dst))
        .spawn()
        .context("run rsync")?;
    on_start(child.id());
    let status = child.wait().context("wait for rsync")?;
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
