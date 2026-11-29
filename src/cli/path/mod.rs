mod add;
mod list;
mod remove;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args as ClapArgs, Subcommand};

use crate::config::{self, Direction, MIN_DELAY_MS, Pair};

#[derive(ClapArgs)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Add a pair. `to` is created if missing.
    Add {
        from: PathBuf,
        to: PathBuf,
        #[arg(long, value_enum, default_value_t = Direction::Single)]
        direction: Direction,
        /// Quiet time in ms before syncing.
        #[arg(long, default_value_t = MIN_DELAY_MS)]
        delay: u64,
    },
    /// Remove a pair.
    Remove { from: PathBuf, to: PathBuf },
    /// List the configured pairs.
    List,
}

pub fn run(args: Args) -> Result<()> {
    let file = config::file()?;
    match args.action {
        Action::Add {
            from,
            to,
            direction,
            delay,
        } => {
            let pair = Pair {
                from,
                to,
                direction,
                delay,
            };
            if add::add(&file, pair.clone())? {
                eprintln!(
                    "warning: {} did not exist, created it. Is the disk mounted?",
                    pair.to.display()
                );
            }
            Ok(())
        }
        Action::Remove { from, to } => remove::remove(&file, &from, &to),
        Action::List => list::list(&file),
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
    fn add_defaults_to_single_and_minimum_delay() -> Result<()> {
        let wrapper = Wrapper::try_parse_from(["t", "add", "/a", "/b"])?;
        let Action::Add {
            direction, delay, ..
        } = wrapper.args.action
        else {
            panic!("expected add");
        };
        assert_eq!(direction, Direction::Single);
        assert_eq!(delay, MIN_DELAY_MS);
        Ok(())
    }

    #[test]
    fn add_parses_flags() -> Result<()> {
        let wrapper = Wrapper::try_parse_from([
            "t",
            "add",
            "/a",
            "/b",
            "--direction",
            "both",
            "--delay",
            "120000",
        ])?;
        let Action::Add {
            direction, delay, ..
        } = wrapper.args.action
        else {
            panic!("expected add");
        };
        assert_eq!(direction, Direction::Both);
        assert_eq!(delay, 120_000);
        Ok(())
    }

    #[test]
    fn list_takes_no_arguments() -> Result<()> {
        let wrapper = Wrapper::try_parse_from(["t", "list"])?;
        assert!(matches!(wrapper.args.action, Action::List));
        assert!(Wrapper::try_parse_from(["t", "list", "/a"]).is_err());
        Ok(())
    }

    #[test]
    fn paths_are_required() {
        assert!(Wrapper::try_parse_from(["t", "add", "/a"]).is_err());
        assert!(Wrapper::try_parse_from(["t", "remove", "/a"]).is_err());
    }
}
