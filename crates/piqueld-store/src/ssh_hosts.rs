//! Hosts Git reaches repositories on over SSH, saved through the API, with
//! the private key piqueld signs in with encrypted.
use crate::integration::Sealed;
use crate::secrets::{Envelope, SecretOwner};
use crate::{Author, SecurityEvent, Store, StoreError, now_ms};
use piqueld_core::api::{SshHostKey, SshRepository};
use zeroize::Zeroizing;

/// A saved SSH repository, without its private key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredSshRepository {
    /// The repository URL.
    pub repository: SshRepository,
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

/// Which signing key to use when saving a repository.
pub enum SshKeyChange {
    /// Update trust only, returning `NotFound` when a key must be generated.
    Keep,
    /// Use a newly generated key only if the repository is still absent.
    Create(SshKeyPair),
    /// Install a supplied key even if the repository already exists.
    Replace(SshKeyPair),
}

/// Where `host`'s private key is encrypted.
const fn sealed(host: &str) -> Sealed<'_> {
    Sealed {
        owner: SecretOwner::SshRepository(host),
        field: "private_key",
    }
}

impl Store {
    /// Every saved SSH repository, by URL.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn ssh_repositories(&self) -> Result<Vec<StoredSshRepository>, StoreError> {
        let rows = sqlx::query!("SELECT repository, host_keys, public_key FROM ssh_repositories JOIN ssh_hosts USING(host) ORDER BY repository")
            .fetch_all(&self.pool)
            .await
            .map_err(StoreError::database)?;
        rows.into_iter()
            .map(|row| {
                Self::stored_ssh_host(row.repository, row.host_keys.as_deref(), row.public_key)
            })
            .collect()
    }

    /// The saved SSH repository `repo` with its decrypted key.
    ///
    /// # Errors
    /// Returns secret storage errors, such as a lost master key, or storage
    /// errors.
    pub async fn ssh_repository_key(
        &self,
        repo: &SshRepository,
    ) -> Result<Option<(Vec<SshHostKey>, Zeroizing<String>)>, StoreError> {
        let id = repo.key();
        let Some(row) = sqlx::query!(
            "SELECT host_keys, nonce, ciphertext FROM ssh_repositories JOIN ssh_hosts USING(host) WHERE id=?1",
            id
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
        let private = sealed(id).open(self, &envelope)?;
        let private =
            Zeroizing::new(String::from_utf8(private.to_vec()).map_err(StoreError::corrupt)?);
        let keys = row
            .host_keys
            .map(|text| repo.host().host_keys(&text))
            .transpose()
            .map_err(StoreError::corrupt)?
            .unwrap_or_default();
        Ok(Some((keys, private)))
    }

    /// Saves the deploy key for `repo`. Pass no host keys for pinned trust,
    /// an empty slice to reuse saved trust, or verified keys to update trust.
    /// This is a settings change, which
    /// the author's actor needs `settings:manage` for. Records an
    /// `ssh_host_changed` security event and audit entry, without the
    /// private key.
    ///
    /// # Errors
    /// Returns refusal, secret storage or database errors.
    pub async fn put_ssh_repository(
        &self,
        author: impl Into<Author<'_>>,
        repo: &SshRepository,
        host_keys: Option<&[SshHostKey]>,
        key: SshKeyChange,
    ) -> Result<StoredSshRepository, StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let id = repo.key();
        let name = repo.as_str();
        let server = repo.host();
        let host = server.as_str();
        let keys = host_keys.filter(|keys| !keys.is_empty()).map(|keys| {
            keys.iter()
                .map(SshHostKey::as_str)
                .collect::<Vec<_>>()
                .join("\n")
        });
        let shared = sqlx::query_scalar!(
            "INSERT INTO ssh_hosts(host,host_keys) VALUES(?1,?2)
             ON CONFLICT(host) DO UPDATE SET host_keys=COALESCE(excluded.host_keys,ssh_hosts.host_keys)
             RETURNING host_keys",host,keys)
            .fetch_one(&mut *change.tx).await.map_err(StoreError::database)?;
        if shared.is_none() && host_keys.is_some() {
            return Err(StoreError::SshHostKeysMissing);
        }
        let now = now_ms();
        let existing = sqlx::query!(
            "SELECT repository, public_key FROM ssh_repositories WHERE id=?1",
            id
        )
        .fetch_optional(&mut *change.tx)
        .await
        .map_err(StoreError::database)?;
        let created = existing.is_none();
        let (name, public) = existing.map_or_else(
            || (name.to_owned(), None),
            |row| (row.repository, Some(row.public_key)),
        );
        let public = match (public, key) {
            (None, SshKeyChange::Keep) => return Err(StoreError::NotFound),
            (Some(public), SshKeyChange::Keep | SshKeyChange::Create(_)) => public,
            (_, SshKeyChange::Replace(key) | SshKeyChange::Create(key)) => {
                let envelope = sealed(id)
                    .seal(self, &mut change.tx, key.private.as_bytes())
                    .await?;
                sqlx::query!(
                    "INSERT INTO ssh_repositories(id,repository,host,public_key,nonce,ciphertext,created_at_ms,updated_at_ms)
                    VALUES(?1,?2,?3,?4,?5,?6,?7,?7)
                    ON CONFLICT(id) DO UPDATE SET public_key=excluded.public_key,
                    nonce=excluded.nonce,ciphertext=excluded.ciphertext,updated_at_ms=excluded.updated_at_ms",
                    id, name, host,
                    key.public,
                    envelope.nonce,
                    envelope.ciphertext,
                    now,
                )
                .execute(&mut *change.tx)
                .await
                .map_err(StoreError::database)?;
                key.public
            }
        };
        let verb = if created { "saved" } else { "changed" };
        let message = format!("The SSH repository {name} was {verb}");
        let audit = format!("SSH repository {name} {verb}");
        let saved = Self::stored_ssh_host(name, shared.as_deref(), public)?;
        change
            .commit(SecurityEvent::SshHostChanged, &message, &audit)
            .await?;
        Ok(saved)
    }

    /// Removes the saved SSH repository `repo`, which the author's actor needs
    /// `settings:manage` for. Records an `ssh_host_changed` security event
    /// and audit entry.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when it isn't saved, or refusal or database
    /// errors.
    pub async fn delete_ssh_repository(
        &self,
        author: impl Into<Author<'_>>,
        repo: &SshRepository,
    ) -> Result<(), StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let id = repo.key();
        let name = repo.as_str();
        let deleted = sqlx::query!("DELETE FROM ssh_repositories WHERE id=?1", id)
            .execute(&mut *change.tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        if deleted == 0 {
            return Err(StoreError::NotFound);
        }
        sqlx::query!("DELETE FROM ssh_hosts WHERE NOT EXISTS (SELECT 1 FROM ssh_repositories r WHERE r.host=ssh_hosts.host)")
            .execute(&mut *change.tx).await.map_err(StoreError::database)?;
        let message = format!("The SSH repository {name} was removed");
        let audit = format!("SSH repository {name} removed");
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

    /// A saved SSH repository from its row.
    fn stored_ssh_host(
        url: String,
        host_keys: Option<&str>,
        public_key: String,
    ) -> Result<StoredSshRepository, StoreError> {
        let repository = SshRepository::parse(url).map_err(StoreError::corrupt)?;
        Ok(StoredSshRepository {
            host_keys: host_keys
                .map(|text| repository.host().host_keys(text))
                .transpose()
                .map_err(StoreError::corrupt)?
                .unwrap_or_default(),
            repository,
            public_key,
        })
    }
}
