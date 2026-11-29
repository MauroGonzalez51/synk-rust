mod decide;
mod progress;
mod rsync;
#[cfg(test)]
mod tests;

use anyhow::Result;

use crate::{
    config::{Direction, ResolvedPair},
    manifest,
    state::State,
};
pub use decide::Transfer;
use decide::decide;
pub use progress::Progress;
use rsync::{Event, rsync};

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Both sides identical, hash recorded.
    Settled,
    /// A side changed while syncing. Try again later.
    Raced,
}

/// Hears what rsync is doing while `run` waits for it. Every method is optional.
pub trait Observer {
    /// rsync started: which way it copies and its pid.
    fn started(&mut self, _transfer: Transfer, _pid: u32) {}
    fn progress(&mut self, _progress: Progress) {}
}

impl Observer for () {}

/// Brings the pair in line. `resume` is the direction of an interrupted sync to finish.
pub fn run(
    pair: &ResolvedPair,
    state: &mut State,
    resume: Option<Transfer>,
    observer: &mut dyn Observer,
) -> Result<Outcome> {
    let from = manifest::hash_dir(&pair.from)?;
    let to = manifest::hash_dir(&pair.to)?;
    let baseline = state
        .get(&pair.key())
        .cloned()
        .unwrap_or_else(manifest::empty_hash);

    let Some(transfer) = decide(pair.direction, &from, &to, &baseline, resume)? else {
        return Ok(record(pair, state, from));
    };
    let (src, dst) = match transfer {
        Transfer::Push => (&pair.from, &pair.to),
        Transfer::Pull => (&pair.to, &pair.from),
    };
    rsync(src, dst, &mut |event| match event {
        Event::Started(pid) => observer.started(transfer, pid),
        Event::Progress(progress) => observer.progress(progress),
    })?;
    settle(pair, state)
}

fn settle(pair: &ResolvedPair, state: &mut State) -> Result<Outcome> {
    let from = manifest::hash_dir(&pair.from)?;
    let to = manifest::hash_dir(&pair.to)?;
    if from != to {
        return Ok(Outcome::Raced);
    }
    Ok(record(pair, state, from))
}

// Only `both` needs a baseline to tell which side moved.
fn record(pair: &ResolvedPair, state: &mut State, hash: String) -> Outcome {
    if pair.direction == Direction::Both {
        state.insert(pair.key(), hash);
    }
    Outcome::Settled
}
