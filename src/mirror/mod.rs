mod decide;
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
use rsync::rsync;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Both sides identical, hash recorded.
    Settled,
    /// A side changed while syncing. Try again later.
    Raced,
}

/// Brings the pair in line. `resume` is the direction of an interrupted sync to finish.
/// `on_start` is told the direction and rsync's pid right after rsync starts.
pub fn run(
    pair: &ResolvedPair,
    state: &mut State,
    resume: Option<Transfer>,
    on_start: &mut dyn FnMut(Transfer, u32),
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
    rsync(src, dst, &mut |pid| on_start(transfer, pid))?;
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
