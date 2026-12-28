//! Logins to container registries, which application image pulls send to
//! their registry: by registry host, each a username and a password.

use crate::manifest::{DOCKER_HUB, ImageParts, valid_registry_authority};
use crate::names::validated_string;
use serde::{Deserialize, Serialize};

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
    /// A registry user's name: 1 to [`MAX_USERNAME_BYTES`] bytes, without
    /// surrounding whitespace or control characters.
    RegistryUsername,
    RegistryUsernameError,
    "a registry username is 1 to 256 bytes, without surrounding whitespace or control characters",
    |value: &str| !value.is_empty()
        && value.len() <= MAX_USERNAME_BYTES
        && value.trim() == value
        && !value.chars().any(char::is_control)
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

    /// The server address a login to it names, as the Docker CLI stores it:
    /// `https://index.docker.io/v1/` for Docker Hub, else the host.
    #[must_use]
    pub fn server_address(&self) -> &str {
        if self.as_str() == DOCKER_HUB {
            "https://index.docker.io/v1/"
        } else {
            self.as_str()
        }
    }
}

/// A registry user's password or access token: 1 to [`MAX_PASSWORD_BYTES`]
/// bytes once trimmed. Its `Debug` hides it.
#[derive(Clone, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct RegistryPassword(String);

/// A password empty once trimmed, or longer than [`MAX_PASSWORD_BYTES`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("a registry password is 1 to {MAX_PASSWORD_BYTES} bytes once trimmed")]
pub struct RegistryPasswordError;

impl RegistryPassword {
    /// Trims `value`.
    ///
    /// # Errors
    /// [`RegistryPasswordError`] when it is empty once trimmed, or too long.
    pub fn parse(value: &str) -> Result<Self, RegistryPasswordError> {
        let trimmed = value.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_PASSWORD_BYTES {
            return Err(RegistryPasswordError);
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// The password, to send to the registry or encrypt.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for RegistryPassword {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

/// Never shows the password.
impl std::fmt::Debug for RegistryPassword {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("RegistryPassword(redacted)")
    }
}

/// A login to a container registry: a username and its password or access
/// token.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RegistryLogin {
    /// The registry user.
    pub username: RegistryUsername,
    /// The user's password or access token.
    pub password: RegistryPassword,
}

#[cfg(test)]
mod tests;
