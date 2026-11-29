use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use super::*;
use crate::{config::MIN_DELAY_MS, testutil::temp_dir};

fn write(root: &Path, rel: &str, content: &str) -> Result<()> {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().context("no parent")?)?;
    fs::write(path, content)?;
    Ok(())
}

fn pair(from: &Path, to: &Path, direction: Direction) -> ResolvedPair {
    ResolvedPair {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        direction,
        delay: MIN_DELAY_MS,
    }
}

// Two empty sibling dirs: (root, from, to).
fn sides(name: &str) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let root = temp_dir(name)?;
    let (from, to) = (root.join("from"), root.join("to"));
    fs::create_dir_all(&from)?;
    fs::create_dir_all(&to)?;
    Ok((root, from, to))
}
#[test]
fn single_run_mirrors_and_deletes_extras() -> Result<()> {
    let (root, from, to) = sides("mirror-single")?;
    write(&from, "a.txt", "a")?;
    write(&from, "sub/b.txt", "b")?;
    write(&to, "stale.txt", "old")?;
    let mut state = State::new();

    let outcome = run(&pair(&from, &to, Direction::Single), &mut state)?;

    assert_eq!(outcome, Outcome::Settled);
    assert_eq!(fs::read_to_string(to.join("sub/b.txt"))?, "b");
    assert!(!to.join("stale.txt").exists());
    assert!(state.is_empty());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn both_first_sync_records_baseline() -> Result<()> {
    let (root, from, to) = sides("mirror-both-first")?;
    write(&from, "a.txt", "a")?;
    let pair = pair(&from, &to, Direction::Both);
    let mut state = State::new();

    run(&pair, &mut state)?;

    assert_eq!(fs::read_to_string(to.join("a.txt"))?, "a");
    assert_eq!(state.get(&pair.key()), Some(&manifest::hash_dir(&from)?));
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn both_pulls_when_only_replica_changed() -> Result<()> {
    let (root, from, to) = sides("mirror-both-pull")?;
    write(&from, "a.txt", "a")?;
    let pair = pair(&from, &to, Direction::Both);
    let mut state = State::new();
    run(&pair, &mut state)?;

    write(&to, "from-replica.txt", "r")?;
    run(&pair, &mut state)?;

    assert_eq!(fs::read_to_string(from.join("from-replica.txt"))?, "r");
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn both_diverged_aborts_and_touches_nothing() -> Result<()> {
    let (root, from, to) = sides("mirror-both-diverged")?;
    write(&from, "a.txt", "a")?;
    let pair = pair(&from, &to, Direction::Both);
    let mut state = State::new();
    run(&pair, &mut state)?;

    write(&from, "only-from.txt", "x")?;
    write(&to, "only-to.txt", "y")?;
    assert!(run(&pair, &mut state).is_err());

    assert!(!from.join("only-to.txt").exists());
    assert!(!to.join("only-from.txt").exists());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn run_in_sync_is_a_noop() -> Result<()> {
    let (root, from, to) = sides("mirror-noop")?;
    write(&from, "a.txt", "a")?;
    let pair = pair(&from, &to, Direction::Both);
    let mut state = State::new();
    run(&pair, &mut state)?;
    let before = state.clone();

    assert_eq!(run(&pair, &mut state)?, Outcome::Settled);

    assert_eq!(state, before);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn empty_source_leaves_replica_intact() -> Result<()> {
    let (root, from, to) = sides("mirror-empty-source")?;
    write(&to, "precious.txt", "keep")?;
    let mut state = State::new();

    assert!(run(&pair(&from, &to, Direction::Single), &mut state).is_err());

    assert_eq!(fs::read_to_string(to.join("precious.txt"))?, "keep");
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn missing_side_is_an_error() -> Result<()> {
    let (root, from, _to) = sides("mirror-missing")?;
    write(&from, "a.txt", "a")?;
    let mut state = State::new();

    let missing = root.join("unmounted");
    assert!(run(&pair(&from, &missing, Direction::Single), &mut state).is_err());

    assert!(!missing.exists());
    fs::remove_dir_all(root)?;
    Ok(())
}
