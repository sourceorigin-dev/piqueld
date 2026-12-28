//! Logins to container registries set in the configuration file, one
//! `[[registries]]` table each, with the password read from a credential
//! file.

use crate::{ConfigError, Credential, CredentialFile, schema_from_raw};
use piqueld_core::ErrorChain as _;
use piqueld_core::RegistryLogin;
use piqueld_core::api::{RegistryHost, RegistryPassword, RegistryUsername};
use serde::Deserialize;

/// A registry login, with its password read. Its schema, and its
/// documentation, are those of its TOML form, `RawRegistryConfig`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(try_from = "RawRegistryConfig")]
pub struct RegistryConfig {
    /// The registry's host.
    pub host: RegistryHost,
    /// The registry user.
    pub username: RegistryUsername,
    /// The password, read from `password_file`.
    pub password: Credential,
}

/// A login that application image pulls from the registry `host` send:
/// preparing a deployment, pulling an image again for a promotion, a restore
/// or an automatic rollback, and Swarm starting a service's tasks. Builds
/// don't use it. The entry pins its host's login: the API, `piquelctl
/// registry` and the dashboard show it as set in the configuration file and
/// can't change it. A login stored through the API for the same host is kept,
/// unused, and applies again once the file no longer sets the host. Logins
/// for other hosts can still be stored through the API.
#[derive(Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
struct RawRegistryConfig {
    /// The registry's host, lowercase, with its port if it has one, as
    /// image references name it, such as `ghcr.io` or
    /// `registry.example.com:5000`: one with a dot or a port, or
    /// `localhost`. Docker Hub, which an image without a registry pulls
    /// from, is `docker.io`. Each host takes one login.
    #[schema(value_type = String)]
    host: RegistryHost,
    /// The registry user, 1 to 256 bytes.
    #[schema(value_type = String, min_length = 1, max_length = 256)]
    username: RegistryUsername,
    /// A file holding the user's password or, better, an access token, 1 to
    /// 8192 bytes.
    password_file: CredentialFile,
}

impl TryFrom<RawRegistryConfig> for RegistryConfig {
    type Error = String;
    fn try_from(raw: RawRegistryConfig) -> Result<Self, Self::Error> {
        Ok(Self {
            password: Credential::read("password", raw.password_file)
                .map_err(|error| error.chain())?,
            host: raw.host,
            username: raw.username,
        })
    }
}

schema_from_raw!(RegistryConfig => RawRegistryConfig);

impl RegistryConfig {
    /// The login, or `None` for a password a structural check left unread.
    #[must_use]
    pub fn login(&self) -> Option<RegistryLogin> {
        Some(RegistryLogin {
            username: self.username.clone(),
            password: RegistryPassword::parse(self.password.value()?).ok()?,
        })
    }

    /// Requires one entry per host, each with a password of at most 8192
    /// bytes.
    pub(crate) fn validate(registries: &[Self]) -> Result<(), ConfigError> {
        let mut hosts = std::collections::BTreeSet::new();
        for registry in registries {
            let host = &registry.host;
            ConfigError::require(
                hosts.insert(host),
                format!("registries: {host} has more than one login"),
            )?;
            if let Some(password) = registry.password.value() {
                RegistryPassword::parse(password)
                    .map_err(|error| ConfigError::Invalid(format!("registries {host}: {error}")))?;
            }
        }
        Ok(())
    }
}
