mod daemon;
mod path;

use anyhow::Result;
use clap::{Command, CommandFactory, FromArgMatches, Subcommand};

#[derive(clap::Parser)]
#[command(
    name = "synk",
    version,
    about = "Keep directory replicas in sync once they go quiet"
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

// One variant per command group. A new group = new file here + a variant.
#[derive(Subcommand)]
enum Cmd {
    /// Run the daemon in the foreground (systemd runs this).
    Daemon(daemon::Args),
    /// Manage synced path pairs.
    Path(path::Args),
}

// `Cli` plus the `complete` subcommand from clap_autocomplete, which is not part of `Cmd`.
fn command() -> Command {
    clap_autocomplete::add_subcommand(Cli::command())
}

pub fn run() -> Result<()> {
    let command = command();
    let matches = command.clone().get_matches();
    if let Some(result) = clap_autocomplete::test_subcommand(&matches, command) {
        return result.map_err(anyhow::Error::msg);
    }
    match Cli::from_arg_matches(&matches)?.command {
        Cmd::Daemon(args) => daemon::run(args),
        Cmd::Path(args) => path::run(args),
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[test]
    fn command_definition_is_valid() {
        command().debug_assert();
    }

    #[test]
    fn version_flag_prints_name_and_cargo_version() {
        for flag in ["--version", "-V"] {
            let error = Cli::try_parse_from(["synk", flag])
                .err()
                .expect("exits early");
            assert_eq!(error.kind(), clap::error::ErrorKind::DisplayVersion);
            assert_eq!(
                error.to_string().trim(),
                format!("synk {}", env!("CARGO_PKG_VERSION"))
            );
        }
    }

    #[test]
    fn complete_subcommand_takes_a_shell_and_print() {
        let matches = command()
            .try_get_matches_from(["synk", "complete", "--print", "--shell", "bash"])
            .expect("parses");
        let complete = matches.subcommand_matches("complete").expect("complete");
        assert_eq!(
            complete.get_one::<String>("shell").map(String::as_str),
            Some("bash")
        );
        assert!(complete.get_flag("print"));
    }

    #[test]
    fn regular_commands_still_build_a_cli_next_to_complete() -> Result<()> {
        let matches = command().try_get_matches_from(["synk", "path", "list"])?;
        assert!(matches!(
            Cli::from_arg_matches(&matches)?.command,
            Cmd::Path(_)
        ));
        Ok(())
    }

    #[test]
    fn help_lists_complete() {
        let help = command().render_help().to_string();
        assert!(help.contains("complete"));
    }

    #[test]
    fn unknown_command_is_rejected() {
        assert!(Cli::try_parse_from(["synk", "nope"]).is_err());
    }

    #[test]
    fn groups_parse() {
        assert!(Cli::try_parse_from(["synk", "daemon"]).is_ok());
        assert!(Cli::try_parse_from(["synk", "daemon", "restart"]).is_ok());
        assert!(Cli::try_parse_from(["synk", "path", "add", "/a", "/b"]).is_ok());
        assert!(Cli::try_parse_from(["synk", "path", "remove", "/a", "/b"]).is_ok());
    }
}
