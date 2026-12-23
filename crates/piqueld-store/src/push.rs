//! The installation's registration with the push relay, while the daemon
//! setting `push.enabled` is on, and those retired by turning it off or
//! naming another relay, until their relay removes them. Secrets are
//! encrypted with the master key; retiring and expiring don't need it.
use crate::secrets::{Envelope, SecretOwner};
use crate::{Store, StoreError, WriteTransaction, now_ms};
use piqueld_core::push::{Credential, IDLE_RETENTION, InstallationId, InstallationSecret};

/// Field bound into a secret's ciphertext.
pub(crate) const FIELD: &str = "secret";

/// The installation's registration with the push relay.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PushEnrollment {
    /// The base URL of the relay it is with.
    pub relay_url: String,
    /// Its ID and current secret.
    pub credential: Credential,
    /// When the relay registered it, in Unix milliseconds.
    pub enrolled_at_ms: i64,
    /// When its secret last changed, in Unix milliseconds.
    pub rotated_at_ms: i64,
}

/// A registration to remove from its relay.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RetiredPushEnrollment {
    /// The base URL of the relay it is with.
    pub relay_url: String,
    /// Its ID and secret.
    pub credential: Credential,
}

impl Store {
    /// The current registration, if any.
    ///
    /// # Errors
    /// Returns storage or decryption errors.
    pub async fn push_enrollment(&self) -> Result<Option<PushEnrollment>, StoreError> {
        let Some(row) = sqlx::query!(
            "SELECT relay_url,installation_id,nonce,ciphertext,enrolled_at_ms,rotated_at_ms
             FROM push_installation"
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        Ok(Some(PushEnrollment {
            relay_url: row.relay_url,
            credential: self.open_push_secret(
                &row.installation_id,
                &Envelope {
                    nonce: row.nonce,
                    ciphertext: row.ciphertext,
                },
            )?,
            enrolled_at_ms: row.enrolled_at_ms,
            rotated_at_ms: row.rotated_at_ms,
        }))
    }

    /// Saves `credential`, which the relay at `relay_url` just registered,
    /// as the current registration, retiring any previous one, or as retired
    /// if `push.enabled` is off.
    ///
    /// # Errors
    /// Returns storage or encryption errors.
    pub async fn save_push_enrollment(
        &self,
        relay_url: &str,
        credential: &Credential,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        let id = credential.installation.as_str();
        let envelope = self.seal_push_secret(&mut tx, credential).await?;
        let now = now_ms();
        if self.settings().push.enabled {
            Self::retire_push_enrollment_on(&mut tx, None).await?;
            sqlx::query!(
                "INSERT INTO push_installation(singleton,relay_url,installation_id,nonce,ciphertext,enrolled_at_ms,rotated_at_ms)
                 VALUES(1,?1,?2,?3,?4,?5,?5)",
                relay_url,
                id,
                envelope.nonce,
                envelope.ciphertext,
                now
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        } else {
            sqlx::query!(
                "INSERT INTO push_retired_installations(relay_url,installation_id,nonce,ciphertext,retired_at_ms)
                 VALUES(?1,?2,?3,?4,?5)",
                relay_url,
                id,
                envelope.nonce,
                envelope.ciphertext,
                now
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        }
        tx.commit().await.map_err(StoreError::database)
    }

    /// Replaces the current registration's secret with `secret`, after the
    /// relay rotated it. Changes nothing and returns `false` when
    /// `installation` is no longer current.
    ///
    /// # Errors
    /// Returns storage or encryption errors.
    pub async fn rotate_push_secret(
        &self,
        installation: &InstallationId,
        secret: InstallationSecret,
    ) -> Result<bool, StoreError> {
        let mut tx = self.begin_immediate().await?;
        let credential = Credential {
            installation: installation.clone(),
            secret,
        };
        let envelope = self.seal_push_secret(&mut tx, &credential).await?;
        let (id, now) = (installation.as_str(), now_ms());
        let current = sqlx::query!(
            "UPDATE push_installation SET nonce=?2,ciphertext=?3,rotated_at_ms=?4
             WHERE installation_id=?1",
            id,
            envelope.nonce,
            envelope.ciphertext,
            now
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .rows_affected()
            > 0;
        tx.commit().await.map_err(StoreError::database)?;
        Ok(current)
    }

    /// Retires the current registration, for removal from its relay, unless
    /// it is with the relay at `kept`.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn retire_push_enrollment(&self, kept: Option<&str>) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        Self::retire_push_enrollment_on(&mut tx, kept).await?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// [`Self::retire_push_enrollment`] inside `tx`, such as the one turning
    /// `push.enabled` off.
    pub(crate) async fn retire_push_enrollment_on(
        tx: &mut WriteTransaction<'_>,
        kept: Option<&str>,
    ) -> Result<(), StoreError> {
        let now = now_ms();
        sqlx::query!(
            "INSERT OR IGNORE INTO push_retired_installations(relay_url,installation_id,nonce,ciphertext,retired_at_ms)
             SELECT relay_url,installation_id,nonce,ciphertext,?1 FROM push_installation
             WHERE relay_url IS NOT ?2",
            now,
            kept
        )
        .execute(&mut **tx)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!(
            "DELETE FROM push_installation WHERE relay_url IS NOT ?1",
            kept
        )
        .execute(&mut **tx)
        .await
        .map_err(StoreError::database)
        .map(drop)
    }

    /// Forgets the registrations retired for [`IDLE_RETENTION`], which their
    /// relay has dropped by itself.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn forget_expired_push_installations(&self) -> Result<(), StoreError> {
        let expired = now_ms() - i64::try_from(IDLE_RETENTION.as_millis()).unwrap_or(i64::MAX);
        let mut tx = self.begin_immediate().await?;
        sqlx::query!(
            "DELETE FROM push_retired_installations WHERE retired_at_ms<=?1",
            expired
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// The retired registrations, oldest first, for removal from the relay,
    /// each a decryption error when its secret is unreadable.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn retired_push_installations(
        &self,
    ) -> Result<Vec<Result<RetiredPushEnrollment, StoreError>>, StoreError> {
        Ok(sqlx::query!(
            "SELECT relay_url,installation_id,nonce,ciphertext FROM push_retired_installations
             ORDER BY retired_at_ms,installation_id"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(|row| {
            Ok(RetiredPushEnrollment {
                relay_url: row.relay_url,
                credential: self.open_push_secret(
                    &row.installation_id,
                    &Envelope {
                        nonce: row.nonce,
                        ciphertext: row.ciphertext,
                    },
                )?,
            })
        })
        .collect())
    }

    /// Forgets `installation`, current or retired, once the relay removed it
    /// or no longer knows it.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn forget_push_installation(
        &self,
        installation: &InstallationId,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        let id = installation.as_str();
        sqlx::query!("DELETE FROM push_installation WHERE installation_id=?1", id)
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        sqlx::query!(
            "DELETE FROM push_retired_installations WHERE installation_id=?1",
            id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// Marks `installation`'s secret as due for rotation. For tests.
    ///
    /// # Errors
    /// Returns storage errors.
    #[cfg(any(test, feature = "testing"))]
    pub async fn expire_push_secret(
        &self,
        installation: &InstallationId,
    ) -> Result<(), StoreError> {
        let id = installation.as_str();
        sqlx::query!(
            "UPDATE push_installation SET rotated_at_ms=0 WHERE installation_id=?1",
            id
        )
        .execute(&self.pool)
        .await
        .map_err(StoreError::database)
        .map(drop)
    }

    /// Encrypts `credential`'s secret, bound to its installation.
    async fn seal_push_secret(
        &self,
        tx: &mut WriteTransaction<'_>,
        credential: &Credential,
    ) -> Result<Envelope, StoreError> {
        self.verified_secret_cipher(tx)
            .await?
            .encrypt(
                SecretOwner::PushInstallation(credential.installation.as_str()),
                FIELD,
                1,
                credential.secret.as_str().as_bytes(),
            )
            .map_err(StoreError::secret)
    }

    /// Decrypts the secret of the installation `id`.
    fn open_push_secret(&self, id: &str, envelope: &Envelope) -> Result<Credential, StoreError> {
        let secret = self.decrypt(SecretOwner::PushInstallation(id), FIELD, 1, envelope)?;
        Ok(Credential {
            installation: id.parse().map_err(StoreError::corrupt)?,
            secret: String::from_utf8(secret.to_vec())
                .map_err(StoreError::corrupt)?
                .parse()
                .map_err(StoreError::corrupt)?,
        })
    }
}
