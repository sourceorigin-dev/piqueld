//! Logins to container registries: those set through the API, kept in
//! `registry_logins` with their passwords encrypted, and those the
//! configuration file sets, which every application image pull reads while the
//! daemon runs (see `piqueld_core::registry`).
use crate::secrets::{Envelope, SecretCipher, SecretOwner};
use crate::{Author, Store, StoreError, now_ms};
use piqueld_core::access::{GlobalPermission, Permission};
use piqueld_core::api::{RegistryLoginSource, SavedRegistryLogin};
use piqueld_core::registry::{RegistryHost, RegistryLogin, RegistryLogins, RegistryUsername};
use std::collections::BTreeMap;

/// The permission every registry login change needs.
const MANAGE: Permission = Permission::Global(GlobalPermission::SettingsManage);
/// The name a login's password is encrypted under, for its host.
const PASSWORD: &str = "password";

impl Store {
    /// Reads the logins set through the API, decrypting their passwords. A
    /// login whose password doesn't decrypt, such as after the master key
    /// was lost, is left out, with a warning: pulls from its registry go
    /// without one until it is set again.
    pub(crate) async fn stored_registry_logins(
        pool: &sqlx::SqlitePool,
        key: &std::path::Path,
    ) -> Result<RegistryLogins, StoreError> {
        let rows =
            sqlx::query!("SELECT host AS \"host!\",username,nonce,ciphertext FROM registry_logins")
                .fetch_all(pool)
                .await
                .map_err(StoreError::database)?;
        if rows.is_empty() {
            return Ok(RegistryLogins::default());
        }
        let cipher = match SecretCipher::load(key, true) {
            Ok(cipher) => cipher,
            Err(error) => {
                tracing::warn!(%error, "ignoring the stored registry logins, whose passwords the secret key can't decrypt; pulls go without them until they are set again");
                return Ok(RegistryLogins::default());
            }
        };
        let mut stored = BTreeMap::new();
        for row in rows {
            let host = RegistryHost::parse(row.host).map_err(StoreError::corrupt)?;
            let envelope = Envelope {
                nonce: row.nonce,
                ciphertext: row.ciphertext,
            };
            let username = RegistryUsername::parse(row.username).map_err(StoreError::corrupt)?;
            let password = cipher
                .decrypt(
                    SecretOwner::RegistryLogin(host.as_str()),
                    PASSWORD,
                    1,
                    &envelope,
                )
                .map_err(|error| error.to_string())
                .and_then(|password| {
                    std::str::from_utf8(&password)
                        .map(str::to_owned)
                        .map_err(|error| format!("the password isn't UTF-8: {error}"))
                });
            match password {
                Ok(password) => {
                    stored.insert(host, RegistryLogin { username, password });
                }
                Err(error) => {
                    tracing::warn!(%host, %error, "ignoring a registry login whose password doesn't decrypt; pulls from its registry go without one until it is set again");
                }
            }
        }
        Ok(RegistryLogins {
            stored,
            ..RegistryLogins::default()
        })
    }

    /// Records the logins the configuration file sets, which apply over
    /// those set through the API, and which the API refuses to change. The
    /// daemon calls it once, at startup.
    pub fn configure_registry_logins(&self, configured: BTreeMap<RegistryHost, RegistryLogin>) {
        self.registry_logins
            .send_modify(|logins| logins.configured = configured);
    }

    /// The logins in effect now, which every application image pull reads
    /// as it starts, so a change applies to the next pull.
    #[must_use]
    pub fn registry_logins(&self) -> RegistryLogins {
        self.registry_logins.borrow().clone()
    }

    /// Notifies after every registry login change, and reads them.
    #[must_use]
    pub fn registry_login_changes(&self) -> tokio::sync::watch::Receiver<RegistryLogins> {
        self.registry_logins.subscribe()
    }

    /// Sets the login image pulls from `host` send, which the author's
    /// actor needs `settings:manage` for, checked in the same transaction,
    /// which also records the change in the audit trail, never the password.
    /// The password is encrypted with the secret master key. It applies to
    /// the next pull once committed.
    ///
    /// # Errors
    /// Refusal, [`piqueld_core::registry::RegistryLoginError`] for a login
    /// the configuration file sets or an invalid one, secret storage or
    /// database errors.
    pub async fn put_registry_login(
        &self,
        author: impl Into<Author<'_>>,
        host: &RegistryHost,
        login: RegistryLogin,
    ) -> Result<SavedRegistryLogin, StoreError> {
        login.check()?;
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        author.actor.require_on(&mut tx, MANAGE, None).await?;
        self.registry_logins.borrow().check(host)?;
        let cipher = self.verified_secret_cipher(&mut tx).await?;
        let envelope = cipher
            .encrypt(
                SecretOwner::RegistryLogin(host.as_str()),
                PASSWORD,
                1,
                login.password.as_bytes(),
            )
            .map_err(StoreError::secret)?;
        let (name, username, now) = (host.as_str(), login.username.as_str(), now_ms());
        sqlx::query!(
            "INSERT INTO registry_logins(host,username,nonce,ciphertext,created_at_ms,updated_at_ms)
            VALUES(?1,?2,?3,?4,?5,?5)
            ON CONFLICT(host) DO UPDATE SET username=excluded.username,nonce=excluded.nonce,
            ciphertext=excluded.ciphertext,updated_at_ms=excluded.updated_at_ms",
            name,
            username,
            envelope.nonce,
            envelope.ciphertext,
            now,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let change = format!("registry login for {host} set, as {:?}", login.username);
        let saved = SavedRegistryLogin {
            host: host.clone(),
            username: login.username.clone(),
            source: RegistryLoginSource::Stored,
        };
        self.commit_registry_login(tx, author, &change, |logins| {
            logins.stored.insert(host.clone(), login);
        })
        .await?;
        Ok(saved)
    }

    /// Deletes the login image pulls from `host` send, which the author's
    /// actor needs `settings:manage` for, recorded in the audit trail.
    ///
    /// # Errors
    /// Refusal, [`piqueld_core::registry::RegistryLoginError::Configured`]
    /// for a login the configuration file sets, [`StoreError::NotFound`]
    /// when none is stored, or database errors.
    pub async fn delete_registry_login(
        &self,
        author: impl Into<Author<'_>>,
        host: &RegistryHost,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        author.actor.require_on(&mut tx, MANAGE, None).await?;
        self.registry_logins.borrow().check(host)?;
        let name = host.as_str();
        let deleted = sqlx::query!("DELETE FROM registry_logins WHERE host=?1", name)
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        if deleted.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }
        let change = format!("registry login for {host} deleted");
        self.commit_registry_login(tx, author, &change, |logins| {
            logins.stored.remove(host);
        })
        .await
    }

    /// Commits `tx` with its audit record, `change`, then applies `apply`
    /// to the logins in effect while still holding the writer, so changes
    /// apply in the order they commit.
    async fn commit_registry_login(
        &self,
        mut tx: crate::WriteTransaction<'_>,
        author: Author<'_>,
        change: &str,
        apply: impl FnOnce(&mut RegistryLogins),
    ) -> Result<(), StoreError> {
        let appended = author
            .record_on(&mut tx, 200, Some(change), (None, None))
            .await?;
        let _writer = tx.commit_holding().await.map_err(StoreError::database)?;
        appended.committed();
        self.registry_logins.send_modify(apply);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
