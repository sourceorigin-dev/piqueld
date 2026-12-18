//! Hosts Git reaches repositories on over SSH: the configuration file's,
//! read-only, then those saved through the API, each with the key piqueld
//! signs in with and the host keys it trusts.
use super::{ApplicationError, ApplicationService, Author};
use crate::git::ssh::OpenSsh;
use piqueld_core::api::{HostKey, SettingSource, SshHost, SshHostRequest, SshHostView};
use piqueld_store::{SshKeyPair, StoreError};
use zeroize::Zeroizing;

impl ApplicationService {
    /// Every SSH host, the configuration file's first, without private keys.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn ssh_hosts(&self) -> Result<Vec<SshHostView>, ApplicationError> {
        let ssh = self.sources.ssh();
        let stored = self.store.ssh_hosts().await?;
        let mut hosts = Vec::new();
        for pinned in ssh.pinned() {
            let public_key = match OpenSsh::public_key(pinned.private_key.expose()).await {
                Ok(public_key) => public_key,
                Err(error) => {
                    log_error!(WARN, error, host = %pinned.host, "the configured SSH host's key is unreadable");
                    String::new()
                }
            };
            hosts.push(SshHostView {
                host: pinned.host.clone(),
                public_key,
                host_keys: Self::host_keys(&pinned.host_keys),
                source: SettingSource::Configured,
                overrides_stored: stored.iter().any(|saved| saved.host == pinned.host),
            });
        }
        hosts.extend(
            (stored.into_iter())
                .filter(|saved| ssh.pin(&saved.host).is_none())
                .map(|saved| SshHostView {
                    host_keys: Self::host_keys(&saved.host_keys),
                    host: saved.host,
                    public_key: saved.public_key,
                    source: SettingSource::Changed,
                    overrides_stored: false,
                }),
        );
        Ok(hosts)
    }

    /// Saves `host` with the host keys `request` trusts and its private
    /// key; without one, keeps the saved key, or generates one for a new
    /// host.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while the configuration file
    /// sets `host`, [`ApplicationError::SshHostInvalid`] without host keys
    /// or for a private key OpenSSH can't read without a passphrase,
    /// [`ApplicationError::SshHostKey`] when no key can be generated, or the
    /// store's refusal.
    pub async fn put_ssh_host(
        &self,
        author: impl Into<Author<'_>>,
        host: &SshHost,
        request: SshHostRequest,
    ) -> Result<SshHostView, ApplicationError> {
        if self.sources.ssh().pin(host).is_some() {
            return Err(ApplicationError::IntegrationPinned("SSH hosts"));
        }
        if request.host_keys.is_empty() {
            return Err(ApplicationError::SshHostInvalid(
                "trust at least one host key".to_owned(),
            ));
        }
        let key = match request.private_key {
            Some(private) => SshKeyPair {
                public: OpenSsh::public_key(&private).await.map_err(|error| {
                    ApplicationError::SshHostInvalid(format!(
                        "the private key must be an OpenSSH key without a passphrase: {error}"
                    ))
                })?,
                private: Zeroizing::new(private),
            },
            None => match self.store.ssh_host_key(host).await? {
                Some((_, key)) => key,
                None => OpenSsh::generate()
                    .await
                    .map_err(ApplicationError::SshHostKey)?,
            },
        };
        (self.store)
            .put_ssh_host(author, host, &request.host_keys, &key)
            .await?;
        Ok(SshHostView {
            host: host.clone(),
            public_key: key.public,
            host_keys: Self::host_keys(&request.host_keys),
            source: SettingSource::Changed,
            overrides_stored: false,
        })
    }

    /// Removes the saved `host`. Works while the configuration file sets it,
    /// to delete the one saved before.
    ///
    /// # Errors
    /// Returns the store's refusal or absence.
    pub async fn delete_ssh_host(
        &self,
        author: impl Into<Author<'_>>,
        host: &SshHost,
    ) -> Result<(), ApplicationError> {
        Ok(self.store.delete_ssh_host(author, host).await?)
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

    /// Lists the branches of `repository`, on `host`, as checkouts do, to
    /// check that the host's key reads it and its host key is trusted.
    ///
    /// # Errors
    /// [`ApplicationError::SshHostInvalid`] when `repository` isn't an SSH
    /// URL on `host`, [`StoreError::NotFound`] for a host piqueld doesn't
    /// have, or [`ApplicationError::SshHostCheck`] when Git fails.
    pub async fn check_ssh_host(
        &self,
        host: &SshHost,
        repository: &str,
    ) -> Result<(), ApplicationError> {
        if SshHost::of_repository(repository).as_ref() != Some(host) {
            return Err(ApplicationError::SshHostInvalid(format!(
                "{repository} isn't an SSH URL on {host}"
            )));
        }
        let known = self.sources.ssh().pin(host).is_some()
            || self.store.ssh_host_key(host).await?.is_some();
        if !known {
            return Err(StoreError::NotFound.into());
        }
        (self.sources.checkouts().heads(repository).await)
            .map_err(ApplicationError::SshHostCheck)?;
        Ok(())
    }

    /// `keys` with their fingerprints.
    fn host_keys(keys: &[piqueld_core::api::SshHostKey]) -> Vec<HostKey> {
        keys.iter()
            .map(|key| HostKey {
                fingerprint: OpenSsh::fingerprint(key),
                key: key.clone(),
            })
            .collect()
    }
}
