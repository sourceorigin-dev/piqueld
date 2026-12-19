//! Request limits: a count per key over each [`crate::RATE_PERIOD`].

use parking_lot::Mutex;
use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

/// How long to wait before the next request is admitted.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RetryAfter(pub(crate) Duration);

/// Admits at most `limit` requests per key in each period, which starts at
/// the key's first request after the previous one ended.
pub(crate) struct Limiter<K> {
    /// The most requests per period.
    limit: u32,
    /// Each key's current period: when it started and its requests.
    periods: Mutex<HashMap<K, (Instant, u32)>>,
}

impl<K: Eq + Hash> Limiter<K> {
    /// A limiter admitting `limit` requests per key per period.
    pub(crate) fn new(limit: u32) -> Self {
        Self {
            limit,
            periods: Mutex::default(),
        }
    }

    /// Counts a request for `key`.
    ///
    /// # Errors
    /// The key reached its limit this period: how long until the next.
    pub(crate) fn admit(&self, key: K) -> Result<(), RetryAfter> {
        let now = Instant::now();
        let mut periods = self.periods.lock();
        let (started, count) = periods.entry(key).or_insert((now, 0));
        let elapsed = now.duration_since(*started);
        if elapsed >= crate::RATE_PERIOD {
            (*started, *count) = (now, 0);
        } else if *count >= self.limit {
            return Err(RetryAfter(crate::RATE_PERIOD.saturating_sub(elapsed)));
        }
        *count += 1;
        Ok(())
    }

    /// Forgets the keys whose period ended.
    pub(crate) fn forget_past(&self) {
        let now = Instant::now();
        self.periods
            .lock()
            .retain(|_, (started, _)| now.duration_since(*started) < crate::RATE_PERIOD);
    }
}
