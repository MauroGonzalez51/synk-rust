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
use decide::{Action, decide};
use rsync::rsync;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Both sides identical, hash recorded.
    Settled,
    /// A side changed while syncing. Try again later.
    Raced,
}

pub fn run(pair: &ResolvedPair, state: &mut State) -> Result<Outcome> {
    let from = manifest::hash_dir(&pair.from)?;
    let to = manifest::hash_dir(&pair.to)?;
    let baseline = state
        .get(&pair.key())
        .cloned()
        .unwrap_or_else(manifest::empty_hash);

    let (src, dst) = match decide(pair.direction, &from, &to, &baseline)? {
        Action::Nothing => return Ok(record(pair, state, from)),
        Action::Push => (&pair.from, &pair.to),
        Action::Pull => (&pair.to, &pair.from),
    };
    rsync(src, dst)?;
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
