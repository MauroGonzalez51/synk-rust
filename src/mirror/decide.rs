use anyhow::{Result, bail};

use crate::{config::Direction, manifest};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action {
    Nothing,
    Push,
    Pull,
}

pub(super) fn decide(direction: Direction, from: &str, to: &str, baseline: &str) -> Result<Action> {
    if from == to {
        return Ok(Action::Nothing);
    }
    let action = pick(direction, from, to, baseline)?;
    let source = match action {
        Action::Push => from,
        Action::Pull => to,
        Action::Nothing => return Ok(Action::Nothing),
    };
    // Unmounted disk looks like an empty dir. rsync --delete would wipe the replica.
    if source == manifest::empty_hash() {
        bail!("source is empty, refusing to wipe destination");
    }
    Ok(action)
}

fn pick(direction: Direction, from: &str, to: &str, baseline: &str) -> Result<Action> {
    if direction == Direction::Single {
        return Ok(Action::Push);
    }
    match (from != baseline, to != baseline) {
        (true, true) => bail!("both sides changed since last sync, aborting"),
        (true, false) => Ok(Action::Push),
        (false, true) => Ok(Action::Pull),
        (false, false) => Ok(Action::Nothing),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_always_pushes() -> Result<()> {
        assert_eq!(decide(Direction::Single, "a", "b", "z")?, Action::Push);
        Ok(())
    }

    #[test]
    fn equal_sides_do_nothing() -> Result<()> {
        assert_eq!(decide(Direction::Both, "a", "a", "z")?, Action::Nothing);
        Ok(())
    }

    #[test]
    fn both_pushes_pulls_and_aborts() -> Result<()> {
        assert_eq!(
            decide(Direction::Both, "new", "base", "base")?,
            Action::Push
        );
        assert_eq!(
            decide(Direction::Both, "base", "new", "base")?,
            Action::Pull
        );
        assert!(decide(Direction::Both, "x", "y", "base").is_err());
        Ok(())
    }

    #[test]
    fn first_sync_into_empty_replica_pushes() -> Result<()> {
        let empty = manifest::empty_hash();
        assert_eq!(
            decide(Direction::Both, "data", &empty, &empty)?,
            Action::Push
        );
        Ok(())
    }

    #[test]
    fn both_with_nothing_changed_does_nothing() -> Result<()> {
        // Unreachable through `run` (equal sides short-circuit), but pick must agree.
        assert_eq!(
            pick(Direction::Both, "base", "base", "base")?,
            Action::Nothing
        );
        Ok(())
    }

    #[test]
    fn empty_source_never_wipes() {
        let empty = manifest::empty_hash();
        assert!(decide(Direction::Single, &empty, "data", &empty).is_err());
        assert!(decide(Direction::Both, "base", &empty, "base").is_err());
    }
}
