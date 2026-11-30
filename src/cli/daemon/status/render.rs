use std::path::PathBuf;

use crate::{
    config::{Config, Direction, PairId},
    mirror::{Progress, Transfer},
    running::Run,
    status::{Health, LastCopy, Status},
};

pub(super) struct Service {
    pub active: String,
    pub enabled: String,
}

pub(super) enum Activity {
    Idle,
    /// An rsync is copying right now.
    Syncing(Run),
    /// The daemon died mid-sync. The next daemon resumes it.
    Interrupted(Run),
}

pub(super) enum RowState {
    Invalid(String),
    Pending,
    Synced {
        at: u64,
        /// This very attempt copied data. Otherwise it only checked.
        copied: bool,
        last_copy: Option<LastCopy>,
    },
    Retrying {
        at: u64,
        message: String,
        last_copy: Option<LastCopy>,
    },
    /// An end of the pair is not there (unmounted disk). Not an error.
    Waiting {
        at: u64,
        path: PathBuf,
        last_copy: Option<LastCopy>,
    },
}

pub(super) struct Row {
    key: String,
    direction: Direction,
    state: RowState,
}

/// One row per configured pair, so a pair the daemon never ran shows up as pending.
pub(super) fn rows(config: &Config, status: &Status) -> Vec<Row> {
    config
        .paths
        .iter()
        .map(|pair| match pair.resolve() {
            Err(e) => Row {
                key: format!("{} -> {}", pair.from.display(), pair.to.display()),
                direction: pair.direction,
                state: RowState::Invalid(format!("{e:#}")),
            },
            Ok(resolved) => Row {
                key: resolved.label(),
                direction: pair.direction,
                state: state_of(status, &resolved.id()),
            },
        })
        .collect()
}

fn state_of(status: &Status, pair: &PairId) -> RowState {
    let Some(entry) = status.get(pair) else {
        return RowState::Pending;
    };
    match &entry.health {
        Health::Synced => RowState::Synced {
            at: entry.at,
            copied: entry.copied,
            last_copy: entry.last_copy,
        },
        Health::Retrying { message } => RowState::Retrying {
            at: entry.at,
            message: message.clone(),
            last_copy: entry.last_copy,
        },
        Health::Waiting { path } => RowState::Waiting {
            at: entry.at,
            path: path.clone(),
            last_copy: entry.last_copy,
        },
    }
}

pub(super) fn render(service: &Service, activity: &Activity, rows: &[Row], now: u64) -> String {
    let mut out = format!("service: {} ({})\n", service.active, service.enabled);
    out.push_str(&activity_line(activity, now));
    if rows.is_empty() {
        out.push_str("no pairs configured\n");
    }
    let width = rows
        .iter()
        .map(|r| r.key.chars().count())
        .max()
        .unwrap_or(0);
    for row in rows {
        out.push_str(&format!(
            "{:width$}  {:6}  {}\n",
            row.key,
            direction_name(row.direction),
            describe(&row.state, now)
        ));
    }
    if service.active != "active" {
        out.push_str("\nservice is not active: statuses may be stale\n");
    }
    out
}

fn activity_line(activity: &Activity, now: u64) -> String {
    match activity {
        Activity::Idle => String::new(),
        Activity::Syncing(run) => format!(
            "syncing now: {} ({}{}, rsync pid {}, started {})\n",
            run.pair,
            transfer_name(run.transfer),
            run.progress.map(progress_text).unwrap_or_default(),
            run.pid,
            ago(now.saturating_sub(run.since))
        ),
        Activity::Interrupted(run) => format!(
            "interrupted: {} ({}), the daemon resumes it when it runs\n",
            run.pair,
            transfer_name(run.transfer)
        ),
    }
}

// ", 61%, 55.2 MB/s, ETA 6 min". Empty when this rsync reports no progress.
fn progress_text(progress: Progress) -> String {
    let eta = progress
        .eta_secs
        .map_or("ETA calculating".to_string(), |secs| {
            format!("ETA {}", duration(secs))
        });
    format!(
        ", {}%, {}, {eta}",
        progress.percent,
        speed(progress.bytes_per_sec)
    )
}

fn speed(bytes_per_sec: u64) -> String {
    let kib = bytes_per_sec as f64 / 1024.0;
    match bytes_per_sec {
        0..=1023 => format!("{bytes_per_sec} B/s"),
        1024..=1_048_575 => format!("{kib:.0} KB/s"),
        _ => format!("{:.1} MB/s", kib / 1024.0),
    }
}

fn duration(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s"),
        60..=599 if !secs.is_multiple_of(60) => format!("{} min {} s", secs / 60, secs % 60),
        60..=3599 => format!("{} min", secs / 60),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}

fn transfer_name(transfer: Transfer) -> &'static str {
    match transfer {
        Transfer::Push => "push",
        Transfer::Pull => "pull",
    }
}

fn direction_name(direction: Direction) -> &'static str {
    match direction {
        Direction::Single => "single",
        Direction::Both => "both",
    }
}

fn describe(state: &RowState, now: u64) -> String {
    let age = |at: u64| ago(now.saturating_sub(at));
    match state {
        RowState::Invalid(error) => format!("invalid: {error}"),
        RowState::Pending => "pending".to_string(),
        RowState::Synced {
            at,
            copied: true,
            last_copy: Some(copy),
        } => format!(
            "synced, {} (copy took {})",
            age(*at),
            duration(copy.took_secs)
        ),
        RowState::Synced {
            at,
            last_copy: Some(copy),
            ..
        } => format!(
            "up to date, checked {}, last copy {} (took {})",
            age(*at),
            age(copy.finished_at),
            duration(copy.took_secs)
        ),
        RowState::Synced { at, .. } => format!("up to date, checked {}", age(*at)),
        RowState::Retrying {
            at,
            message,
            last_copy,
        } => format!(
            "RETRYING, {}: {message}{}",
            age(*at),
            last_copy_note(*last_copy, now)
        ),
        RowState::Waiting {
            at,
            path,
            last_copy,
        } => format!(
            "WAITING, {}: {} not found{}",
            age(*at),
            path.display(),
            last_copy_note(*last_copy, now)
        ),
    }
}

fn last_copy_note(last_copy: Option<LastCopy>, now: u64) -> String {
    last_copy
        .map(|copy| format!(" (last copy {})", ago(now.saturating_sub(copy.finished_at))))
        .unwrap_or_default()
}

fn ago(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s ago"),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86399 => format!("{} h ago", secs / 3600),
        _ => format!("{} d ago", secs / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::MIN_DELAY_MS,
        testutil::{id, pair},
    };

    fn copy(finished_at: u64, took_secs: u64) -> LastCopy {
        LastCopy {
            finished_at,
            took_secs,
        }
    }

    fn run_of(transfer: Transfer) -> Run {
        Run {
            pair: id("/a", "/b"),
            transfer,
            pid: 450426,
            since: 940,
            progress: None,
        }
    }

    fn config_of(pairs: &[(&str, &str)]) -> Config {
        Config {
            paths: pairs
                .iter()
                .map(|(from, to)| pair(from, to, MIN_DELAY_MS))
                .collect(),
        }
    }

    fn service(active: &str) -> Service {
        Service {
            active: active.to_string(),
            enabled: "enabled".to_string(),
        }
    }

    fn retrying(message: &str) -> Health {
        Health::Retrying {
            message: message.to_string(),
        }
    }

    #[test]
    fn pair_without_an_entry_is_pending() {
        let rows = rows(&config_of(&[("/a", "/b")]), &Status::default());
        assert!(matches!(rows[0].state, RowState::Pending));
    }

    #[test]
    fn entries_are_matched_by_resolved_key() {
        let mut status = Status::default();
        status.record(id("/a", "/b"), Health::Synced, 7, None);
        status.record(id("/a", "/c"), retrying("boom"), 9, None);

        let rows = rows(&config_of(&[("/a", "/b"), ("/a", "/c")]), &status);

        assert!(matches!(rows[0].state, RowState::Synced { at: 7, .. }));
        assert!(
            matches!(&rows[1].state, RowState::Retrying { at: 9, message, .. } if message == "boom")
        );
    }

    #[test]
    fn a_missing_end_reads_as_waiting_not_retrying() {
        let mut status = Status::default();
        let health = Health::Waiting {
            path: "/mnt/disk".into(),
        };
        status.record(id("/a", "/b"), health, 900, Some(copy(100, 5)));
        let rows = rows(&config_of(&[("/a", "/b")]), &status);

        let out = render(&service("active"), &Activity::Idle, &rows, 1000);

        assert!(out.contains("WAITING, 1 min ago: /mnt/disk not found (last copy 15 min ago)"));
        assert!(!out.contains("RETRYING"));
    }

    #[test]
    fn invalid_pair_is_reported_not_dropped() {
        let rows = rows(&config_of(&[("relative", "/b")]), &Status::default());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].key, "relative -> /b");
        assert!(matches!(rows[0].state, RowState::Invalid(_)));
    }

    #[test]
    fn render_shows_service_and_each_state() {
        let mut status = Status::default();
        status.record(id("/a", "/b"), Health::Synced, 940, Some(copy(940, 80)));
        status.record(id("/a", "/c"), retrying("both sides changed"), 880, None);
        let rows = rows(
            &config_of(&[("/a", "/b"), ("/a", "/c"), ("/d", "/e")]),
            &status,
        );

        let out = render(&service("active"), &Activity::Idle, &rows, 1000);

        assert!(out.starts_with("service: active (enabled)\n"));
        assert!(out.contains("synced, 1 min ago (copy took 1 min 20 s)"));
        assert!(out.contains("RETRYING, 2 min ago: both sides changed"));
        assert!(out.contains("pending"));
        assert!(!out.contains("stale"));
    }

    #[test]
    fn render_aligns_the_columns() {
        let rows = rows(
            &config_of(&[("/a", "/b"), ("/long/path", "/other/place")]),
            &Status::default(),
        );
        let out = render(&service("active"), &Activity::Idle, &rows, 0);
        let columns: Vec<_> = out
            .lines()
            .skip(1)
            .map(|line| line.find("single").expect("direction column"))
            .collect();
        assert_eq!(columns[0], columns[1]);
    }

    #[test]
    fn render_warns_when_the_service_is_not_active() {
        let out = render(&service("inactive"), &Activity::Idle, &[], 0);
        assert!(out.contains("service: inactive (enabled)"));
        assert!(out.contains("statuses may be stale"));
    }

    #[test]
    fn render_without_pairs_says_so() {
        let out = render(&service("active"), &Activity::Idle, &[], 0);
        assert!(out.contains("no pairs configured"));
    }

    #[test]
    fn ago_picks_the_unit() {
        assert_eq!(ago(0), "0 s ago");
        assert_eq!(ago(59), "59 s ago");
        assert_eq!(ago(60), "1 min ago");
        assert_eq!(ago(3599), "59 min ago");
        assert_eq!(ago(3600), "1 h ago");
        assert_eq!(ago(86399), "23 h ago");
        assert_eq!(ago(86400), "1 d ago");
    }

    #[test]
    fn clock_going_backwards_does_not_underflow() {
        let mut status = Status::default();
        status.record(id("/a", "/b"), Health::Synced, 2000, None);
        let rows = rows(&config_of(&[("/a", "/b")]), &status);
        assert!(render(&service("active"), &Activity::Idle, &rows, 1000).contains("0 s ago"));
    }

    #[test]
    fn syncing_now_shows_pair_pid_and_age() {
        let activity = Activity::Syncing(run_of(Transfer::Push));
        let out = render(&service("active"), &activity, &[], 1000);
        assert!(out.contains("syncing now: /a -> /b (push, rsync pid 450426, started 1 min ago)"));
    }

    #[test]
    fn interrupted_run_says_it_will_resume() {
        let activity = Activity::Interrupted(run_of(Transfer::Pull));
        let out = render(&service("inactive"), &activity, &[], 1000);
        assert!(out.contains("interrupted: /a -> /b (pull)"));
        assert!(out.contains("resumes it"));
    }

    #[test]
    fn idle_adds_no_activity_line() {
        let out = render(&service("active"), &Activity::Idle, &[], 0);
        assert!(!out.contains("syncing") && !out.contains("interrupted"));
    }

    fn syncing_with(progress: Option<Progress>) -> String {
        let run = Run {
            progress,
            ..run_of(Transfer::Push)
        };
        render(&service("active"), &Activity::Syncing(run), &[], 1000)
    }

    fn progress(percent: u8, bytes_per_sec: u64, eta_secs: Option<u64>) -> Progress {
        Progress {
            percent,
            bytes: 0,
            bytes_per_sec,
            eta_secs,
        }
    }

    #[test]
    fn syncing_shows_percent_speed_and_eta() {
        let out = syncing_with(Some(progress(61, 55 * 1024 * 1024, Some(372))));
        assert!(out.contains("(push, 61%, 55.0 MB/s, ETA 6 min 12 s, rsync pid 450426"));
    }

    #[test]
    fn syncing_says_when_it_cannot_estimate_yet() {
        let out = syncing_with(Some(progress(0, 0, None)));
        assert!(out.contains("(push, 0%, 0 B/s, ETA calculating, rsync pid"));
    }

    #[test]
    fn syncing_without_progress_looks_as_before() {
        let out = syncing_with(None);
        assert!(out.contains("(push, rsync pid 450426, started 1 min ago)"));
    }

    #[test]
    fn speeds_pick_a_readable_unit() {
        assert_eq!(speed(0), "0 B/s");
        assert_eq!(speed(1023), "1023 B/s");
        assert_eq!(speed(1024), "1 KB/s");
        assert_eq!(speed(512 * 1024), "512 KB/s");
        assert_eq!(speed(1024 * 1024), "1.0 MB/s");
        assert_eq!(speed(2_621_440), "2.5 MB/s");
    }

    #[test]
    fn durations_pick_a_readable_unit() {
        assert_eq!(duration(0), "0 s");
        assert_eq!(duration(59), "59 s");
        assert_eq!(duration(60), "1 min");
        assert_eq!(duration(3599), "59 min");
        assert_eq!(duration(3600), "1 h 0 min");
        assert_eq!(duration(5400), "1 h 30 min");
    }

    fn line_for(status: &Status, now: u64) -> String {
        let rows = rows(&config_of(&[("/a", "/b")]), status);
        render(&service("active"), &Activity::Idle, &rows, now)
            .lines()
            .nth(1)
            .expect("pair line")
            .to_string()
    }

    #[test]
    fn a_check_after_a_copy_shows_both_times_apart() {
        let mut status = Status::default();
        status.record(id("/a", "/b"), Health::Synced, 100, Some(copy(100, 80)));
        status.record(id("/a", "/b"), Health::Synced, 960, None);

        let line = line_for(&status, 1000);

        assert!(
            line.ends_with("up to date, checked 40 s ago, last copy 15 min ago (took 1 min 20 s)")
        );
    }

    #[test]
    fn a_synced_entry_without_copy_info_is_just_a_check() {
        let mut status = Status::default();
        status.record(id("/a", "/b"), Health::Synced, 940, None);
        assert!(line_for(&status, 1000).ends_with("up to date, checked 1 min ago"));
    }

    #[test]
    fn retrying_mentions_the_last_copy_when_there_was_one() {
        let mut status = Status::default();
        status.record(id("/a", "/b"), Health::Synced, 100, Some(copy(100, 5)));
        status.record(id("/a", "/b"), retrying("boom"), 880, None);

        let line = line_for(&status, 1000);

        assert!(line.ends_with("RETRYING, 2 min ago: boom (last copy 15 min ago)"));
    }

    #[test]
    fn retrying_without_any_copy_has_no_suffix() {
        let mut status = Status::default();
        status.record(id("/a", "/b"), retrying("boom"), 880, None);
        assert!(line_for(&status, 1000).ends_with("RETRYING, 2 min ago: boom"));
    }

    #[test]
    fn durations_keep_seconds_only_for_short_spans() {
        assert_eq!(duration(80), "1 min 20 s");
        assert_eq!(duration(120), "2 min");
        assert_eq!(duration(599), "9 min 59 s");
        assert_eq!(duration(600), "10 min");
        assert_eq!(duration(1336), "22 min");
    }
}
