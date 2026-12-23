//! Hosts Git reaches repositories on over SSH, set in the configuration
//! file: the key piqueld signs in with and the host keys it trusts.
use super::{ConfigError, Credential, CredentialFile, schema_from_raw};
use piqueld_core::ErrorChain as _;
use piqueld_core::api::{SshHost, SshHostKey, SshRepository};
use serde::Deserialize;

/// Server keys shared by repositories on this SSH host and port.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SshHostConfig {
    /// Host name, optionally followed by a nonstandard port.
    #[schema(value_type = String)]
    pub host: SshHost,
    /// Verified host keys, each in OpenSSH public key format.
    #[schema(value_type = Vec<String>, min_items = 1)]
    pub host_keys: Vec<SshHostKey>,
}

/// A deploy key for a single Git repository.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(try_from = "RawSshRepositoryConfig")]
pub struct SshRepositoryConfig {
    /// The repository URL.
    pub repository: SshRepository,
    /// The repository's private deploy key.
    pub private_key: Credential,
}

/// A repository pinned to a host-provided deploy key.
#[derive(Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
struct RawSshRepositoryConfig {
    /// SSH repository URL, such as `git@github.com:example/notes.git`.
    #[schema(value_type = String)]
    repository: SshRepository,
    /// File containing an OpenSSH private key without a passphrase.
    private_key_file: CredentialFile,
}

impl TryFrom<RawSshRepositoryConfig> for SshRepositoryConfig {
    type Error = String;
    fn try_from(raw: RawSshRepositoryConfig) -> Result<Self, Self::Error> {
        Ok(Self {
            private_key: Credential::read("private_key", raw.private_key_file)
                .map_err(|error| error.chain())?,
            repository: raw.repository,
        })
    }
}

schema_from_raw!(SshRepositoryConfig => RawSshRepositoryConfig);

impl super::CheckoutsConfig {
    /// Requires unique repositories and a verified server for each.
    pub(super) fn validate_ssh(&self) -> Result<(), ConfigError> {
        let mut hosts = std::collections::BTreeSet::new();
        for host in &self.ssh_hosts {
            ConfigError::require(
                !host.host_keys.is_empty() && hosts.insert(host.host.clone()),
                format!(
                    "checkouts.ssh_hosts needs one entry with keys for {}",
                    host.host
                ),
            )?;
        }
        let mut seen = std::collections::BTreeSet::new();
        for entry in &self.ssh_repositories {
            let host = entry.repository.host();
            ConfigError::require(
                hosts.contains(host),
                format!("checkouts.ssh_hosts must include {host}"),
            )?;
            ConfigError::require(
                seen.insert(entry.repository.key()),
                "checkouts.ssh_repositories repeats a repository".to_owned(),
            )?;
        }
        Ok(())
    }
}
