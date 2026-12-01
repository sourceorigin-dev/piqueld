//! Logins to container registries, which every application image pull sends to
//! its registry: set in the daemon's configuration file, or through the API,
//! which keeps them encrypted.

use crate::api::{RegistryLoginSource, SavedRegistryLogin};
use crate::manifest::{DOCKER_HUB, ImageParts, valid_registry_authority};
use crate::names::validated_string;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// The longest username a login takes, in bytes.
pub const MAX_USERNAME_BYTES: usize = 256;
/// The longest password a login takes, in bytes.
pub const MAX_PASSWORD_BYTES: usize = 8192;

validated_string!(
    /// A container registry's host, lowercase, with its port if it has one,
    /// as image references name it: `ghcr.io`, `registry.example.com:5000`.
    /// Docker Hub, which a reference without a registry pulls from, is
    /// `docker.io`.
    RegistryHost,
    RegistryHostError,
    "a registry host is a lowercase hostname with a dot or a port, or localhost, such as ghcr.io or registry.example.com:5000; Docker Hub is docker.io",
    |value: &str| value != "index.docker.io"
        && !value.bytes().any(|byte| byte.is_ascii_uppercase())
        && ImageParts::names_registry(value)
        && valid_registry_authority(value)
);

validated_string!(
    /// A registry user's name, 1 to [`MAX_USERNAME_BYTES`] bytes.
    RegistryUsername,
    RegistryUsernameError,
    "a registry username is 1 to 256 bytes",
    |value: &str| !value.is_empty() && value.len() <= MAX_USERNAME_BYTES
);

impl RegistryHost {
    /// Docker Hub's host, `docker.io`.
    #[must_use]
    pub fn docker_hub() -> Self {
        Self(DOCKER_HUB.to_owned())
    }

    /// The host of the registry `reference`, an image reference its grammar
    /// has already checked, pulls from.
    pub(crate) fn of_reference(reference: &str) -> Self {
        Self(ImageParts::split(reference).registry_host())
    }
}

/// A login to a container registry: a username and its password or access
/// token.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RegistryLogin {
    /// The registry user.
    #[schema(value_type = String, min_length = 1, max_length = 256)]
    pub username: RegistryUsername,
    /// The user's password or access token. Write-only: the API never
    /// returns it.
    #[schema(write_only, min_length = 1, max_length = 8192)]
    pub password: String,
}

impl RegistryLogin {
    /// Checks that the password is 1 to [`MAX_PASSWORD_BYTES`] bytes long;
    /// the username's type holds its own bounds.
    ///
    /// # Errors
    /// [`RegistryLoginError::Invalid`].
    pub const fn check(&self) -> Result<(), RegistryLoginError> {
        if self.password.is_empty() || self.password.len() > MAX_PASSWORD_BYTES {
            return Err(RegistryLoginError::Invalid);
        }
        Ok(())
    }
}

/// Leaves out the password.
impl std::fmt::Debug for RegistryLogin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RegistryLogin")
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

/// Why a registry login can't be set or deleted.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum RegistryLoginError {
    /// The configuration file pins the host's login.
    #[error(
        "the login for {0} is set in the daemon's configuration file: change it there, then restart the daemon"
    )]
    Configured(RegistryHost),
    /// The password is empty or too long.
    #[error("a registry login needs a password of 1 to {MAX_PASSWORD_BYTES} bytes")]
    Invalid,
}

/// The logins application image pulls send, by registry host: those the
/// configuration file sets, over those set through the API.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RegistryLogins {
    /// The logins the configuration file sets, which the API can't change.
    pub configured: BTreeMap<RegistryHost, RegistryLogin>,
    /// The logins set through the API. One under a configured host stays
    /// stored, unused, and applies again once the file no longer sets it.
    pub stored: BTreeMap<RegistryHost, RegistryLogin>,
}

impl RegistryLogins {
    /// The login a pull from `host` sends, if any.
    #[must_use]
    pub fn get(&self, host: &RegistryHost) -> Option<&RegistryLogin> {
        self.configured.get(host).or_else(|| self.stored.get(host))
    }

    /// Checks that the API may set or delete `host`'s login.
    ///
    /// # Errors
    /// [`RegistryLoginError::Configured`] when the configuration file sets it.
    pub fn check(&self, host: &RegistryHost) -> Result<(), RegistryLoginError> {
        if self.configured.contains_key(host) {
            return Err(RegistryLoginError::Configured(host.clone()));
        }
        Ok(())
    }

    /// The login of `host` as the API reports it, if there is one.
    #[must_use]
    pub fn saved(&self, host: &RegistryHost) -> Option<SavedRegistryLogin> {
        let (source, login) = match self.configured.get(host) {
            Some(login) => (RegistryLoginSource::Configured, login),
            None => (RegistryLoginSource::Stored, self.stored.get(host)?),
        };
        Some(SavedRegistryLogin {
            host: host.clone(),
            username: login.username.clone(),
            source,
        })
    }

    /// Every login as the API reports it, by host.
    #[must_use]
    pub fn list(&self) -> Vec<SavedRegistryLogin> {
        let hosts: std::collections::BTreeSet<_> =
            self.configured.keys().chain(self.stored.keys()).collect();
        hosts
            .into_iter()
            .filter_map(|host| self.saved(host))
            .collect()
    }
}

#[cfg(test)]
mod tests;
