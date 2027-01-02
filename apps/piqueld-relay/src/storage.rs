//! The relay's `SQLite` database: installations, each with the SHA-256
//! digests of its secrets, their subscriptions and missed-heartbeat state.

use crate::Relay;
use base64::Engine as _;
use piqueld_core::push::{
    Credential, InstallationId, InstallationSecret, Platform, ProfileKey, ProviderToken, Subscribe,
    Subscription, SubscriptionId, TokenError,
};
use sha2::{Digest as _, Sha256};
use sqlx::{Row as _, SqlitePool};
use std::time::Duration;

/// The schema, created when missing.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS installations (
    id TEXT PRIMARY KEY,
    secret_sha256 BLOB NOT NULL,
    previous_sha256 BLOB,
    created_at_ms INTEGER NOT NULL,
    last_seen_at_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS heartbeats (
    installation_id TEXT PRIMARY KEY REFERENCES installations(id) ON DELETE CASCADE,
    sequence INTEGER NOT NULL,
    deadline_ms INTEGER
) STRICT;
CREATE INDEX IF NOT EXISTS heartbeat_deadlines ON heartbeats(deadline_ms);
CREATE TABLE IF NOT EXISTS subscriptions (
    id TEXT PRIMARY KEY,
    installation_id TEXT NOT NULL REFERENCES installations(id) ON DELETE CASCADE,
    profile TEXT NOT NULL,
    platform TEXT NOT NULL,
    token TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    UNIQUE (installation_id, profile)
) STRICT;
CREATE TABLE IF NOT EXISTS heartbeat_phones (
    subscription_id TEXT PRIMARY KEY REFERENCES subscriptions(id) ON DELETE CASCADE,
    eligible_sequence INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    retry_at_ms INTEGER NOT NULL DEFAULT 0,
    alerted_sequence INTEGER
) STRICT;
";

/// Bytes of randomness in an installation or subscription ID.
const ID_BYTES: usize = 16;
/// Bytes of randomness in a secret.
const SECRET_BYTES: usize = 32;

/// Why a storage operation failed.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    /// `SQLite` failed.
    #[error("the relay's database failed")]
    Database(#[from] sqlx::Error),
    /// A stored token isn't one the relay writes.
    #[error("the relay's database holds an unreadable {column}")]
    Corrupt {
        /// The column holding it.
        column: &'static str,
        /// What is wrong with it.
        #[source]
        source: TokenError,
    },
    /// A stored platform isn't one this relay knows.
    #[error("the relay's database holds the unknown platform {0:?}")]
    UnknownPlatform(String),
    /// The operating system's random source failed.
    #[error("the random source failed")]
    Random(#[source] getrandom::Error),
}

/// Why a subscription couldn't be added.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SubscribeError {
    /// The installation holds [`crate::MAX_SUBSCRIPTIONS`] already.
    #[error(
        "the installation holds {} subscriptions, the most it may",
        crate::MAX_SUBSCRIPTIONS
    )]
    Limit,
    /// The installation was removed meanwhile.
    #[error("the installation was removed")]
    Removed,
    /// The database failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Where a subscription's alerts go.
pub(crate) struct Target {
    /// The provider.
    pub(crate) platform: Platform,
    /// The phone's provider token.
    pub(crate) token: ProviderToken,
    /// The profile the phone opens.
    pub(crate) profile: ProfileKey,
}

/// Creates the schema on `pool` where missing.
pub(crate) async fn create_schema(pool: &SqlitePool) -> Result<(), StorageError> {
    sqlx::raw_sql(SCHEMA).execute(pool).await?;
    Ok(())
}

/// Now, in Unix milliseconds.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, millis)
}

/// `duration` in whole milliseconds, saturating.
pub(crate) fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

/// A secret's SHA-256 digest, as stored.
pub(crate) fn digest(secret: &InstallationSecret) -> Vec<u8> {
    Sha256::digest(secret.as_str().as_bytes()).to_vec()
}

/// `bytes` random bytes, as URL-safe base64 without padding.
fn random(bytes: usize) -> Result<String, StorageError> {
    let mut buffer = vec![0; bytes];
    getrandom::fill(&mut buffer).map_err(StorageError::Random)?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buffer))
}

/// A random token of `bytes` bytes, parsed as `T`. `kind` names it in the
/// error when `T` refuses it.
fn random_token<T: std::str::FromStr<Err = TokenError>>(
    bytes: usize,
    kind: &'static str,
) -> Result<T, StorageError> {
    random(bytes)?
        .parse()
        .map_err(|source| StorageError::Corrupt {
            column: kind,
            source,
        })
}

/// Reads column `column` of `row` as a token `T`.
pub(crate) fn column<T: std::str::FromStr<Err = TokenError>>(
    row: &sqlx::sqlite::SqliteRow,
    column: &'static str,
) -> Result<T, StorageError> {
    row.try_get::<String, _>(column)?
        .parse()
        .map_err(|source| StorageError::Corrupt { column, source })
}

/// Reads the `platform` column of `row`.
fn platform(row: &sqlx::sqlite::SqliteRow) -> Result<Platform, StorageError> {
    let platform: String = row.try_get("platform")?;
    Platform::parse(&platform).ok_or(StorageError::UnknownPlatform(platform))
}

impl Relay {
    /// Enrolls a new installation and returns its credential.
    pub(crate) async fn enroll(&self) -> Result<Credential, StorageError> {
        let credential = Credential {
            installation: random_token(ID_BYTES, "installation ID")?,
            secret: random_token(SECRET_BYTES, "secret")?,
        };
        let now = now_ms();
        sqlx::query(
            "INSERT INTO installations(id,secret_sha256,created_at_ms,last_seen_at_ms)
             VALUES(?1,?2,?3,?3)",
        )
        .bind(credential.installation.as_str())
        .bind(digest(&credential.secret))
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(credential)
    }

    /// Whether `installation` has the secret `used` digests, as its current
    /// one or the one before a rotation not yet used.
    pub(crate) async fn accepts(
        &self,
        installation: &InstallationId,
        used: &[u8],
    ) -> Result<bool, StorageError> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM installations
             WHERE id=?1 AND (secret_sha256=?2 OR previous_sha256=?2))",
        )
        .bind(installation.as_str())
        .bind(used)
        .fetch_one(&self.pool)
        .await?)
    }

    /// Records a request of `installation` that used the secret `used`
    /// digests: the first with a rotated secret retires the previous one.
    /// `false` when the installation no longer has that secret.
    pub(crate) async fn record_use(
        &self,
        installation: &InstallationId,
        used: &[u8],
    ) -> Result<bool, StorageError> {
        Ok(sqlx::query(
            "UPDATE installations SET last_seen_at_ms=?3,
             previous_sha256=CASE secret_sha256 WHEN ?2 THEN NULL ELSE previous_sha256 END
             WHERE id=?1 AND (secret_sha256=?2 OR previous_sha256=?2)",
        )
        .bind(installation.as_str())
        .bind(used)
        .bind(now_ms())
        .execute(&self.pool)
        .await?
        .rows_affected()
            > 0)
    }

    /// Replaces the secret of `installation` and returns the new one. `used`
    /// is the digest of the secret the request authenticated with, which keeps
    /// working until the new one is first used. `None` when the installation
    /// no longer has that secret.
    pub(crate) async fn rotate(
        &self,
        installation: &InstallationId,
        used: Vec<u8>,
    ) -> Result<Option<InstallationSecret>, StorageError> {
        let secret: InstallationSecret = random_token(SECRET_BYTES, "secret")?;
        let rotated = sqlx::query(
            "UPDATE installations SET secret_sha256=?2,previous_sha256=?3
             WHERE id=?1 AND (secret_sha256=?3 OR previous_sha256=?3)",
        )
        .bind(installation.as_str())
        .bind(digest(&secret))
        .bind(used)
        .execute(&self.pool)
        .await?
        .rows_affected()
            > 0;
        Ok(rotated.then_some(secret))
    }

    /// Removes `installation` and its subscriptions; `false` when it no longer
    /// has the secret `used` digests.
    pub(crate) async fn remove_installation(
        &self,
        installation: &InstallationId,
        used: &[u8],
    ) -> Result<bool, StorageError> {
        Ok(sqlx::query(
            "DELETE FROM installations WHERE id=?1 AND (secret_sha256=?2 OR previous_sha256=?2)",
        )
        .bind(installation.as_str())
        .bind(used)
        .execute(&self.pool)
        .await?
        .rows_affected()
            > 0)
    }

    /// Removes installations last seen before `cutoff_ms`, and their
    /// subscriptions, returning how many.
    pub(crate) async fn remove_idle(&self, cutoff_ms: i64) -> Result<u64, StorageError> {
        Ok(
            sqlx::query("DELETE FROM installations WHERE last_seen_at_ms<?1")
                .bind(cutoff_ms)
                .execute(&self.pool)
                .await?
                .rows_affected(),
        )
    }

    /// The subscriptions of `installation`, in the order they were added.
    pub(crate) async fn subscriptions(
        &self,
        installation: &InstallationId,
    ) -> Result<Vec<Subscription>, StorageError> {
        sqlx::query(
            "SELECT id,profile,platform FROM subscriptions WHERE installation_id=?1
             ORDER BY created_at_ms,id",
        )
        .bind(installation.as_str())
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|row| {
            Ok(Subscription {
                id: column(row, "id")?,
                profile: column(row, "profile")?,
                platform: platform(row)?,
            })
        })
        .collect()
    }

    /// Adds a subscription for `request`'s profile to `installation`, or,
    /// when the profile has one, gives it `request`'s platform and token.
    pub(crate) async fn subscribe(
        &self,
        installation: &InstallationId,
        request: Subscribe,
    ) -> Result<Subscription, SubscribeError> {
        let mut tx = self.pool.begin().await.map_err(StorageError::from)?;
        let now = now_ms();
        let existing = sqlx::query(
            "UPDATE subscriptions SET platform=?3,token=?4,updated_at_ms=?5
             WHERE installation_id=?1 AND profile=?2 RETURNING id",
        )
        .bind(installation.as_str())
        .bind(request.profile.as_str())
        .bind(request.platform.as_str())
        .bind(request.token.as_str())
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        let id = if let Some(row) = existing {
            column(&row, "id")?
        } else {
            let held: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM subscriptions WHERE installation_id=?1")
                    .bind(installation.as_str())
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(StorageError::from)?;
            if held >= i64::from(crate::MAX_SUBSCRIPTIONS) {
                return Err(SubscribeError::Limit);
            }
            let id: SubscriptionId = random_token(ID_BYTES, "subscription ID")?;
            sqlx::query(
                "INSERT INTO subscriptions(id,installation_id,profile,platform,token,created_at_ms,updated_at_ms)
                 VALUES(?1,?2,?3,?4,?5,?6,?6)",
            )
            .bind(id.as_str())
            .bind(installation.as_str())
            .bind(request.profile.as_str())
            .bind(request.platform.as_str())
            .bind(request.token.as_str())
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|error| match error {
                sqlx::Error::Database(error) if error.is_foreign_key_violation() => {
                    SubscribeError::Removed
                }
                error => StorageError::from(error).into(),
            })?;
            id
        };
        tx.commit().await.map_err(StorageError::from)?;
        Ok(Subscription {
            id,
            profile: request.profile,
            platform: request.platform,
        })
    }

    /// Gives `subscription` of `installation` a new `token`; `false` when the
    /// installation has no such subscription.
    pub(crate) async fn change_token(
        &self,
        installation: &InstallationId,
        subscription: &SubscriptionId,
        token: &ProviderToken,
    ) -> Result<bool, StorageError> {
        Ok(sqlx::query(
            "UPDATE subscriptions SET token=?3,updated_at_ms=?4 WHERE id=?1 AND installation_id=?2",
        )
        .bind(subscription.as_str())
        .bind(installation.as_str())
        .bind(token.as_str())
        .bind(now_ms())
        .execute(&self.pool)
        .await?
        .rows_affected()
            > 0)
    }

    /// Removes `subscription` of `installation`; `false` when the
    /// installation has no such subscription.
    pub(crate) async fn unsubscribe(
        &self,
        installation: &InstallationId,
        subscription: &SubscriptionId,
    ) -> Result<bool, StorageError> {
        Ok(
            sqlx::query("DELETE FROM subscriptions WHERE id=?1 AND installation_id=?2")
                .bind(subscription.as_str())
                .bind(installation.as_str())
                .execute(&self.pool)
                .await?
                .rows_affected()
                > 0,
        )
    }

    /// Removes `subscription` if its alerts still go to `target`, which the
    /// provider no longer knows; `false` when that changed since.
    pub(crate) async fn remove_unregistered(
        &self,
        subscription: &SubscriptionId,
        target: &Target,
    ) -> Result<bool, StorageError> {
        Ok(
            sqlx::query("DELETE FROM subscriptions WHERE id=?1 AND platform=?2 AND token=?3")
                .bind(subscription.as_str())
                .bind(target.platform.as_str())
                .bind(target.token.as_str())
                .execute(&self.pool)
                .await?
                .rows_affected()
                > 0,
        )
    }

    /// Where alerts for `subscription` of `installation` go, if the
    /// installation has it.
    pub(crate) async fn target(
        &self,
        installation: &InstallationId,
        subscription: &SubscriptionId,
    ) -> Result<Option<Target>, StorageError> {
        sqlx::query(
            "SELECT platform,token,profile FROM subscriptions WHERE id=?1 AND installation_id=?2",
        )
        .bind(subscription.as_str())
        .bind(installation.as_str())
        .fetch_optional(&self.pool)
        .await?
        .map(|row| {
            Ok(Target {
                platform: platform(&row)?,
                token: column(&row, "token")?,
                profile: column(&row, "profile")?,
            })
        })
        .transpose()
    }
}
