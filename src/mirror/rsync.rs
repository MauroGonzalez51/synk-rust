use std::{
    ffi::OsString,
    io::Read,
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};

use super::progress::{self, Progress, Segments};

pub(super) enum Event {
    /// rsync's pid, as soon as it exists.
    Started(u32),
    Progress(Progress),
}

/// Runs rsync and waits, reporting its progress meanwhile when this rsync can. The
/// progress flags need rsync 3.1; without them rsync still syncs, just silently.
/// `--no-inc-recursive` makes it scan everything first, so the percentage does not jump.
pub(super) fn rsync(src: &Path, dst: &Path, on_event: &mut dyn FnMut(Event)) -> Result<()> {
    let mut command = Command::new("rsync");
    command.args(["-a", "--delete"]);
    if supports_progress(version()) {
        command
            .args(["--info=progress2", "--no-inc-recursive"])
            .stdout(Stdio::piped());
    }
    let mut child = command
        .arg(dir_arg(src))
        .arg(dir_arg(dst))
        .spawn()
        .context("run rsync")?;
    on_event(Event::Started(child.id()));

    if let Some(stdout) = child.stdout.take() {
        forward_progress(stdout, on_event)?;
    }
    let status = child.wait().context("wait for rsync")?;
    if !status.success() {
        bail!("rsync failed: {status}");
    }
    Ok(())
}

fn forward_progress(mut stdout: impl Read, on_event: &mut dyn FnMut(Event)) -> Result<()> {
    let mut segments = Segments::default();
    let mut chunk = [0u8; 4096];
    loop {
        let read = stdout.read(&mut chunk).context("read rsync progress")?;
        if read == 0 {
            break;
        }
        for segment in segments.feed(&chunk[..read]) {
            if let Some(progress) = progress::parse(&segment) {
                on_event(Event::Progress(progress));
            }
        }
    }
    if let Some(progress) = segments.finish().and_then(|tail| progress::parse(&tail)) {
        on_event(Event::Progress(progress));
    }
    Ok(())
}

// Unknown version: assume the worst. Plain flags work everywhere.
fn supports_progress(version: Option<(u32, u32)>) -> bool {
    version.is_some_and(|version| version >= (3, 1))
}

fn version() -> Option<(u32, u32)> {
    let output = Command::new("rsync").arg("--version").output().ok()?;
    parse_version(&String::from_utf8_lossy(&output.stdout))
}

// `rsync  version 3.5.2-g41bbd895  protocol version 33`. Some builds print `v3.2.7`.
fn parse_version(text: &str) -> Option<(u32, u32)> {
    let after = text.lines().next()?.split("version").nth(1)?.trim_start();
    let number = after
        .strip_prefix('v')
        .unwrap_or(after)
        .split_whitespace()
        .next()?;
    let mut parts = number.split('.').map(leading_number);
    Some((parts.next()??, parts.next()??))
}

fn leading_number(text: &str) -> Option<u32> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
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

    #[test]
    fn reads_the_version_from_the_first_line() {
        assert_eq!(
            parse_version("rsync  version 3.5.2-g41bbd895  protocol version 33\nCopyright"),
            Some((3, 5))
        );
        assert_eq!(
            parse_version("rsync  version v3.2.7  protocol version 31"),
            Some((3, 2))
        );
        assert_eq!(
            parse_version("rsync  version 2.6.9  protocol version 29"),
            Some((2, 6))
        );
        assert_eq!(
            parse_version("rsync  version 3.1.0pre1  protocol version 31"),
            Some((3, 1))
        );
    }

    #[test]
    fn unreadable_versions_are_none() {
        for text in [
            "",
            "rsync: command not found",
            "version",
            "rsync version x.y",
            "rsync version 3",
        ] {
            assert_eq!(parse_version(text), None, "{text:?}");
        }
    }

    #[test]
    fn progress_needs_rsync_3_1_and_unknown_means_no() {
        assert!(supports_progress(Some((3, 1))));
        assert!(supports_progress(Some((3, 5))));
        assert!(supports_progress(Some((4, 0))));
        assert!(!supports_progress(Some((3, 0))));
        assert!(!supports_progress(Some((2, 6))));
        assert!(!supports_progress(None));
    }

    #[test]
    fn the_installed_rsync_reports_a_version() {
        assert!(version().is_some(), "rsync --version output changed shape");
    }

    #[test]
    fn progress_lines_split_across_reads_are_still_forwarded() -> Result<()> {
        let stream: &[u8] =
            b"\n  1,000B  50%  1.00kB/s  0:00:01\r  2,000B 100%  1.00kB/s  0:00:00 (xfr#1)\n";
        let mut seen = Vec::new();
        forward_progress(stream, &mut |event| {
            if let Event::Progress(p) = event {
                seen.push(p.percent);
            }
        })?;
        assert_eq!(seen, [50, 100]);
        Ok(())
    }
}
