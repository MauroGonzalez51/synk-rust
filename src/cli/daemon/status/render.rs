use crate::{
    config::{Config, Direction},
    status::{Health, Status},
};

pub(super) struct Service {
    pub active: String,
    pub enabled: String,
}

pub(super) enum RowState {
    Invalid(String),
    Pending,
    Synced { at: u64 },
    Retrying { at: u64, message: String },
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
                key: resolved.key(),
                direction: pair.direction,
                state: state_of(status, &resolved.key()),
            },
        })
        .collect()
}

fn state_of(status: &Status, key: &str) -> RowState {
    match status.get(key) {
        None => RowState::Pending,
        Some(entry) => match &entry.health {
            Health::Synced => RowState::Synced { at: entry.at },
            Health::Retrying { message } => RowState::Retrying {
                at: entry.at,
                message: message.clone(),
            },
        },
    }
}

pub(super) fn render(service: &Service, rows: &[Row], now: u64) -> String {
    let mut out = format!("service: {} ({})\n", service.active, service.enabled);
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

fn direction_name(direction: Direction) -> &'static str {
    match direction {
        Direction::Single => "single",
        Direction::Both => "both",
    }
}

fn describe(state: &RowState, now: u64) -> String {
    match state {
        RowState::Invalid(error) => format!("invalid: {error}"),
        RowState::Pending => "pending".to_string(),
        RowState::Synced { at } => format!("in sync, {}", ago(now.saturating_sub(*at))),
        RowState::Retrying { at, message } => {
            format!("RETRYING, {}: {message}", ago(now.saturating_sub(*at)))
        }
    }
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
    use crate::{config::MIN_DELAY_MS, testutil::pair};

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
        status.record("/a -> /b".into(), Health::Synced, 7);
        status.record("/a -> /c".into(), retrying("boom"), 9);

        let rows = rows(&config_of(&[("/a", "/b"), ("/a", "/c")]), &status);

        assert!(matches!(rows[0].state, RowState::Synced { at: 7 }));
        assert!(
            matches!(&rows[1].state, RowState::Retrying { at: 9, message } if message == "boom")
        );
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
        status.record("/a -> /b".into(), Health::Synced, 940);
        status.record("/a -> /c".into(), retrying("both sides changed"), 880);
        let rows = rows(
            &config_of(&[("/a", "/b"), ("/a", "/c"), ("/d", "/e")]),
            &status,
        );

        let out = render(&service("active"), &rows, 1000);

        assert!(out.starts_with("service: active (enabled)\n"));
        assert!(out.contains("in sync, 1 min ago"));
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
        let out = render(&service("active"), &rows, 0);
        let columns: Vec<_> = out
            .lines()
            .skip(1)
            .map(|line| line.find("single").expect("direction column"))
            .collect();
        assert_eq!(columns[0], columns[1]);
    }

    #[test]
    fn render_warns_when_the_service_is_not_active() {
        let out = render(&service("inactive"), &[], 0);
        assert!(out.contains("service: inactive (enabled)"));
        assert!(out.contains("statuses may be stale"));
    }

    #[test]
    fn render_without_pairs_says_so() {
        let out = render(&service("active"), &[], 0);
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
        status.record("/a -> /b".into(), Health::Synced, 2000);
        let rows = rows(&config_of(&[("/a", "/b")]), &status);
        assert!(render(&service("active"), &rows, 1000).contains("0 s ago"));
    }
}
