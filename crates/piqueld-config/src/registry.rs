//! Logins to container registries set in the configuration file, one
//! `[[registries]]` table each, with the password read from a credential
//! file.

use crate::{ConfigError, Credential, CredentialError, CredentialFile, schema_from_raw};
use piqueld_core::registry::{RegistryHost, RegistryLogin, RegistryUsername};
use serde::Deserialize;
use std::collections::BTreeMap;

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

/// A login that every application image pull from the registry `host` sends,
/// such as when a deployment pulls a private image, or a promotion or a restore
/// pulls it again. The API, `piquelctl registry` and the dashboard show it as
/// set in the configuration file, and can't change or delete it. A login set
/// through the API for the same host stays stored, unused, and applies again
/// once this file no longer sets one.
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
    /// A file holding the user's password or, better, an access token.
    password_file: CredentialFile,
}

impl TryFrom<RawRegistryConfig> for RegistryConfig {
    type Error = CredentialError;
    fn try_from(raw: RawRegistryConfig) -> Result<Self, Self::Error> {
        Ok(Self {
            host: raw.host,
            username: raw.username,
            password: Credential::read("password", raw.password_file)?,
        })
    }
}

schema_from_raw!(RegistryConfig => RawRegistryConfig);

impl RegistryConfig {
    /// The logins of `registries`, by host.
    ///
    /// # Errors
    /// [`ConfigError::Invalid`] when two name the same host, or a password,
    /// once read, is too long.
    pub(crate) fn logins(
        registries: &[Self],
    ) -> Result<BTreeMap<RegistryHost, RegistryLogin>, ConfigError> {
        let mut logins = BTreeMap::new();
        for registry in registries {
            let login = RegistryLogin {
                username: registry.username.clone(),
                password: registry.password.expose().to_owned(),
            };
            if registry.password.value().is_some() {
                login.check().map_err(|error| {
                    ConfigError::Invalid(format!("registries {}: {error}", registry.host))
                })?;
            }
            ConfigError::require(
                logins.insert(registry.host.clone(), login).is_none(),
                format!("registries: {} has more than one login", registry.host),
            )?;
        }
        Ok(logins)
    }
}
