//! Hosts Git reaches repositories on over SSH, set in the configuration
//! file: the key piqueld signs in with and the host keys it trusts.
use super::{ConfigError, Credential, CredentialFile, schema_from_raw};
use piqueld_core::ErrorChain as _;
use piqueld_core::api::{SshHost, SshHostKey};
use serde::Deserialize;

/// One `[[checkouts.ssh_hosts]]` entry. Its schema is that of its TOML
/// form, `RawSshHostConfig`.
///
/// ```toml
/// [[checkouts.ssh_hosts]]
/// host = "github.com"
/// private_key_file = "github-deploy-key"
/// host_keys = ["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl"]
/// ```
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(try_from = "RawSshHostConfig")]
pub struct SshHostConfig {
    /// The host.
    pub host: SshHost,
    /// The OpenSSH private key Git signs in with.
    pub private_key: Credential,
    /// The host keys Git trusts there.
    pub host_keys: Vec<SshHostKey>,
}

/// A host Git reaches repositories on over SSH. Git signs in there with
/// this key, and trusts only these host keys. The host can't then be
/// changed from the dashboard or `piquelctl`.
#[derive(Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
struct RawSshHostConfig {
    /// The host, as repository URLs name it, such as `github.com`, or
    /// `git.example.com:2222` on another port than 22.
    #[schema(value_type = String)]
    host: SshHost,
    /// The OpenSSH private key Git signs in with, without a passphrase.
    private_key_file: CredentialFile,
    /// The host keys to trust, `<type> <base64>` as `ssh-keyscan` prints
    /// them after the host. Check their fingerprints with the ones the
    /// server publishes.
    #[schema(value_type = Vec<String>, min_items = 1)]
    host_keys: Vec<SshHostKey>,
}

impl TryFrom<RawSshHostConfig> for SshHostConfig {
    type Error = String;
    fn try_from(raw: RawSshHostConfig) -> Result<Self, Self::Error> {
        if raw.host_keys.is_empty() {
            return Err(format!("SSH host {} needs at least one host key", raw.host));
        }
        Ok(Self {
            private_key: Credential::read("private_key", raw.private_key_file)
                .map_err(|error| error.chain())?,
            host: raw.host,
            host_keys: raw.host_keys,
        })
    }
}

schema_from_raw!(SshHostConfig => RawSshHostConfig);

impl SshHostConfig {
    /// Checks that `hosts` name each host once, and that keys read hold an
    /// OpenSSH private key.
    pub(super) fn validate(hosts: &[Self]) -> Result<(), ConfigError> {
        let mut seen = std::collections::BTreeSet::new();
        for host in hosts {
            ConfigError::require(
                seen.insert(&host.host),
                format!("checkouts.ssh_hosts names {} twice", host.host),
            )?;
            if let Some(key) = host.private_key.value() {
                ConfigError::require(
                    key.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"),
                    format!(
                        "the private key of SSH host {} isn't an OpenSSH private key",
                        host.host
                    ),
                )?;
            }
        }
        Ok(())
    }
}
