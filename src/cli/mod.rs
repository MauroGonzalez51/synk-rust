mod daemon;
mod path;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "synk",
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

pub fn run() -> Result<()> {
    match Cli::parse().command {
        Cmd::Daemon(args) => daemon::run(args),
        Cmd::Path(args) => path::run(args),
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn command_definition_is_valid() {
        Cli::command().debug_assert();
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
