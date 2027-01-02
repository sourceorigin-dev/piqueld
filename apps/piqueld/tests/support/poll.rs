//! Waiting for another process, such as a real Docker Engine, which converges
//! in the background and signals nothing to await. In-process work is awaited
//! by its events instead, such as `Store::wait_until`.

use piqueld_core::wait;
use std::time::Duration;

/// Runs `check` every `interval` until it returns `Some`, giving up with
/// `None` once `timeout` passed.
pub(crate) async fn eventually<T>(
    timeout: Duration,
    interval: Duration,
    mut check: impl AsyncFnMut() -> Option<T>,
) -> Option<T> {
    tokio::time::timeout(timeout, async {
        loop {
            if let Some(value) = check().await {
                return value;
            }
            // wall-clock: the process converges on its own and signals nothing;
            // check again after a pause.
            wait::pause(interval).await;
        }
    })
    .await
    .ok()
}
