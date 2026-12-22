//! Hosts Git reaches repositories on over SSH: the configuration file's,
//! read-only, then those saved through the API, each with the key piqueld
//! signs in with and the host keys it trusts.
use super::{ApplicationError, ApplicationService, Author};
use crate::git::ssh::OpenSsh;
use piqueld_core::api::{
    HostKey, SettingSource, SshHost, SshRepository, SshRepositoryRequest, SshRepositoryView,
};
use piqueld_store::{SshKeyChange, SshKeyPair, StoreError};
use zeroize::Zeroizing;

impl ApplicationService {
    /// Every SSH repository, the configuration file's first, without private keys.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn ssh_repositories(&self) -> Result<Vec<SshRepositoryView>, ApplicationError> {
        let ssh = self.sources.ssh();
        let stored = self.store.ssh_repositories().await?;
        let mut hosts = Vec::new();
        for (pinned, public_key) in ssh.pinned() {
            hosts.push(SshRepositoryView {
                repository: pinned.repository.clone(),
                trust_configured: true,
                public_key: public_key.clone(),
                host_keys: Self::host_keys(ssh.trust(pinned.repository.host()).unwrap_or_default()),
                source: SettingSource::Configured,
                overrides_stored: stored
                    .iter()
                    .any(|saved| saved.repository.key() == pinned.repository.key()),
            });
        }
        hosts.extend(
            (stored.into_iter())
                .filter(|saved| ssh.pin(&saved.repository).is_none())
                .map(|saved| self.saved_repository(saved)),
        );
        Ok(hosts)
    }

    /// Saves `repo` with the host keys `request` trusts and its private
    /// key; without one, keeps the saved key, or generates one for a new
    /// repo.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while the configuration file
    /// sets `repo`, [`ApplicationError::SshHostInvalid`] for empty host keys
    /// or for a private key OpenSSH can't read without a passphrase,
    /// [`ApplicationError::SshHostKey`] when no key can be generated, or the
    /// store's refusal.
    pub async fn put_ssh_repository(
        &self,
        author: impl Into<Author<'_>>,
        repo: &SshRepository,
        request: SshRepositoryRequest,
    ) -> Result<SshRepositoryView, ApplicationError> {
        if self.sources.ssh().pin(repo).is_some() {
            return Err(ApplicationError::IntegrationPinned("SSH repositories"));
        }
        let trust = self.sources.ssh().trust(repo.host());
        if trust.is_some() && request.host_keys.is_some() {
            return Err(ApplicationError::IntegrationPinned("SSH host keys"));
        }
        if request.host_keys.as_ref().is_some_and(Vec::is_empty) {
            return Err(ApplicationError::SshHostInvalid(
                "supply at least one verified host key or omit host_keys to reuse trust".to_owned(),
            ));
        }
        let keys = trust
            .is_none()
            .then_some(request.host_keys.as_deref().unwrap_or_default());
        let author = author.into();
        let save = async |key| self.store.put_ssh_repository(author, repo, keys, key).await;
        let result = if let Some(private) = request.private_key {
            let public = OpenSsh::public_key(&private)
                .await
                .map_err(|error| match error {
                    crate::git::ssh::OpenSshError::Failed { .. } => {
                        ApplicationError::SshHostInvalid(
                            "the private key must be readable by OpenSSH without a passphrase"
                                .to_owned(),
                        )
                    }
                    error => ApplicationError::SshHostKey(error),
                })?;
            let key = SshKeyPair {
                public,
                private: Zeroizing::new(private),
            };
            save(SshKeyChange::Replace(key)).await
        } else {
            match save(SshKeyChange::Keep).await {
                Err(StoreError::NotFound) => {
                    let key = OpenSsh::generate()
                        .await
                        .map_err(ApplicationError::SshHostKey)?;
                    save(SshKeyChange::Create(key)).await
                }
                result => result,
            }
        };
        Ok(self.saved_repository(result?))
    }

    /// The saved deploy key with effective trust, including a server pin.
    fn saved_repository(&self, saved: piqueld_store::StoredSshRepository) -> SshRepositoryView {
        let trust = self.sources.ssh().trust(saved.repository.host());
        SshRepositoryView {
            host_keys: Self::host_keys(trust.unwrap_or(&saved.host_keys)),
            trust_configured: trust.is_some(),
            repository: saved.repository,
            public_key: saved.public_key,
            source: SettingSource::Changed,
            overrides_stored: false,
        }
    }

    /// Removes the saved `repo`. Works while the configuration file sets it,
    /// to delete the one saved before.
    ///
    /// # Errors
    /// Returns the store's refusal or absence.
    pub async fn delete_ssh_repository(
        &self,
        author: impl Into<Author<'_>>,
        repo: &SshRepository,
    ) -> Result<(), ApplicationError> {
        Ok(self.store.delete_ssh_repository(author, repo).await?)
    }

    /// The keys `host` presents now, with their fingerprints, to check
    /// before trusting them.
    ///
    /// # Errors
    /// [`ApplicationError::SshHostKey`] when the host can't be reached or
    /// presents none.
    pub async fn scan_ssh_host(&self, host: &SshHost) -> Result<Vec<HostKey>, ApplicationError> {
        let keys = OpenSsh::scan(host)
            .await
            .map_err(ApplicationError::SshHostKey)?;
        Ok(Self::host_keys(&keys))
    }

    /// Checks the repository with its own deploy key.
    ///
    /// # Errors
    /// Returns absence for an unmanaged repository or the Git failure.
    pub async fn check_ssh_repository(&self, repo: &SshRepository) -> Result<(), ApplicationError> {
        self.sources
            .checkouts()
            .ssh_heads(repo.as_str())
            .await
            .map_err(ApplicationError::SshHostCheck)?
            .ok_or(StoreError::NotFound)?;
        Ok(())
    }

    /// `keys` with their fingerprints.
    fn host_keys(keys: &[piqueld_core::api::SshHostKey]) -> Vec<HostKey> {
        keys.iter()
            .map(|key| HostKey {
                fingerprint: key.fingerprint(),
                key: key.clone(),
            })
            .collect()
    }
}
