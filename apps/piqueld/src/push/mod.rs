//! The installation's registration with the push relay, `[push] relay_url`.
//! While the daemon setting `push.enabled` is on, [`Push::run`] registers with
//! no data about the installation, rotates the secret daily, and registers
//! anew if the relay forgot it. Turned off, or with another relay named, it
//! asks the relay it registered with to remove the registration.

use piqueld_core::ErrorChain as _;
use piqueld_core::push::{Credential, RelayError, RelayErrorCode, Rotated, Subscription, paths};
use piqueld_store::{PushEnrollment, RetiredPushEnrollment, Store, StoreError};
use reqwest::Method;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

mod heartbeat;
mod phones;
#[cfg(test)]
mod tests;

/// How long a request to the relay may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the secret is replaced.
const ROTATE_AFTER: Duration = Duration::from_hours(24);
/// How often the worker checks on the registration while all is well.
const CHECK_INTERVAL: Duration = Duration::from_hours(1);
/// How soon the worker tries again after a failure.
const RETRY_INTERVAL: Duration = Duration::from_mins(5);

/// Where the registration stands, for `piquelctl doctor` and the dashboard.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PushState {
    /// `push.enabled` is off and nothing is left to remove from the relay, or
    /// [`Push::run`] hasn't started.
    Off,
    /// Registering, or removing a registration.
    Pending,
    /// Registered since `enrolled_at_ms`, in Unix milliseconds.
    Registered {
        /// When.
        enrolled_at_ms: i64,
    },
    /// The last attempt failed, for this reason.
    Failing(String),
}

/// Why the relay couldn't be used.
#[derive(Debug, thiserror::Error)]
pub enum PushError {
    /// The relay couldn't be reached or answered unreadably.
    #[error("couldn't reach the push relay")]
    Request(#[from] reqwest::Error),
    /// The relay refused the request.
    #[error("the push relay refused: {} ({})", .0.message, .0.code)]
    Refused(RelayError),
    /// A relay didn't remove a retired registration.
    #[error("couldn't remove a retired registration from {relay_url}")]
    Removal {
        /// The relay's base URL.
        relay_url: String,
        /// Why.
        source: Box<Self>,
    },
    /// The installation isn't registered, so no phone can be alerted.
    #[error("this installation isn't registered with a push relay")]
    Unregistered,
    /// The operator has not enabled monitoring or has paused it.
    #[error("enable daemon heartbeats and resume them before testing")]
    HeartbeatOff,
    /// The session's phone gets no alerts.
    #[error("this session doesn't alert its phone")]
    PhoneOff,
    /// The operating system gave no randomness for a profile key.
    #[error("couldn't generate a profile key")]
    Random(#[from] getrandom::Error),
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl PushError {
    /// Whether the relay doesn't know the credential, as after it removed
    /// an idle installation.
    fn unauthorized(&self) -> bool {
        matches!(self, Self::Refused(error) if error.code == RelayErrorCode::Unauthorized)
    }
}

/// Whether `period` passed since `since_ms`, in Unix milliseconds.
fn elapsed(since_ms: i64, period: Duration) -> bool {
    piqueld_store::now_ms() - since_ms >= i64::try_from(period.as_millis()).unwrap_or(i64::MAX)
}

/// The relay's client and the registration's state.
pub(crate) struct Push {
    /// The relay's base URL, without a trailing slash.
    relay_url: String,
    /// Sends the requests.
    client: reqwest::Client,
    /// Where the registration stands.
    state: parking_lot::Mutex<PushState>,
    /// Told when the stored registration changed outside [`Self::run`].
    changed: tokio::sync::Notify,
    /// Wakes the heartbeat worker on enrollment or a monitoring change.
    heartbeat_changed: tokio::sync::Notify,
    /// Held while using the registration, so no request carries a secret
    /// being replaced and no subscription is mistaken for an abandoned one.
    exchange: tokio::sync::Mutex<()>,
}

impl Push {
    /// A client of the relay at `relay_url`, which identifies itself only as
    /// `piqueld`.
    ///
    /// # Errors
    /// The HTTP client can't be built.
    pub(crate) fn new(relay_url: &str) -> Result<Self, reqwest::Error> {
        Ok(Self {
            relay_url: relay_url.trim_end_matches('/').to_owned(),
            client: reqwest::Client::builder()
                .timeout(REQUEST_TIMEOUT)
                .user_agent("piqueld")
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            state: parking_lot::Mutex::new(PushState::Off),
            changed: tokio::sync::Notify::new(),
            heartbeat_changed: tokio::sync::Notify::new(),
            exchange: tokio::sync::Mutex::new(()),
        })
    }

    /// The same client, for the relay at `relay_url`.
    pub(crate) fn configured(&self, relay_url: &str) -> Self {
        Self {
            relay_url: relay_url.trim_end_matches('/').to_owned(),
            client: self.client.clone(),
            state: parking_lot::Mutex::new(PushState::Off),
            changed: tokio::sync::Notify::new(),
            heartbeat_changed: tokio::sync::Notify::new(),
            exchange: tokio::sync::Mutex::new(()),
        }
    }

    /// The relay's base URL.
    pub(crate) fn relay_url(&self) -> &str {
        &self.relay_url
    }

    /// Where the registration stands.
    pub(crate) fn state(&self) -> PushState {
        self.state.lock().clone()
    }

    /// Has [`Self::run`] look at the registration again, after `push.enabled`
    /// or the stored registration changed. The state is pending until then.
    pub(crate) fn wake(&self) {
        *self.state.lock() = PushState::Pending;
        self.changed.notify_one();
    }

    /// Keeps the registration as `push.enabled` asks, at once, after every
    /// [`Self::wake`], and every [`CHECK_INTERVAL`], or [`RETRY_INTERVAL`]
    /// after a failure, until cancelled.
    pub(crate) async fn run(&self, store: &Store, cancellation: CancellationToken) {
        loop {
            let Some(step) = cancellation.run_until_cancelled(self.step(store)).await else {
                return;
            };
            let wait = match step {
                Ok(()) => CHECK_INTERVAL,
                Err(error) => {
                    let error = error.chain();
                    tracing::warn!(%error, "couldn't keep the push relay registration");
                    *self.state.lock() = PushState::Failing(error);
                    RETRY_INTERVAL
                }
            };
            tokio::select! {
                () = cancellation.cancelled() => return,
                () = self.changed.notified() => {}
                () = piqueld_core::wait::pause(wait) => {}
            }
        }
    }

    /// Retires the registration unless `push.enabled` is on and it is with
    /// this relay, forgets those retired too long ago, and asks the relays of
    /// the other retired ones to remove them. While `push.enabled` is on, also
    /// registers, or rotates the secret when due, even when a removal fails.
    ///
    /// # Errors
    /// A relay or the store failed.
    pub(crate) async fn step(&self, store: &Store) -> Result<(), PushError> {
        let _exchange = self.exchange.lock().await;
        let kept = store.settings().push.enabled.then_some(&*self.relay_url);
        store.retire_push_enrollment(kept).await?;
        store.forget_expired_push_installations().await?;
        let removed = self.remove_retired(store).await;
        if store.settings().push.enabled {
            self.keep(store).await?;
        } else if removed.is_ok() {
            *self.state.lock() = PushState::Off;
        }
        removed
    }

    /// Asks the relays of the retired registrations to remove them,
    /// forgetting each once removed or unknown there.
    ///
    /// # Errors
    /// The store failed, or the first removal to fail, after trying them all.
    async fn remove_retired(&self, store: &Store) -> Result<(), PushError> {
        let mut result = Ok(());
        for retired in store.retired_push_installations().await? {
            let removed = match retired {
                Ok(retired) => self.remove(store, retired).await,
                Err(error) => Err(error.into()),
            };
            result = result.and(removed);
        }
        result
    }

    /// Checks the registration, or registers when there is none, or the relay
    /// forgot it, and `push.enabled` is still on.
    ///
    /// # Errors
    /// The relay or the store failed.
    async fn keep(&self, store: &Store) -> Result<(), PushError> {
        let registered = match store.push_enrollment().await? {
            Some(enrollment) => {
                let installation = enrollment.credential.installation.clone();
                match self.refresh(store, enrollment).await {
                    Ok(()) => true,
                    Err(error) if error.unauthorized() => {
                        tracing::info!(%installation, "the push relay forgot the registration; registering anew");
                        store.forget_push_installation(&installation).await?;
                        false
                    }
                    Err(error) => return Err(error),
                }
            }
            None => false,
        };
        if !registered {
            *self.state.lock() = PushState::Pending;
            store.require_secret_key().await?;
            if store.settings().push.enabled {
                let credential = self.enroll().await?;
                store
                    .save_push_enrollment(&self.relay_url, &credential)
                    .await?;
                self.wake_heartbeat();
                tracing::info!(installation = %credential.installation, "registered with the push relay");
            }
        }
        *self.state.lock() = match store.push_enrollment().await? {
            Some(enrollment) => PushState::Registered {
                enrolled_at_ms: enrollment.enrolled_at_ms,
            },
            None => PushState::Pending,
        };
        Ok(())
    }

    /// Rotates the secret of `enrollment` when older than [`ROTATE_AFTER`],
    /// then uses the current one, which retires any previous one at the relay,
    /// to reconcile the phones subscribed there. A registration retired
    /// meanwhile keeps its previous secret, to be removed with.
    ///
    /// # Errors
    /// The relay or the store failed.
    async fn refresh(&self, store: &Store, enrollment: PushEnrollment) -> Result<(), PushError> {
        let mut credential = enrollment.credential;
        if elapsed(enrollment.rotated_at_ms, ROTATE_AFTER) {
            credential.secret = self.rotate(&credential).await?.secret;
            if !store
                .rotate_push_secret(&credential.installation, &credential.secret)
                .await?
            {
                return Ok(());
            }
        }
        let listed: Vec<Subscription> =
            Self::send(self.request(Method::GET, paths::SUBSCRIPTIONS, &credential))
                .await?
                .json()
                .await?;
        self.reconcile(store, &credential, &listed).await
    }

    /// Registers a new installation, sending nothing about this one.
    async fn enroll(&self) -> Result<Credential, PushError> {
        let request = self
            .client
            .post(format!("{}{}", self.relay_url, paths::INSTALLATIONS));
        Ok(Self::send(request).await?.json().await?)
    }

    /// Replaces `credential`'s secret.
    async fn rotate(&self, credential: &Credential) -> Result<Rotated, PushError> {
        let request = self.request(Method::POST, paths::INSTALLATION_SECRET, credential);
        Ok(Self::send(request).await?.json().await?)
    }

    /// A request to `path` at this relay, authenticated with `credential`.
    fn request(
        &self,
        method: Method,
        path: &str,
        credential: &Credential,
    ) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.relay_url))
            .header(reqwest::header::AUTHORIZATION, credential.authorization())
    }

    /// Removes the `retired` installation, its subscriptions with it, from
    /// the relay it is with, then forgets it.
    ///
    /// # Errors
    /// The relay failed or refused, other than by not knowing it, or the store
    /// failed.
    async fn remove(&self, store: &Store, retired: RetiredPushEnrollment) -> Result<(), PushError> {
        {
            let mut state = self.state.lock();
            if *state == PushState::Off {
                *state = PushState::Pending;
            }
        }
        let RetiredPushEnrollment {
            relay_url,
            credential,
        } = retired;
        let request = self
            .client
            .delete(format!("{relay_url}{}", paths::INSTALLATION))
            .header(reqwest::header::AUTHORIZATION, credential.authorization());
        match Self::send(request).await {
            Err(error) if !error.unauthorized() => Err(PushError::Removal {
                relay_url,
                source: Box::new(error),
            }),
            Ok(_) | Err(_) => {
                let installation = &credential.installation;
                store.forget_push_installation(installation).await?;
                tracing::info!(%installation, "forgot a retired push relay registration");
                Ok(())
            }
        }
    }

    /// Sends `request`, returning the relay's answer, or its refusal as an
    /// error.
    async fn send(request: reqwest::RequestBuilder) -> Result<reqwest::Response, PushError> {
        let response = request.send().await?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        Err(PushError::Refused(response.json().await.unwrap_or_else(
            |_| RelayError {
                code: RelayErrorCode::Internal,
                message: if status == reqwest::StatusCode::NOT_FOUND {
                    "the relay doesn't support this endpoint".to_owned()
                } else {
                    format!("the relay answered {status}")
                },
            },
        )))
    }
}
