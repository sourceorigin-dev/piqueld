//! The pace of the daemon's background loops.
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Ticks every period, skipping ticks missed while work ran. The first tick
/// completes at once.
pub(crate) struct Ticker(tokio::time::Interval);

impl Ticker {
    /// Creates a ticker ticking every `period`.
    pub(crate) fn new(period: Duration) -> Self {
        Self(piqueld_core::wait::ticks(period))
    }

    /// Waits for the next tick.
    pub(crate) async fn next(&mut self) {
        self.0.tick().await;
    }

    /// Waits for the next tick, returning `false` once `cancellation` is
    /// cancelled first.
    pub(crate) async fn tick(&mut self, cancellation: &CancellationToken) -> bool {
        tokio::select! {
            () = cancellation.cancelled() => false,
            () = self.next() => true,
        }
    }
}
