//! The disk budget Git checkouts share (see [`DiskBudget`]).

use super::TreeTooLarge;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::num::NonZeroU64;
use std::sync::Arc;
use tokio::sync::Notify;

/// The bytes every checkout held at once may take, `checkouts.max_bytes`,
/// which [`Self::resize`] changes while checkouts are held and others wait.
/// Waiting reservations are admitted in the order they asked. A lower limit
/// never takes back what is held: it applies as reservations are released.
/// A reservation larger than the limit is refused, including one already
/// waiting when the limit drops below it.
pub(crate) struct DiskBudget(Arc<Shared>);

/// What a budget and its reservations share.
struct Shared {
    /// The limit, what is held, and who waits.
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
    /// The tickets of waiting reservations, oldest first.
    waiting: VecDeque<u64>,
    /// The ticket the next reservation to wait takes.
    next: u64,
}

/// Bytes of a [`DiskBudget`] held until dropped.
pub(crate) struct DiskReservation {
    /// The budget they are held from.
    budget: Arc<Shared>,
    /// The bytes held.
    bytes: u64,
}

/// A place in a budget's queue, left when dropped.
struct Ticket<'a> {
    /// The budget waited on.
    budget: &'a Shared,
    /// Its number.
    number: u64,
}

impl DiskBudget {
    /// A budget of `limit` bytes, none held.
    pub(crate) fn new(limit: NonZeroU64) -> Self {
        Self(Arc::new(Shared {
            state: Mutex::new(State {
                limit: limit.get(),
                held: 0,
                waiting: VecDeque::new(),
                next: 0,
            }),
            changed: Notify::new(),
        }))
    }

    /// The most bytes held at once now.
    pub(crate) fn limit(&self) -> u64 {
        self.0.state.lock().limit
    }

    /// The bytes held now.
    #[cfg(test)]
    pub(crate) fn held(&self) -> u64 {
        self.0.state.lock().held
    }

    /// Holds at most `limit` bytes from now on, and has every waiting
    /// reservation look again: one that fits now goes ahead, and one larger
    /// than `limit` is refused.
    pub(crate) fn resize(&self, limit: NonZeroU64) {
        self.0.state.lock().limit = limit.get();
        self.0.changed.notify_waiters();
    }

    /// Holds `bytes` once they fit, after the reservations waiting before
    /// this one.
    ///
    /// # Errors
    /// [`TreeTooLarge`] when `bytes` exceed the limit, now or while waiting.
    pub(crate) async fn reserve(&self, bytes: u64) -> Result<DiskReservation, TreeTooLarge> {
        let ticket = {
            let mut state = self.0.state.lock();
            let number = state.next;
            state.next += 1;
            state.waiting.push_back(number);
            Ticket {
                budget: &self.0,
                number,
            }
        };
        loop {
            let changed = self.0.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let mut state = self.0.state.lock();
                if bytes > state.limit {
                    return Err(TreeTooLarge { limit: state.limit });
                }
                if state.waiting.front() == Some(&ticket.number)
                    && state.held.saturating_add(bytes) <= state.limit
                {
                    state.held += bytes;
                    return Ok(DiskReservation {
                        budget: Arc::clone(&self.0),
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
        if state.held.saturating_add(more) > state.limit {
            return Err(TreeTooLarge { limit: state.limit });
        }
        state.held += more;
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

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        self.budget
            .state
            .lock()
            .waiting
            .retain(|&number| number != self.number);
        self.budget.changed.notify_waiters();
    }
}

#[cfg(test)]
mod tests;
