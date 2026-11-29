use anyhow::Result;

use crate::{
    config::{Config, Direction},
    store::JsonFile,
};

pub(super) fn list(file: &JsonFile<Config>) -> Result<()> {
    print!("{}", render(&file.load()?));
    Ok(())
}

// Paths as typed in the config. An invalid pair is shown with its reason, not hidden.
fn render(config: &Config) -> String {
    if config.paths.is_empty() {
        return "no pairs configured\n".to_string();
    }
    let ends: Vec<String> = config
        .paths
        .iter()
        .map(|p| format!("{} -> {}", p.from.display(), p.to.display()))
        .collect();
    let width = ends.iter().map(|e| e.chars().count()).max().unwrap_or(0);

    let mut out = String::new();
    for (pair, ends) in config.paths.iter().zip(&ends) {
        out.push_str(&format!(
            "{ends:width$}  {:6}  {}",
            direction_name(pair.direction),
            delay_text(pair.delay)
        ));
        if let Err(e) = pair.resolve() {
            out.push_str(&format!("  invalid: {e:#}"));
        }
        out.push('\n');
    }
    out
}

fn direction_name(direction: Direction) -> &'static str {
    match direction {
        Direction::Single => "single",
        Direction::Both => "both",
    }
}

fn delay_text(ms: u64) -> String {
    if ms.is_multiple_of(1000) {
        return format!("{} s", ms / 1000);
    }
    format!("{ms} ms")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::MIN_DELAY_MS, testutil::pair};

    fn config_of(pairs: Vec<crate::config::Pair>) -> Config {
        Config { paths: pairs }
    }

    #[test]
    fn empty_config_says_so() {
        assert_eq!(render(&Config::default()), "no pairs configured\n");
    }

    #[test]
    fn shows_paths_as_typed_with_direction_and_delay() {
        let mut both = pair("~/docs", "/mnt/d2/docs", 120_000);
        both.direction = Direction::Both;
        let out = render(&config_of(vec![both]));
        assert_eq!(out, "~/docs -> /mnt/d2/docs  both    120 s\n");
    }

    #[test]
    fn delay_that_is_not_whole_seconds_shows_ms() {
        assert_eq!(delay_text(60_000), "60 s");
        assert_eq!(delay_text(61_500), "61500 ms");
    }

    #[test]
    fn columns_line_up() {
        let out = render(&config_of(vec![
            pair("/a", "/b", MIN_DELAY_MS),
            pair("/long/source", "/long/replica", MIN_DELAY_MS),
        ]));
        let offsets: Vec<_> = out
            .lines()
            .map(|l| l.find("single").expect("direction column"))
            .collect();
        assert_eq!(offsets[0], offsets[1]);
    }

    #[test]
    fn invalid_pairs_are_listed_with_the_reason() {
        let out = render(&config_of(vec![
            pair("/a", "/b", MIN_DELAY_MS),
            pair("relative", "/b", MIN_DELAY_MS),
            pair("/a", "/c", 5),
        ]));
        let lines: Vec<_> = out.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(!lines[0].contains("invalid"));
        assert!(lines[1].contains("invalid: relative: path must be absolute"));
        assert!(lines[2].contains("invalid:") && lines[2].contains("below minimum"));
    }
}
