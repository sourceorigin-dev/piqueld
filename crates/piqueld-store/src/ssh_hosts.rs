//! Hosts Git reaches repositories on over SSH, saved through the API, with
//! the private key piqueld signs in with encrypted.
use crate::integration::Sealed;
use crate::secrets::{Envelope, SecretOwner};
use crate::{Author, SecurityEvent, Store, StoreError, now_ms};
use piqueld_core::api::{SshHost, SshHostKey};
use zeroize::Zeroizing;

/// A saved SSH host, without its private key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredSshHost {
    /// The host.
    pub host: SshHost,
    /// The host keys trusted there.
    pub host_keys: Vec<SshHostKey>,
    /// The public half of the key piqueld signs in with.
    pub public_key: String,
}

/// A key piqueld signs in to an SSH host with.
pub struct SshKeyPair {
    /// The public key, `<type> <base64> <comment>`.
    pub public: String,
    /// The OpenSSH private key.
    pub private: Zeroizing<String>,
}

/// Where `host`'s private key is encrypted.
const fn sealed(host: &str) -> Sealed<'_> {
    Sealed {
        owner: SecretOwner::SshHost(host),
        field: "private_key",
    }
}

impl Store {
    /// Every saved SSH host, by host.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn ssh_hosts(&self) -> Result<Vec<StoredSshHost>, StoreError> {
        let rows = sqlx::query!("SELECT host, host_keys, public_key FROM ssh_hosts ORDER BY host")
            .fetch_all(&self.pool)
            .await
            .map_err(StoreError::database)?;
        rows.into_iter()
            .map(|row| Self::stored_ssh_host(row.host, &row.host_keys, row.public_key))
            .collect()
    }

    /// The saved SSH host `host` with its decrypted key.
    ///
    /// # Errors
    /// Returns secret storage errors, such as a lost master key, or storage
    /// errors.
    pub async fn ssh_host_key(
        &self,
        host: &SshHost,
    ) -> Result<Option<(StoredSshHost, SshKeyPair)>, StoreError> {
        let name = host.as_str();
        let Some(row) = sqlx::query!(
            "SELECT host, host_keys, public_key, nonce, ciphertext FROM ssh_hosts WHERE host=?1",
            name
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        let envelope = Envelope {
            nonce: row.nonce,
            ciphertext: row.ciphertext,
        };
        let private = sealed(name).open(self, &envelope)?;
        let private =
            Zeroizing::new(String::from_utf8(private.to_vec()).map_err(StoreError::corrupt)?);
        let stored = Self::stored_ssh_host(row.host, &row.host_keys, row.public_key.clone())?;
        let key = SshKeyPair {
            public: row.public_key,
            private,
        };
        Ok(Some((stored, key)))
    }

    /// Saves `host` with the `host_keys` trusted there and `key`, which
    /// the author's actor needs `settings:manage` for. Records an
    /// `ssh_host_changed` security event and audit entry, without the
    /// private key.
    ///
    /// # Errors
    /// Returns refusal, secret storage or database errors.
    pub async fn put_ssh_host(
        &self,
        author: impl Into<Author<'_>>,
        host: &SshHost,
        host_keys: &[SshHostKey],
        key: &SshKeyPair,
    ) -> Result<(), StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let name = host.as_str();
        let host_keys = host_keys
            .iter()
            .map(SshHostKey::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        let envelope = sealed(name)
            .seal(self, &mut change.tx, key.private.as_bytes())
            .await?;
        let now = now_ms();
        let created = sqlx::query_scalar!(
            r#"SELECT NOT EXISTS(SELECT 1 FROM ssh_hosts WHERE host=?1) AS "created!: bool""#,
            name
        )
        .fetch_one(&mut *change.tx)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!(
            "INSERT INTO ssh_hosts(host,host_keys,public_key,nonce,ciphertext,created_at_ms,updated_at_ms)
            VALUES(?1,?2,?3,?4,?5,?6,?6)
            ON CONFLICT(host) DO UPDATE SET host_keys=excluded.host_keys,public_key=excluded.public_key,
            nonce=excluded.nonce,ciphertext=excluded.ciphertext,updated_at_ms=excluded.updated_at_ms",
            name,
            host_keys,
            key.public,
            envelope.nonce,
            envelope.ciphertext,
            now,
        )
        .execute(&mut *change.tx)
        .await
        .map_err(StoreError::database)?;
        let verb = if created { "saved" } else { "changed" };
        let message = format!("The SSH host {name} was {verb}");
        let audit = format!("SSH host {name} {verb}");
        change
            .commit(SecurityEvent::SshHostChanged, &message, &audit)
            .await
    }

    /// Removes the saved SSH host `host`, which the author's actor needs
    /// `settings:manage` for. Records an `ssh_host_changed` security event
    /// and audit entry.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when it isn't saved, or refusal or database
    /// errors.
    pub async fn delete_ssh_host(
        &self,
        author: impl Into<Author<'_>>,
        host: &SshHost,
    ) -> Result<(), StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let name = host.as_str();
        let deleted = sqlx::query!("DELETE FROM ssh_hosts WHERE host=?1", name)
            .execute(&mut *change.tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        if deleted == 0 {
            return Err(StoreError::NotFound);
        }
        let message = format!("The SSH host {name} was removed");
        let audit = format!("SSH host {name} removed");
        change
            .commit(SecurityEvent::SshHostChanged, &message, &audit)
            .await
    }

    /// Whether `cipher` decrypts `envelope`, the saved key of `host`, for
    /// checking a master key.
    pub(crate) fn ssh_host_opens(
        cipher: &crate::secrets::SecretCipher,
        host: &str,
        envelope: &Envelope,
    ) -> bool {
        sealed(host).opens(cipher, envelope)
    }

    /// A saved SSH host from its row.
    fn stored_ssh_host(
        host: String,
        host_keys: &str,
        public_key: String,
    ) -> Result<StoredSshHost, StoreError> {
        Ok(StoredSshHost {
            host: SshHost::parse(host).map_err(StoreError::corrupt)?,
            host_keys: host_keys
                .lines()
                .map(SshHostKey::parse)
                .collect::<Result<_, _>>()
                .map_err(StoreError::corrupt)?,
            public_key,
        })
    }
}
