mod cli;
mod config;
mod daemon;
mod manifest;
mod mirror;
mod running;
mod state;
mod status;
mod store;
#[cfg(test)]
mod testutil;

fn main() -> anyhow::Result<()> {
    cli::run()
}
