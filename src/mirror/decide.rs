use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::{config::Direction, manifest};

/// Which side gets copied over which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transfer {
    /// `from` over `to`.
    Push,
    /// `to` over `from`. Only `both` pairs.
    Pull,
}

/// What to copy, if anything. `resume` is the direction of a sync a restart cut short:
/// finish it as it was instead of judging the half-copied sides again.
pub(super) fn decide(
    direction: Direction,
    from: &str,
    to: &str,
    baseline: &str,
    resume: Option<Transfer>,
) -> Result<Option<Transfer>> {
    if from == to {
        return Ok(None);
    }
    let transfer = match (direction, resume) {
        (Direction::Both, Some(transfer)) => Some(transfer),
        _ => pick(direction, from, to, baseline)?,
    };
    let source = match transfer {
        Some(Transfer::Push) => from,
        Some(Transfer::Pull) => to,
        None => return Ok(None),
    };
    // Unmounted disk looks like an empty dir. rsync --delete would wipe the replica.
    if source == manifest::empty_hash() {
        bail!("source is empty, refusing to wipe destination");
    }
    Ok(transfer)
}

fn pick(direction: Direction, from: &str, to: &str, baseline: &str) -> Result<Option<Transfer>> {
    if direction == Direction::Single {
        return Ok(Some(Transfer::Push));
    }
    match (from != baseline, to != baseline) {
        (true, true) => bail!("both sides changed since last sync, aborting"),
        (true, false) => Ok(Some(Transfer::Push)),
        (false, true) => Ok(Some(Transfer::Pull)),
        (false, false) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUSH: Option<Transfer> = Some(Transfer::Push);
    const PULL: Option<Transfer> = Some(Transfer::Pull);

    fn decide_plain(
        direction: Direction,
        from: &str,
        to: &str,
        base: &str,
    ) -> Result<Option<Transfer>> {
        decide(direction, from, to, base, None)
    }

    #[test]
    fn single_always_pushes() -> Result<()> {
        assert_eq!(decide_plain(Direction::Single, "a", "b", "z")?, PUSH);
        Ok(())
    }

    #[test]
    fn equal_sides_do_nothing() -> Result<()> {
        assert_eq!(decide_plain(Direction::Both, "a", "a", "z")?, None);
        Ok(())
    }

    #[test]
    fn both_pushes_pulls_and_aborts() -> Result<()> {
        assert_eq!(decide_plain(Direction::Both, "new", "base", "base")?, PUSH);
        assert_eq!(decide_plain(Direction::Both, "base", "new", "base")?, PULL);
        assert!(decide_plain(Direction::Both, "x", "y", "base").is_err());
        Ok(())
    }

    #[test]
    fn first_sync_into_empty_replica_pushes() -> Result<()> {
        let empty = manifest::empty_hash();
        assert_eq!(decide_plain(Direction::Both, "data", &empty, &empty)?, PUSH);
        Ok(())
    }

    #[test]
    fn both_with_nothing_changed_does_nothing() -> Result<()> {
        // Unreachable through `run` (equal sides short-circuit), but pick must agree.
        assert_eq!(pick(Direction::Both, "base", "base", "base")?, None);
        Ok(())
    }

    #[test]
    fn empty_source_never_wipes() {
        let empty = manifest::empty_hash();
        assert!(decide_plain(Direction::Single, &empty, "data", &empty).is_err());
        assert!(decide_plain(Direction::Both, "base", &empty, "base").is_err());
    }

    #[test]
    fn resume_finishes_the_cut_direction_even_if_both_sides_look_changed() -> Result<()> {
        assert!(decide_plain(Direction::Both, "x", "y", "base").is_err());
        assert_eq!(decide(Direction::Both, "x", "y", "base", PUSH)?, PUSH);
        assert_eq!(decide(Direction::Both, "x", "y", "base", PULL)?, PULL);
        Ok(())
    }

    #[test]
    fn resume_does_nothing_once_the_sides_match() -> Result<()> {
        assert_eq!(decide(Direction::Both, "a", "a", "base", PUSH)?, None);
        Ok(())
    }

    #[test]
    fn resume_still_refuses_an_empty_source() {
        let empty = manifest::empty_hash();
        assert!(decide(Direction::Both, &empty, "data", "base", PUSH).is_err());
    }

    #[test]
    fn single_ignores_a_pull_resume() -> Result<()> {
        assert_eq!(decide(Direction::Single, "a", "b", "z", PULL)?, PUSH);
        Ok(())
    }
}
