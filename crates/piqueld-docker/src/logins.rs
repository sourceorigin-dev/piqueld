//! The registry logins application image pulls send, by registry host, which
//! the API replaces while the daemon runs.
use base64::Engine as _;
use piqueld_core::api::RegistryHost;
use piqueld_core::{ImageReference, RegistryLogin};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The logins in use, by registry host: the configuration file's, then the
/// stored ones it doesn't pin. Clones share them. Each pull, and each Swarm
/// service created or updated, reads the login of its image's registry as it
/// starts. Builds never read them.
#[derive(Clone, Debug, Default)]
pub struct RegistryLogins(Arc<parking_lot::RwLock<BTreeMap<RegistryHost, RegistryLogin>>>);

impl RegistryLogins {
    /// Replaces the logins in use with `logins`.
    pub fn replace(&self, logins: impl IntoIterator<Item = (RegistryHost, RegistryLogin)>) {
        *self.0.write() = logins.into_iter().collect();
    }

    /// The login of the registry `reference` pulls from, if any.
    pub(crate) fn of(&self, reference: &str) -> Option<RegistryLogin> {
        let host = ImageReference::parse(reference).ok()?.registry();
        self.0.read().get(&host).cloned()
    }

    /// The login of the registry `reference` pulls from, as an
    /// `X-Registry-Auth` header value: [`auth_config`] in URL-safe base64,
    /// as the Engine reads it.
    pub(crate) fn header(&self, reference: &str) -> Option<String> {
        let host = ImageReference::parse(reference).ok()?.registry();
        let json = auth_config(&host, &self.of(reference)?).to_string();
        Some(base64::engine::general_purpose::URL_SAFE.encode(json))
    }
}

/// `login` to `host` as the Engine's auth configuration JSON, which
/// `X-Registry-Auth` and `/auth` take.
pub(crate) fn auth_config(host: &RegistryHost, login: &RegistryLogin) -> serde_json::Value {
    serde_json::json!({
        "username": login.username.as_str(),
        "password": login.password.expose(),
        "serveraddress": host.server_address(),
    })
}
