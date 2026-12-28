//! Registry logins through the API: the configuration file's, read-only,
//! and those stored in the database, never with their passwords.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub use crate::registry::{
    RegistryHost, RegistryHostError, RegistryPassword, RegistryPasswordError, RegistryUsername,
    RegistryUsernameError,
};

/// What `PUT /api/v1/system/registries/{host}` takes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RegistryLoginRequest {
    /// The registry user.
    #[schema(value_type = String, min_length = 1, max_length = 256)]
    pub username: RegistryUsername,
    /// The user's password or, better, an access token. Required to create
    /// a login; omitted, an existing one keeps its password. Write-only: the
    /// API never returns it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, min_length = 1, max_length = 8192, write_only)]
    pub password: Option<RegistryPassword>,
}

/// A registry login, as the API reports it: never its password.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct RegistryLoginView {
    /// The registry's host, such as `ghcr.io`, or `docker.io` for Docker Hub.
    #[schema(value_type = String)]
    pub host: RegistryHost,
    /// The registry user.
    #[schema(value_type = String)]
    pub username: RegistryUsername,
    /// Whether the configuration file's `[[registries]]` sets this host's
    /// login: only the file changes it.
    pub pinned: bool,
    /// Whether a login for this host stored through the API is kept, unused,
    /// while the file pins it. It applies again once the file no longer
    /// sets the host, and deleting this login deletes it.
    #[serde(default)]
    pub overrides_stored: bool,
}
