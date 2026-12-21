//! The disk budget Git checkouts share (see [`DiskBudget`]).

use super::TreeTooLarge;
use parking_lot::Mutex;
use std::num::NonZeroU64;
use std::sync::Arc;
use tokio::sync::Notify;

/// The bytes every checkout held at once may take, `checkouts.max_bytes`,
/// which [`Self::resize`] changes while checkouts are held and others wait.
/// Any reservation that fits can proceed. A lower limit
/// never takes back what is held: it applies as reservations are released.
/// A reservation larger than the limit is refused, including one already
/// waiting when the limit drops below it.
pub(crate) struct DiskBudget {
    /// The limit and the bytes held now.
    state: Mutex<State>,
    /// Wakes every waiting reservation to look again after any change.
    changed: Notify,
}

/// A budget's accounting.
struct State {
    /// The most bytes held at once.
    limit: u64,
    /// The bytes held now, which a lowered limit leaves above it until
    /// enough is released.
    held: u64,
}

impl State {
    /// Charges `bytes` if they fit in the remaining budget.
    fn try_hold(&mut self, bytes: u64) -> bool {
        if bytes > self.limit.saturating_sub(self.held) {
            return false;
        }
        self.held += bytes;
        true
    }
}

/// Bytes of a [`DiskBudget`] held until dropped.
pub(crate) struct DiskReservation {
    /// The budget they are held from.
    budget: Arc<DiskBudget>,
    /// The bytes held.
    bytes: u64,
}

impl DiskBudget {
    /// A budget of `limit` bytes, none held.
    pub(crate) fn new(limit: NonZeroU64) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                limit: limit.get(),
                held: 0,
            }),
            changed: Notify::new(),
        })
    }

    /// The most bytes held at once now.
    pub(crate) fn limit(&self) -> u64 {
        self.state.lock().limit
    }

    /// The bytes held now.
    #[cfg(test)]
    pub(crate) fn held(&self) -> u64 {
        self.state.lock().held
    }

    /// Holds at most `limit` bytes from now on, and has every waiting
    /// reservation look again: one that fits now goes ahead, and one larger
    /// than `limit` is refused.
    pub(crate) fn resize(&self, limit: NonZeroU64) {
        self.state.lock().limit = limit.get();
        self.changed.notify_waiters();
    }

    /// Holds `bytes` as soon as they fit.
    ///
    /// # Errors
    /// [`TreeTooLarge`] when `bytes` exceed the limit, now or while waiting.
    pub(crate) async fn reserve(
        self: &Arc<Self>,
        bytes: u64,
    ) -> Result<DiskReservation, TreeTooLarge> {
        loop {
            let changed = self.changed.notified();
            {
                let mut state = self.state.lock();
                if bytes > state.limit {
                    return Err(TreeTooLarge { limit: state.limit });
                }
                if state.try_hold(bytes) {
                    return Ok(DiskReservation {
                        budget: Arc::clone(self),
                        bytes,
                    });
                }
            }
            changed.await;
        }
    }
}

impl DiskReservation {
    /// Holds `more` bytes too if they fit now, without waiting.
    ///
    /// # Errors
    /// [`TreeTooLarge`] when they don't fit.
    pub(crate) fn grow(&mut self, more: u64) -> Result<(), TreeTooLarge> {
        let mut state = self.budget.state.lock();
        if !state.try_hold(more) {
            return Err(TreeTooLarge { limit: state.limit });
        }
        self.bytes += more;
        Ok(())
    }

    /// The bytes held.
    pub(crate) const fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl Drop for DiskReservation {
    fn drop(&mut self) {
        self.budget.state.lock().held -= self.bytes;
        self.budget.changed.notify_waiters();
    }
}

#[cfg(test)]
mod tests;
