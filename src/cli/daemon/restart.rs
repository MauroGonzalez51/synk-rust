use std::process::Command;

use anyhow::{Context, Result, bail};

const SERVICE: &str = "synk";

fn command() -> Command {
    let mut command = Command::new("systemctl");
    command.args(["--user", "restart", SERVICE]);
    command
}

pub(super) fn restart() -> Result<()> {
    let status = command().status().context("run systemctl")?;
    if !status.success() {
        bail!("systemctl failed: {status}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_calls_systemctl_user() {
        let command = command();
        assert_eq!(command.get_program(), "systemctl");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["--user", "restart", "synk"]);
    }
}
