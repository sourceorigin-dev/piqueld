//! Logs a new dedicated dashboard node in without an interactive login: the
//! Tailscale Services OAuth client mints a single-use, preauthorized auth key
//! carrying its tag, as it does for the apps node.

use parking_lot::Mutex;
use piqueld_config::{
    TailscaleApiConfig,
    directories::PrivateFile,
    tailscale::{LocalApi, TailscaleApi},
};
use piqueld_core::{api::TailnetTag, tailnet::BackendState, wait};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

/// How long a freshly started `tailscaled` gets to say whether it has a login.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(10);
/// How often its state is read meanwhile.
const SETTLE_POLL: Duration = Duration::from_millis(200);

/// The file the minted key is handed to `tailscale up` in, removed once the
/// login finishes.
const KEY_FILE: &str = "enrollment-key";

/// What the auth key's description in the Tailscale admin console says.
const KEY_DESCRIPTION: &str = "piqueld dashboard node";

/// The enrollment a dedicated node without a login logs in through, or `None`
/// for an interactive login. A node still starting sees changes.
pub type EnrollmentSlot = Arc<Mutex<Option<Arc<Enrollment>>>>;

/// An OAuth client with a tag, which can enroll the dashboard node.
pub struct Enrollment {
    /// The client minting keys.
    api: TailscaleApi,
    /// The tag each key carries, and so the node.
    tag: TailnetTag,
}

impl Enrollment {
    /// Enrolls through `config`'s OAuth client, or `None` without a tag,
    /// since Tailscale only mints keys for tagged nodes to an OAuth client.
    ///
    /// # Errors
    /// Returns HTTP client initialization failures.
    pub fn new(config: &TailscaleApiConfig) -> reqwest::Result<Option<Self>> {
        let Some(tag) = config.tag.clone() else {
            return Ok(None);
        };
        let api = TailscaleApi::new(
            config.oauth_client_id.clone(),
            config.oauth_client_secret.clone(),
        )?;
        Ok(Some(Self { api, tag }))
    }

    /// Enrolls through `api`, tagging the node with `tag`.
    #[cfg(test)]
    pub(super) fn with_api(api: TailscaleApi, tag: TailnetTag) -> Self {
        Self { api, tag }
    }

    /// Mints a key with the enrollment in `slot` into a private file in the
    /// node's state directory `dir` and returns its path, once the node's
    /// `tailscaled`, read through `api`, says it needs a login. Remove the
    /// file with [`Self::forget`].
    ///
    /// Returns `None` without a file when `slot` is empty at the call or once
    /// the node needs a login, when the node has a login or doesn't say in
    /// time, when `cancelled` completes before the key is minted, or when
    /// minting or writing the key fails, which is logged.
    pub(super) async fn key_file(
        slot: &EnrollmentSlot,
        api: &LocalApi,
        dir: &Path,
        cancelled: impl Future<Output = ()>,
    ) -> Option<PathBuf> {
        let mint = async {
            if slot.lock().is_none() {
                return None;
            }
            let settled = wait::poll_until(SETTLE_TIMEOUT, SETTLE_POLL, || async {
                let state = api.status().await.ok()?.backend_state;
                (state != BackendState::NoState).then_some(state)
            })
            .await;
            if settled != Some(BackendState::NeedsLogin) {
                return None;
            }
            let Self { api, tag } = &*slot.lock().clone()?;
            match api.create_auth_key(tag, KEY_DESCRIPTION).await {
                Ok(key) => Some((key, tag.clone())),
                Err(error) => {
                    log_error!(
                        WARN,
                        error,
                        "could not mint a Tailscale auth key for the dashboard node; it waits for an interactive login. Grant the OAuth client Auth Keys: Write"
                    );
                    None
                }
            }
        };
        let (key, tag) = tokio::select! {
            () = cancelled => None,
            key = mint => key,
        }?;
        let path = dir.join(KEY_FILE);
        if let Err(error) = PrivateFile::at(&path).write(key.as_bytes()).await {
            log_error!(
                WARN,
                error,
                "could not hand the minted auth key to tailscale"
            );
            Self::forget(dir).await;
            return None;
        }
        tracing::info!(%tag, "logging the dashboard node in with a minted auth key");
        Some(path)
    }

    /// Removes the key file [`Self::key_file`] wrote in `dir`, if any.
    pub(super) async fn forget(dir: &Path) {
        if let Err(error) = PrivateFile::at(dir.join(KEY_FILE)).remove().await {
            log_error!(WARN, error, "could not remove the minted auth key");
        }
    }
}
