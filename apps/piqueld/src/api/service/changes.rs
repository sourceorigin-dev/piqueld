//! Changes that finish even when the client that asked for them disconnects,
//! and the wait for them at shutdown.
use super::{ApplicationError, ApplicationService};
use tokio_util::task::task_tracker::TaskTrackerToken;
use tracing::Instrument;

/// A change being made. `close_changes` waits for it until this drops, or
/// until the work given to `finish` ends.
#[must_use = "shutdown waits for a change only while this is held"]
pub(crate) struct RunningChange {
    /// Keeps `close_changes` waiting until it drops.
    _running: TaskTrackerToken,
}

impl ApplicationService {
    /// Begins one change, which `close_changes` waits for until the returned
    /// value drops.
    ///
    /// # Errors
    /// [`ApplicationError::ShuttingDown`] once `close_changes` was called.
    pub(crate) fn begin_change(&self) -> Result<RunningChange, ApplicationError> {
        let change = RunningChange {
            _running: self.changes.token(),
        };
        if self.changes.is_closed() {
            return Err(ApplicationError::ShuttingDown);
        }
        Ok(change)
    }

    /// Lets no further change begin, and waits for the running ones.
    pub async fn close_changes(&self) {
        self.changes.close();
        self.changes.wait().await;
    }
}

impl RunningChange {
    /// Runs `work` to its end, whether or not the caller waits for it.
    /// Returns `None`, logging that `name` failed, when it panicked.
    pub(crate) async fn finish<T: Send + 'static>(
        self,
        name: &'static str,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Option<T> {
        let work = tokio::spawn(work.in_current_span());
        let logged = async move {
            let _running = self;
            work.await
                .inspect_err(|error| log_error!(ERROR, *error, "the {name} failed"))
                .ok()
        };
        tokio::spawn(logged.in_current_span()).await.ok().flatten()
    }
}
