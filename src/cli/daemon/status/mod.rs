mod render;

use std::{
    io::{self, IsTerminal, Write},
    process::Command,
    thread,
    time::Duration,
};

use anyhow::Result;

use super::SERVICE;
use crate::{config, running, status};
use render::{Activity, Service};

const CLEAR_SCREEN: &str = "\x1b[2J\x1b[H";

pub(super) fn run(watch: bool, interval: u64) -> Result<()> {
    let mut out = io::stdout().lock();
    if !watch {
        write!(out, "{}", snapshot()?)?;
        return Ok(());
    }
    // Clear the screen only for a person at a terminal, not when piped.
    let clear = out.is_terminal();
    loop {
        write!(out, "{}", frame(&snapshot()?, interval, clear))?;
        out.flush()?;
        thread::sleep(Duration::from_secs(interval));
    }
}

fn frame(snapshot: &str, interval: u64, clear: bool) -> String {
    if clear {
        return format!("{CLEAR_SCREEN}{snapshot}\nevery {interval} s, Ctrl-C to quit\n");
    }
    format!("{snapshot}\n")
}

fn snapshot() -> Result<String> {
    let config = config::file()?.load()?;
    let status = status::file()?.load_or_reset();
    let service = Service {
        active: probe("is-active"),
        enabled: probe("is-enabled"),
    };
    let activity = activity(running::file()?.load_or_reset().current);
    let rows = render::rows(&config, &status);
    Ok(render::render(
        &service,
        &activity,
        &rows,
        status::now_secs(),
    ))
}

// A record with its rsync still alive is a sync in progress. Otherwise it was cut short.
fn activity(current: Option<running::Run>) -> Activity {
    match current {
        None => Activity::Idle,
        Some(run) if running::rsync_alive(run.pid) => Activity::Syncing(run),
        Some(run) => Activity::Interrupted(run),
    }
}

fn probe_command(verb: &str) -> Command {
    let mut command = Command::new("systemctl");
    command.args(["--user", verb, SERVICE]);
    command
}

// `is-active` exits non-zero for a stopped unit but still prints its state.
fn probe(verb: &str) -> String {
    match probe_command(verb).output() {
        Ok(output) => parse(&output.stdout),
        Err(_) => "unknown".to_string(),
    }
}

fn parse(stdout: &[u8]) -> String {
    let text = String::from_utf8_lossy(stdout).trim().to_string();
    if text.is_empty() {
        return "unknown".to_string();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_frames_clear_the_screen_and_say_how_to_quit() {
        let out = frame("service: active (enabled)\n", 3, true);
        assert!(out.starts_with(CLEAR_SCREEN));
        assert!(out.contains("service: active (enabled)"));
        assert!(out.contains("every 3 s, Ctrl-C to quit"));
    }

    #[test]
    fn piped_frames_have_no_escape_codes_and_are_separated() {
        let out = frame("service: active (enabled)\n", 3, false);
        assert!(!out.contains('\x1b'));
        assert!(out.ends_with("\n\n"));
    }

    #[test]
    fn probe_asks_systemctl_user_about_the_service() {
        let command = probe_command("is-active");
        assert_eq!(command.get_program(), "systemctl");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["--user", "is-active", "synk"]);
    }

    fn run_with_pid(pid: u32) -> running::Run {
        running::Run {
            pair: crate::testutil::id("/a", "/b"),
            transfer: crate::mirror::Transfer::Push,
            pid,
            since: 1,
            progress: None,
        }
    }

    #[test]
    fn no_record_is_idle() {
        assert!(matches!(activity(None), Activity::Idle));
    }

    #[test]
    fn record_with_a_dead_rsync_is_interrupted() {
        let activity = activity(Some(run_with_pid(u32::MAX)));
        assert!(matches!(activity, Activity::Interrupted(_)));
    }

    #[test]
    fn record_with_a_live_rsync_is_syncing() -> Result<()> {
        let dir = crate::testutil::temp_dir("status-activity")?;
        let mut child = crate::testutil::slow_rsync(&dir)?;

        assert!(matches!(
            activity(Some(run_with_pid(child.id()))),
            Activity::Syncing(_)
        ));

        child.kill()?;
        child.wait()?;
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn parse_trims_the_state() {
        assert_eq!(parse(b"active\n"), "active");
        assert_eq!(parse(b"inactive\n"), "inactive");
    }

    #[test]
    fn parse_empty_output_is_unknown() {
        assert_eq!(parse(b""), "unknown");
        assert_eq!(parse(b"  \n"), "unknown");
    }
}
