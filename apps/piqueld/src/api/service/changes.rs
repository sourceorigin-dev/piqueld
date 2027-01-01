//! Changes that finish even when the client that asked for them disconnects,
//! and the wait for them at shutdown.
use super::ApplicationService;
use tracing::Instrument;

impl ApplicationService {
    /// Runs `change`, which gets this service, to its end, whether or not the
    /// caller waits for it. Returns `None`, logging why under `name`, when it
    /// panicked, or without starting it once `close_changes` was called.
    pub(crate) async fn finish<T, F>(
        self,
        name: &'static str,
        change: impl FnOnce(Self) -> F,
    ) -> Option<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let running = self.changes.token();
        if self.changes.is_closed() {
            tracing::warn!("refused the {name}: piqueld is shutting down");
            return None;
        }
        let change = tokio::spawn(change(self).in_current_span());
        let logged = async move {
            let _running = running;
            change
                .await
                .inspect_err(|error| log_error!(ERROR, *error, "the {name} failed"))
                .ok()
        };
        tokio::spawn(logged.in_current_span()).await.ok().flatten()
    }

    /// Makes `finish` refuse further changes, and waits for those it started.
    pub async fn close_changes(&self) {
        self.changes.close();
        self.changes.wait().await;
    }
}
