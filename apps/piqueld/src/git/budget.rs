//! The disk budget Git checkouts share (see [`DiskBudget`]).

use super::TreeTooLarge;
use parking_lot::Mutex;
use std::num::NonZeroU64;
use std::sync::Arc;
use tokio::sync::Notify;

/// The bytes every checkout held at once may take, `checkouts.max_bytes`,
/// which [`Self::resize`] changes while checkouts are held and others wait.
/// Reservations wait in the order requested. A lower limit leaves held
/// reservations in place until they are released.
/// A reservation larger than the limit is refused, including one already
/// waiting when the limit drops below it.
pub(crate) struct DiskBudget {
    /// Only the oldest waiter may reserve space.
    admission: tokio::sync::Mutex<()>,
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
            admission: tokio::sync::Mutex::new(()),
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

    /// Changes the limit and wakes all waiters to recheck their requests.
    pub(crate) fn resize(&self, limit: NonZeroU64) {
        self.state.lock().limit = limit.get();
        self.changed.notify_waiters();
    }

    /// Holds `bytes` once earlier requests have had their turn and there is room.
    ///
    /// # Errors
    /// [`TreeTooLarge`] when `bytes` exceed the limit, now or while waiting.
    pub(crate) async fn reserve(
        self: &Arc<Self>,
        bytes: u64,
    ) -> Result<DiskReservation, TreeTooLarge> {
        let admission = self.admission.lock();
        tokio::pin!(admission);
        let mut turn = None;
        loop {
            let changed = self.changed.notified();
            {
                let mut state = self.state.lock();
                if bytes > state.limit {
                    return Err(TreeTooLarge { limit: state.limit });
                }
                if turn.is_some() && state.try_hold(bytes) {
                    return Ok(DiskReservation {
                        budget: Arc::clone(self),
                        bytes,
                    });
                }
            }
            tokio::select! {
                biased;
                guard = &mut admission, if turn.is_none() => turn = Some(guard),
                () = changed => {}
            }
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
