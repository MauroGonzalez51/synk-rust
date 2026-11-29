mod render;

use std::process::Command;

use anyhow::Result;

use super::SERVICE;
use crate::{config, status};
use render::Service;

pub(super) fn run() -> Result<()> {
    let config = config::file()?.load()?;
    let status = status::file()?.load()?;
    let service = Service {
        active: probe("is-active"),
        enabled: probe("is-enabled"),
    };
    let rows = render::rows(&config, &status);
    print!("{}", render::render(&service, &rows, status::now_secs()));
    Ok(())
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
    fn probe_asks_systemctl_user_about_the_service() {
        let command = probe_command("is-active");
        assert_eq!(command.get_program(), "systemctl");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["--user", "is-active", "synk"]);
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
