mod restart;
mod status;
mod unit;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args as ClapArgs, Subcommand};

const SERVICE: &str = "synk";

#[derive(ClapArgs)]
pub struct Args {
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// Restart the systemd user service.
    Restart,
    /// Show the service state and the last outcome of each pair.
    Status,
    /// Print the systemd user unit to stdout.
    Unit {
        /// Binary the unit runs. Defaults to the running executable.
        #[arg(long)]
        exec: Option<PathBuf>,
    },
}

pub fn run(args: Args) -> Result<()> {
    match args.action {
        None => crate::daemon::run(),
        Some(Action::Restart) => restart::restart(),
        Some(Action::Status) => status::run(),
        Some(Action::Unit { exec }) => unit::print(exec),
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Wrapper {
        #[command(flatten)]
        args: Args,
    }

    #[test]
    fn no_subcommand_means_run_daemon() -> Result<()> {
        assert!(Wrapper::try_parse_from(["t"])?.args.action.is_none());
        Ok(())
    }

    #[test]
    fn restart_parses() -> Result<()> {
        let wrapper = Wrapper::try_parse_from(["t", "restart"])?;
        assert!(matches!(wrapper.args.action, Some(Action::Restart)));
        Ok(())
    }

    #[test]
    fn status_parses() -> Result<()> {
        let wrapper = Wrapper::try_parse_from(["t", "status"])?;
        assert!(matches!(wrapper.args.action, Some(Action::Status)));
        Ok(())
    }

    #[test]
    fn unit_exec_is_optional() -> Result<()> {
        let Some(Action::Unit { exec }) = Wrapper::try_parse_from(["t", "unit"])?.args.action
        else {
            panic!("expected unit");
        };
        assert!(exec.is_none());

        let Some(Action::Unit { exec }) =
            Wrapper::try_parse_from(["t", "unit", "--exec", "/x/synk"])?
                .args
                .action
        else {
            panic!("expected unit");
        };
        assert_eq!(exec, Some(PathBuf::from("/x/synk")));
        Ok(())
    }
}
