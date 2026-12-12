//! Retrying failed work later, with a delay that grows with each failure.
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

/// How long to wait after each failure: `first_ms`, doubling up to `max_ms`.
#[derive(Clone, Copy)]
pub(super) struct BackoffPolicy {
    /// Delay after the first failure, in milliseconds.
    pub(super) first_ms: i64,
    /// Longest delay, in milliseconds.
    pub(super) max_ms: i64,
}

/// Consecutive failures of a retried task, and when it may run again.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Backoff {
    /// Consecutive failures so far.
    failures: u32,
    /// No attempt is made before this time.
    retry_at_ms: i64,
}

impl Backoff {
    /// Whether an attempt may be made at `now_ms`. A pass reads the clock
    /// a little later each time, so an attempt due within a second is ready
    /// rather than left to the next pass.
    pub(super) fn ready(self, now_ms: i64) -> bool {
        now_ms + 1000 >= self.retry_at_ms
    }

    /// Records a failure at `failed_at_ms`, delaying the next attempt as
    /// `policy` says.
    pub(super) fn fail(&mut self, policy: BackoffPolicy, failed_at_ms: i64) {
        self.failures += 1;
        let delay = policy.first_ms << (self.failures - 1).min(10);
        self.retry_at_ms = failed_at_ms + delay.min(policy.max_ms);
    }
}

/// Which planned entries a reconciliation loop acts on at each tick:
/// changed plans, failed entries whose backoff elapsed, and all entries
/// periodically to repair drift.
pub(super) struct Schedule<K, V> {
    /// The plan of the latest pass.
    plan: BTreeMap<K, V>,
    /// When every entry was last reconciled, which repairs drift.
    repaired: Option<Instant>,
    /// Entries whose latest attempt failed, and when each is retried.
    failing: BTreeMap<K, Backoff>,
    /// How often every entry is reconciled to repair drift.
    repair: Duration,
    /// Backoff policy applied to failed entries.
    retry: BackoffPolicy,
}

impl<K: Clone + Ord, V: PartialEq> Schedule<K, V> {
    /// Creates an empty schedule repairing drift every `repair` and backing
    /// off failures with `retry`.
    pub(super) fn new(repair: Duration, retry: BackoffPolicy) -> Self {
        Self {
            plan: BTreeMap::new(),
            repaired: None,
            failing: BTreeMap::new(),
            repair,
            retry,
        }
    }

    /// Whether every entry is reconciled at `now`, to repair drift.
    fn repairs(&self, now: Instant) -> bool {
        self.repaired
            .is_none_or(|at| now.saturating_duration_since(at) >= self.repair)
    }

    /// The entries of `plan` due at `now` (`now_ms` on the wall clock):
    /// those whose plan changed, failed ones whose backoff has elapsed, and
    /// every other one when a repair is due.
    pub(super) fn due(&self, plan: &BTreeMap<K, V>, now: Instant, now_ms: i64) -> BTreeSet<K> {
        let repairs = self.repairs(now);
        plan.iter()
            .filter(|(key, entry)| {
                self.plan.get(*key) != Some(*entry)
                    || self
                        .failing
                        .get(*key)
                        .map_or(repairs, |backoff| backoff.ready(now_ms))
            })
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Records a pass over the `due` entries of `plan`, of which `failed`
    /// failed. It started at `started`, and finished at `finished_ms` on the
    /// wall clock: remote calls are slow, so a failure's backoff starts when
    /// the pass ends.
    pub(super) fn record(
        &mut self,
        plan: BTreeMap<K, V>,
        due: &BTreeSet<K>,
        failed: BTreeSet<K>,
        started: Instant,
        finished_ms: i64,
    ) {
        if self.repairs(started) {
            self.repaired = Some(started);
        }
        self.failing.retain(|key, _| {
            plan.contains_key(key) && (!due.contains(key) || failed.contains(key))
        });
        for key in failed {
            self.failing
                .entry(key)
                .or_default()
                .fail(self.retry, finished_ms);
        }
        self.plan = plan;
    }
}
