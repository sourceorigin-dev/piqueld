//! Registry logins saved through the API, by registry host, with their
//! passwords encrypted with the secret master key.
use crate::integration::{IntegrationChange, Replacement, Sealed};
use crate::secrets::{Envelope, SecretOwner};
use crate::{Author, SecurityEvent, Store, StoreError, new_id, now_ms};
use piqueld_core::RegistryLogin;
use piqueld_core::api::{RegistryHost, RegistryLoginRequest, RegistryPassword, RegistryUsername};

/// A stored login, without its password.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredRegistryLogin {
    /// The registry's host.
    pub host: RegistryHost,
    /// The registry user.
    pub username: RegistryUsername,
}

/// Where the password of the login `id` is encrypted.
pub(crate) const fn sealed(id: &str) -> Sealed<'_> {
    Sealed {
        owner: SecretOwner::RegistryLogin(id),
        field: "password",
    }
}

/// A stored login's row, without its password.
struct LoginRow {
    /// Its host.
    host: String,
    /// Its user.
    username: String,
}

impl LoginRow {
    /// The login the row stores.
    fn decode(self) -> Result<StoredRegistryLogin, StoreError> {
        Ok(StoredRegistryLogin {
            host: RegistryHost::parse(self.host).map_err(StoreError::corrupt)?,
            username: RegistryUsername::parse(self.username).map_err(StoreError::corrupt)?,
        })
    }
}

impl Store {
    /// Lists the stored logins by host, without their passwords.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn registry_logins(&self) -> Result<Vec<StoredRegistryLogin>, StoreError> {
        let rows = sqlx::query_as!(
            LoginRow,
            "SELECT host,username FROM registry_logins ORDER BY host"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?;
        rows.into_iter().map(LoginRow::decode).collect()
    }

    /// The stored logins whose host `used` accepts, with their passwords,
    /// by host, for image pulls to send. The others aren't decrypted.
    ///
    /// # Errors
    /// Returns secret storage errors, such as a lost master key, or storage
    /// errors.
    pub async fn registry_login_credentials(
        &self,
        used: impl Fn(&RegistryHost) -> bool,
    ) -> Result<Vec<(RegistryHost, RegistryLogin)>, StoreError> {
        let rows = sqlx::query!(
            "SELECT id AS \"id!\",host,username,nonce,ciphertext FROM registry_logins ORDER BY host"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?;
        let mut logins = Vec::new();
        for row in rows {
            let host = RegistryHost::parse(row.host).map_err(StoreError::corrupt)?;
            if used(&host) {
                let envelope = Envelope {
                    nonce: row.nonce,
                    ciphertext: row.ciphertext,
                };
                let password = sealed(&row.id).open(self, &envelope)?;
                let password = String::from_utf8(password.to_vec()).map_err(StoreError::corrupt)?;
                let password = zeroize::Zeroizing::new(password);
                let login = RegistryLogin {
                    username: RegistryUsername::parse(row.username).map_err(StoreError::corrupt)?,
                    password: RegistryPassword::parse(&password).map_err(StoreError::corrupt)?,
                };
                logins.push((host, login));
            }
        }
        Ok(logins)
    }

    /// Creates or changes the login of `host`, which the author's actor
    /// needs `settings:manage` for, checked in the same transaction. A new
    /// login needs `request.password`; without one, an existing login keeps
    /// its own. Records a `registry_login_changed` security event and the
    /// change in the audit trail, never the password.
    ///
    /// # Errors
    /// Returns refusal, [`StoreError::RegistryPasswordRequired`], secret
    /// storage or database errors.
    pub async fn put_registry_login(
        &self,
        author: impl Into<Author<'_>>,
        host: &RegistryHost,
        request: RegistryLoginRequest,
    ) -> Result<StoredRegistryLogin, StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let host_str = host.as_str();
        let username = request.username.as_str();
        let existing = sqlx::query_scalar!(
            "SELECT id AS \"id!\" FROM registry_logins WHERE host=?1",
            host_str,
        )
        .fetch_optional(&mut *change.tx)
        .await
        .map_err(StoreError::database)?;
        let replacement = Replacement::decide(
            existing,
            request.password,
            StoreError::RegistryPasswordRequired,
        )?;
        let verb = replacement.verb();
        let now = now_ms();
        let id = match replacement {
            Replacement::Create(password) => {
                let id = new_id("reg");
                let envelope = self.seal_password(&mut change, &id, &password).await?;
                sqlx::query!(
                    "INSERT INTO registry_logins(id,host,username,nonce,ciphertext,created_at_ms,updated_at_ms)
                    VALUES(?1,?2,?3,?4,?5,?6,?6)",
                    id,
                    host_str,
                    username,
                    envelope.nonce,
                    envelope.ciphertext,
                    now,
                )
                .execute(&mut *change.tx)
                .await
                .map_err(StoreError::database)?;
                id
            }
            Replacement::Replace(id, password) => {
                let envelope = self.seal_password(&mut change, &id, &password).await?;
                sqlx::query!(
                    "UPDATE registry_logins SET username=?1,nonce=?2,ciphertext=?3,updated_at_ms=?4
                    WHERE id=?5",
                    username,
                    envelope.nonce,
                    envelope.ciphertext,
                    now,
                    id,
                )
                .execute(&mut *change.tx)
                .await
                .map_err(StoreError::database)?;
                id
            }
            Replacement::Keep(id) => {
                sqlx::query!(
                    "UPDATE registry_logins SET username=?1,updated_at_ms=?2 WHERE id=?3",
                    username,
                    now,
                    id,
                )
                .execute(&mut *change.tx)
                .await
                .map_err(StoreError::database)?;
                id
            }
        };
        let message = format!("The login for registry {host} was {verb}");
        let audit = format!("registry login {host_str:?} {id} {verb}: user {username:?}");
        let event = SecurityEvent::RegistryLoginChanged;
        change.commit(event, &message, &audit).await?;
        Ok(StoredRegistryLogin {
            host: host.clone(),
            username: request.username,
        })
    }

    /// Encrypts `password` for the login `id` inside `change`.
    async fn seal_password(
        &self,
        change: &mut IntegrationChange<'_, '_>,
        id: &str,
        password: &RegistryPassword,
    ) -> Result<Envelope, StoreError> {
        (sealed(id))
            .seal(self, &mut change.tx, password.expose().as_bytes())
            .await
    }

    /// Deletes the login of `host`, which the author's actor needs
    /// `settings:manage` for. Records a `registry_login_changed` security
    /// event and the deletion in the audit trail.
    ///
    /// # Errors
    /// Returns refusal, absence or database errors.
    pub async fn delete_registry_login(
        &self,
        author: impl Into<Author<'_>>,
        host: &RegistryHost,
    ) -> Result<(), StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let host_str = host.as_str();
        let id = sqlx::query_scalar!(
            "DELETE FROM registry_logins WHERE host=?1 RETURNING id AS \"id!\"",
            host_str,
        )
        .fetch_optional(&mut *change.tx)
        .await
        .map_err(StoreError::database)?
        .ok_or(StoreError::NotFound)?;
        let message = format!("The login for registry {host} was deleted");
        let audit = format!("registry login {host_str:?} {id} deleted");
        let event = SecurityEvent::RegistryLoginChanged;
        change.commit(event, &message, &audit).await
    }
}

#[cfg(test)]
mod tests;
