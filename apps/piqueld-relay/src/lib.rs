//! The push relay: a service that piqueld installations enroll with to alert
//! their users' phones.
//!
//! An installation enrolls anonymously and gets an opaque ID and secret
//! ([`piqueld_core::push::Credential`]). With them it manages and alerts its
//! own subscriptions, one per phone profile, rotates its secret, and removes
//! itself. [`Relay::router`] serves the endpoints that
//! [`piqueld_core::push::paths`] names; [`Relay::prune`] removes
//! installations unseen for [`IDLE_RETENTION`].

use piqueld_core::push::{IDLE_RETENTION, InstallationId};
use sqlx::SqlitePool;
use std::sync::Arc;
use std::time::Duration;

mod apns;
mod caller;
mod heartbeat;
mod limits;
mod provider;
mod routes;
mod storage;
#[cfg(test)]
mod tests;

pub use apns::{Apns, ApnsKey, ApnsKeyError};
pub use provider::{Delivered, Provider, ProviderError, Unconfigured};
pub use storage::StorageError;

/// Requests one installation may make in a [`RATE_PERIOD`]: enough to alert
/// each of [`MAX_SUBSCRIPTIONS`] phones every five seconds, and 120 others.
pub const INSTALLATION_REQUESTS: u32 = 720;
/// Enrollments the relay accepts in a [`RATE_PERIOD`], from everyone.
pub const ENROLLMENTS: u32 = 30;
/// The period request limits count over.
pub const RATE_PERIOD: Duration = Duration::from_secs(60);
/// Subscriptions one installation may hold.
pub const MAX_SUBSCRIPTIONS: u32 = 50;
/// The largest request body the relay reads.
pub const BODY_LIMIT: usize = 4096;

/// The relay's state: its database, request limits and push provider.
#[derive(Clone)]
pub struct Relay {
    /// Installations and their subscriptions.
    pool: SqlitePool,
    /// Requests by installation.
    installations: Arc<limits::Limiter<InstallationId>>,
    /// Enrollments, counted together.
    enrollments: Arc<limits::Limiter<()>>,
    /// Delivers alerts.
    provider: Arc<dyn Provider>,
}

impl Relay {
    /// The relay on `pool`, whose schema it creates if missing, delivering
    /// through `provider`. `pool` must enforce foreign keys, which remove an
    /// installation's subscriptions with it, and hold one connection, since
    /// `SQLite` refuses concurrent writers.
    ///
    /// # Errors
    /// The schema can't be created.
    pub async fn open(pool: SqlitePool, provider: Arc<dyn Provider>) -> Result<Self, StorageError> {
        storage::create_schema(&pool).await?;
        Ok(Self {
            pool,
            installations: Arc::new(limits::Limiter::new(INSTALLATION_REQUESTS)),
            enrollments: Arc::new(limits::Limiter::new(ENROLLMENTS)),
            provider,
        })
    }

    /// Removes installations unseen for [`IDLE_RETENTION`], their
    /// subscriptions with them, and forgets request counts of past periods.
    /// Returns how many installations it removed.
    ///
    /// # Errors
    /// The database fails.
    pub async fn prune(&self) -> Result<u64, StorageError> {
        self.installations.forget_past();
        self.enrollments.forget_past();
        self.remove_idle(storage::now_ms() - storage::millis(IDLE_RETENTION))
            .await
    }
}
