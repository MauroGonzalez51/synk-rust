use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::config::{Direction, ResolvedPair};

/// Retries wait longer after each failure, up to this (or the pair's own delay, if longer).
const MAX_BACKOFF: Duration = Duration::from_secs(300);

struct Tracked {
    pair: ResolvedPair,
    deadline: Option<Instant>,
    /// Retries in a row since the last change. Zero once the pair is touched again.
    failures: u32,
}

impl Tracked {
    fn armed(pair: ResolvedPair, now: Instant) -> Self {
        let deadline = Some(now + pair.delay());
        Self {
            pair,
            deadline,
            failures: 0,
        }
    }

    fn arm(&mut self, now: Instant) {
        self.failures = 0;
        self.deadline = Some(now + self.pair.delay());
    }

    // One delay, then double each time, so an unmounted disk is not polled forever.
    fn back_off(&mut self, now: Instant) {
        let delay = self.pair.delay();
        let wait = delay.saturating_mul(2u32.saturating_pow(self.failures));
        self.failures = self.failures.saturating_add(1);
        self.deadline = Some(now + wait.min(delay.max(MAX_BACKOFF)));
    }

    fn roots(&self) -> Vec<&Path> {
        let from = self.pair.from.as_path();
        let to = self.pair.to.as_path();
        match self.pair.direction {
            Direction::Single => vec![from],
            Direction::Both => vec![from, to],
        }
    }

    fn touched_by(&self, paths: &[PathBuf]) -> bool {
        let roots = self.roots();
        paths
            .iter()
            .any(|p| roots.iter().any(|root| p.starts_with(root)))
    }
}

/// When each pair is due. Pure: callers pass `now`, nothing here reads a clock or the disk.
#[derive(Default)]
pub struct Schedule {
    tracked: Vec<Tracked>,
}

impl Schedule {
    /// Unchanged pairs keep their timer. New pairs reconcile after one quiet delay.
    pub fn replace(&mut self, pairs: Vec<ResolvedPair>, now: Instant) {
        let old = std::mem::take(&mut self.tracked);
        self.tracked = pairs
            .into_iter()
            .map(|pair| match old.iter().find(|t| t.pair == pair) {
                Some(known) => Tracked {
                    pair,
                    deadline: known.deadline,
                    failures: known.failures,
                },
                None => Tracked::armed(pair, now),
            })
            .collect();
    }

    /// A change under a pair's watched dirs restarts its quiet period.
    pub fn touch(&mut self, paths: &[PathBuf], now: Instant) {
        for t in self.tracked.iter_mut().filter(|t| t.touched_by(paths)) {
            t.arm(now);
        }
    }

    /// Events were lost: every pair restarts its quiet period.
    pub fn touch_all(&mut self, now: Instant) {
        for t in &mut self.tracked {
            t.arm(now);
        }
    }

    pub fn retry(&mut self, pair: &ResolvedPair, now: Instant) {
        for t in self.tracked.iter_mut().filter(|t| &t.pair == pair) {
            t.back_off(now);
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.tracked.iter().filter_map(|t| t.deadline).min()
    }

    /// Pairs whose quiet period is over. They stay idle until touched or retried.
    pub fn take_due(&mut self, now: Instant) -> Vec<ResolvedPair> {
        let mut due = Vec::new();
        for t in &mut self.tracked {
            if t.deadline.is_some_and(|d| d <= now) {
                t.deadline = None;
                due.push(t.pair.clone());
            }
        }
        due
    }

    pub fn roots(&self) -> BTreeSet<PathBuf> {
        self.tracked
            .iter()
            .flat_map(|t| t.roots())
            .map(Path::to_path_buf)
            .collect()
    }

    pub fn len(&self) -> usize {
        self.tracked.len()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const DELAY: u64 = 1000;

    fn rp(from: &str, to: &str, direction: Direction) -> ResolvedPair {
        ResolvedPair {
            from: PathBuf::from(from),
            to: PathBuf::from(to),
            direction,
            delay: DELAY,
        }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn paths(p: &str) -> Vec<PathBuf> {
        vec![PathBuf::from(p)]
    }

    fn schedule(pairs: Vec<ResolvedPair>, t0: Instant) -> Schedule {
        let mut schedule = Schedule::default();
        schedule.replace(pairs, t0);
        schedule
    }

    #[test]
    fn new_pair_is_due_after_one_delay() {
        let t0 = Instant::now();
        let mut s = schedule(vec![rp("/a", "/b", Direction::Single)], t0);
        assert!(s.take_due(t0 + ms(DELAY - 1)).is_empty());
        assert_eq!(s.take_due(t0 + ms(DELAY)).len(), 1);
    }

    #[test]
    fn change_restarts_the_quiet_period() {
        let t0 = Instant::now();
        let mut s = schedule(vec![rp("/a", "/b", Direction::Single)], t0);
        s.touch(&paths("/a/x"), t0 + ms(DELAY / 2));
        assert!(s.take_due(t0 + ms(DELAY)).is_empty());
        assert_eq!(s.take_due(t0 + ms(DELAY / 2 + DELAY)).len(), 1);
    }

    #[test]
    fn touch_all_restarts_every_pair() {
        let t0 = Instant::now();
        let mut s = schedule(
            vec![
                rp("/a", "/b", Direction::Single),
                rp("/c", "/d", Direction::Single),
            ],
            t0,
        );
        s.touch_all(t0 + ms(500));
        assert!(s.take_due(t0 + ms(DELAY)).is_empty());
        assert_eq!(s.take_due(t0 + ms(500 + DELAY)).len(), 2);
    }

    #[test]
    fn only_paths_under_a_root_count() {
        let t0 = Instant::now();
        let mut s = schedule(vec![rp("/a", "/b", Direction::Single)], t0);
        s.touch(&paths("/ab/x"), t0 + ms(500));
        s.touch(&paths("/other"), t0 + ms(500));
        assert_eq!(s.take_due(t0 + ms(DELAY)).len(), 1);
    }

    #[test]
    fn replica_changes_matter_only_for_both() {
        let t0 = Instant::now();
        let mut single = schedule(vec![rp("/a", "/b", Direction::Single)], t0);
        let mut both = schedule(vec![rp("/a", "/b", Direction::Both)], t0);
        single.touch(&paths("/b/x"), t0 + ms(500));
        both.touch(&paths("/b/x"), t0 + ms(500));
        assert_eq!(single.take_due(t0 + ms(DELAY)).len(), 1);
        assert!(both.take_due(t0 + ms(DELAY)).is_empty());
    }

    #[test]
    fn take_due_leaves_the_pair_idle() {
        let t0 = Instant::now();
        let mut s = schedule(vec![rp("/a", "/b", Direction::Single)], t0);
        assert_eq!(s.take_due(t0 + ms(DELAY)).len(), 1);
        assert!(s.take_due(t0 + ms(DELAY * 10)).is_empty());
        assert!(s.next_deadline().is_none());
    }

    #[test]
    fn retry_rearms_a_pair() {
        let t0 = Instant::now();
        let pair = rp("/a", "/b", Direction::Single);
        let mut s = schedule(vec![pair.clone()], t0);
        s.take_due(t0 + ms(DELAY));
        s.retry(&pair, t0 + ms(DELAY));
        assert_eq!(s.next_deadline(), Some(t0 + ms(DELAY * 2)));
    }

    #[test]
    fn each_retry_waits_twice_as_long_up_to_the_cap() {
        let t0 = Instant::now();
        let pair = rp("/a", "/b", Direction::Single);
        let mut s = schedule(vec![pair.clone()], t0);
        s.take_due(t0 + ms(DELAY));
        let mut waits = Vec::new();
        for _ in 0..12 {
            s.retry(&pair, t0);
            waits.push(s.next_deadline().expect("armed") - t0);
        }
        assert_eq!(waits[..3], [ms(DELAY), ms(DELAY * 2), ms(DELAY * 4)]);
        assert_eq!(waits[11], MAX_BACKOFF);
    }

    #[test]
    fn a_change_restarts_the_backoff() {
        let t0 = Instant::now();
        let pair = rp("/a", "/b", Direction::Single);
        let mut s = schedule(vec![pair.clone()], t0);
        s.retry(&pair, t0);
        s.retry(&pair, t0);
        s.touch(&paths("/a/x"), t0);
        s.retry(&pair, t0);
        assert_eq!(s.next_deadline(), Some(t0 + ms(DELAY)));
    }

    #[test]
    fn the_cap_never_undercuts_the_pairs_own_delay() {
        let t0 = Instant::now();
        let mut slow = rp("/a", "/b", Direction::Single);
        slow.delay = 600_000;
        let mut s = schedule(vec![slow.clone()], t0);
        s.retry(&slow, t0);
        s.retry(&slow, t0);
        assert_eq!(s.next_deadline(), Some(t0 + Duration::from_secs(600)));
    }

    #[test]
    fn busy_pair_does_not_starve_a_due_one() {
        let t0 = Instant::now();
        let mut s = schedule(
            vec![
                rp("/a", "/b", Direction::Single),
                rp("/busy", "/c", Direction::Single),
            ],
            t0,
        );
        for i in 0..20 {
            s.touch(&paths("/busy/x"), t0 + ms(DELAY - 1 + i));
        }
        let due = s.take_due(t0 + ms(DELAY + 20));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].from, PathBuf::from("/a"));
    }

    #[test]
    fn replace_keeps_known_timers_and_arms_new_pairs() {
        let t0 = Instant::now();
        let a = rp("/a", "/b", Direction::Single);
        let new = rp("/c", "/d", Direction::Single);
        let mut s = schedule(vec![a.clone()], t0);
        s.touch(&paths("/a/x"), t0 + ms(10_000));

        s.replace(vec![a, new], t0 + ms(20_000));

        let due = s.take_due(t0 + ms(11_000));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].from, PathBuf::from("/a"));
        assert_eq!(s.take_due(t0 + ms(21_000)).len(), 1);
    }

    #[test]
    fn replace_drops_removed_pairs() {
        let t0 = Instant::now();
        let mut s = schedule(vec![rp("/a", "/b", Direction::Single)], t0);
        s.replace(Vec::new(), t0);
        assert_eq!(s.len(), 0);
        assert!(s.next_deadline().is_none());
    }

    #[test]
    fn next_deadline_is_the_earliest() {
        let t0 = Instant::now();
        let mut s = schedule(
            vec![
                rp("/a", "/b", Direction::Single),
                rp("/c", "/d", Direction::Single),
            ],
            t0,
        );
        s.touch(&paths("/a/x"), t0 + ms(500));
        assert_eq!(s.next_deadline(), Some(t0 + ms(DELAY)));
    }

    #[test]
    fn roots_are_deduplicated_and_follow_direction() {
        let t0 = Instant::now();
        let s = schedule(
            vec![
                rp("/a", "/b", Direction::Single),
                rp("/a", "/c", Direction::Both),
            ],
            t0,
        );
        let roots: Vec<_> = s.roots().into_iter().collect();
        assert_eq!(
            roots,
            [PathBuf::from("/a"), PathBuf::from("/c")],
            "single excludes /b, both includes /c, /a once"
        );
    }
}
