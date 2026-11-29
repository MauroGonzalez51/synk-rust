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
    Status {
        /// Keep refreshing instead of printing once.
        #[arg(short, long)]
        watch: bool,
        /// Seconds between refreshes.
        #[arg(
            short,
            long,
            default_value_t = 2,
            requires = "watch",
            value_parser = clap::value_parser!(u64).range(1..)
        )]
        interval: u64,
    },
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
        Some(Action::Status { watch, interval }) => status::run(watch, interval),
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

    fn status_flags(args: &[&str]) -> Result<(bool, u64)> {
        let wrapper = Wrapper::try_parse_from(args)?;
        let Some(Action::Status { watch, interval }) = wrapper.args.action else {
            panic!("expected status");
        };
        Ok((watch, interval))
    }

    #[test]
    fn status_prints_once_by_default() -> Result<()> {
        assert_eq!(status_flags(&["t", "status"])?, (false, 2));
        Ok(())
    }

    #[test]
    fn status_watch_has_a_short_flag_and_an_interval() -> Result<()> {
        assert_eq!(status_flags(&["t", "status", "--watch"])?, (true, 2));
        assert_eq!(status_flags(&["t", "status", "-w"])?, (true, 2));
        assert_eq!(
            status_flags(&["t", "status", "-w", "--interval", "5"])?,
            (true, 5)
        );
        Ok(())
    }

    #[test]
    fn status_interval_needs_watch_and_a_positive_value() {
        assert!(status_flags(&["t", "status", "--interval", "5"]).is_err());
        assert!(status_flags(&["t", "status", "-w", "--interval", "0"]).is_err());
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
