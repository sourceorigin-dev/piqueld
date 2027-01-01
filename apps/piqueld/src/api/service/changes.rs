//! Changes that finish even when the client that asked for them disconnects,
//! and the wait for them at shutdown.
use super::ApplicationService;
use tokio::task::JoinError;
use tracing::Instrument;

impl ApplicationService {
    /// Runs `change`, which gets this service, to its end, whether or not the
    /// caller waits for it. A panic is logged either way, as `name` having
    /// failed.
    ///
    /// # Errors
    /// The change panicked, or the runtime shut down before it finished.
    pub(crate) async fn finish<T, F>(
        &self,
        name: &'static str,
        change: impl FnOnce(Self) -> F,
    ) -> Result<T, JoinError>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let change = tokio::spawn(change(self.clone()).in_current_span());
        let logged = async move {
            change
                .await
                .inspect_err(|error| log_error!(ERROR, *error, "the {name} failed"))
        };
        self.changes.spawn(logged.in_current_span()).await.flatten()
    }

    /// Waits for every change started with `finish`, including any started
    /// during the wait.
    pub async fn changes_finished(&self) {
        self.changes.close();
        self.changes.wait().await;
    }
}
