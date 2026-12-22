//! Hosts Git reaches repositories on over SSH, each with the key piqueld
//! signs in with and the host keys it trusts.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub use crate::names::{
    SshHost, SshHostError, SshHostKey, SshHostKeyError, SshRepository, SshRepositoryError,
};

/// A repository Git reads over SSH, the public key piqueld signs in
/// with and the host keys it trusts there. Never holds the private key.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SshRepositoryView {
    /// The repository this key reads.
    #[schema(value_type = String)]
    pub repository: SshRepository,
    /// Whether the configuration file sets the shared server keys.
    pub trust_configured: bool,
    /// The public key to grant read access, such as a deploy key:
    /// `ssh-ed25519 AAAA… piqueld`.
    pub public_key: String,
    /// The host keys Git trusts on this host; any other is refused.
    pub host_keys: Vec<HostKey>,
    /// `configured` while the configuration file sets this repository, else
    /// `changed`.
    pub source: super::SettingSource,
    /// Whether the configuration file's repository takes the place of one saved
    /// through the API.
    #[serde(default)]
    pub overrides_stored: bool,
}

/// A host's public key and its SHA-256 fingerprint, as `ssh-keygen -l`
/// shows it, to compare with the one the server publishes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct HostKey {
    /// The key, `<type> <base64>`.
    pub key: SshHostKey,
    /// `SHA256:<base64>`.
    pub fingerprint: String,
}

/// What `PUT /api/v1/system/ssh-repositories/{repository}` takes: the host keys to trust
/// and, optionally, the private key to sign in with.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SshRepositoryRequest {
    /// The host keys to trust, `<type> <base64>`, shared by host. Check each
    /// fingerprint with the server's published ones first. Omit to reuse shared trust.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_keys: Option<Vec<SshHostKey>>,
    /// An OpenSSH private key without a passphrase. Omit it to keep the
    /// saved key, or, for a new repository, to have piqueld generate one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_key: Option<String>,
}

/// Shows the host keys, never the private key.
impl std::fmt::Debug for SshRepositoryRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SshRepositoryRequest")
            .field("host_keys", &self.host_keys)
            .field(
                "private_key",
                &self.private_key.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}
