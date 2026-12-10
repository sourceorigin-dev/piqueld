//! Deploying on push: per-environment opt-out. How an
//! application syncs is a repository setting, changed with
//! [`ApplicationEdit::RepositorySync`](crate::edit::ApplicationEdit::RepositorySync).
pub use piqueld_core::sync::{
    EnvironmentSyncRequest, RepositorySync, SyncCheck, SyncState, SyncedHead, SystemActor,
    short_commit,
};

use crate::{Client, ClientError, EnvironmentView, client::EnvelopedCall};

impl Client {
    /// Opts an environment in or out of its application's sync.
    ///
    /// # Errors
    /// Returns transport, API, or decoding errors; previews are not found.
    pub async fn set_environment_sync(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<EnvironmentView, ClientError> {
        let request = EnvironmentSyncRequest { enabled };
        self.generated
            .set_environment_sync(id, None, &request)
            .data()
            .await
    }
}
