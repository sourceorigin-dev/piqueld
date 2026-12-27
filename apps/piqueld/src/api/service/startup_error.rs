//! Why the application service could not be built or started.

use crate::{auth::AuthError, ingress::IngressError};
use piqueld_config::InvalidOrigin;
use piqueld_docker::{DockerError, RegisterError};
use piqueld_store::StoreError;
use thiserror::Error;

/// Why the application service could not be built or started.
#[derive(Debug, Error)]
pub enum StartupError {
    /// The control-plane state could not be opened.
    #[error("failed to open control-plane state")]
    OpenStore(#[source] StoreError),
    /// The control-plane state failed.
    #[error("{0}")]
    Store(#[from] StoreError),
    /// Authentication could not be initialized.
    #[error("{0}")]
    Auth(#[from] AuthError),
    /// `auth.public_url` is not a valid origin.
    #[error("{0}")]
    PublicUrl(#[from] InvalidOrigin),
    /// The effective addresses conflict.
    #[error("{0}")]
    Addresses(#[from] piqueld_config::ConfigError),
    /// The configuration file turns off the tailnet node, and nothing else
    /// serves the dashboard at this address.
    #[error(
        "tailscale.enabled = false turns off the tailnet node, and piqueld can't confirm that anything else serves the dashboard at {0}: remove it from the configuration file until the dashboard has moved to another address, or set server.listen_mode = \"localhost\", with the address's hostname in server.allowed_hosts if your own reverse proxy serves it, even one that changes the Host header"
    )]
    DashboardNodeOff(String),
    /// Whether a tailnet node has run here is unknown.
    #[error("failed to look for the tailnet node's state")]
    NodeState(#[source] std::io::Error),
    /// The stored dashboard node has the apps node's name.
    #[error(
        "the apps node's name is taken: pin another as settings.ingress.apps_hostname or ingress.private.hostname in the configuration file"
    )]
    AppsNodeName(#[from] piqueld_core::api::AppsNodeNameConflict),
    /// Ingress could not be configured.
    #[error("{0}")]
    Ingress(#[from] IngressError),
    /// The webhook socket could not be bound.
    #[error("failed to bind the webhook socket")]
    BindWebhooks(#[source] IngressError),
    /// The Git sources could not be opened.
    #[error("{0}")]
    Sources(#[from] crate::git::SourcesError),
    /// The daemon's start could not be recorded.
    #[error("failed to record the daemon start")]
    RecordStart(#[source] StoreError),
    /// The Docker Engine client could not be configured.
    #[error("failed to configure the Docker Engine client")]
    ConfigureDocker(#[source] DockerError),
    /// The build machine could not be registered with Buildx.
    #[error("failed to register the build machine with Docker Buildx")]
    RegisterBuilder(#[source] RegisterError),
    /// The notification webhook client could not be built.
    #[error("initialize the notification webhook client")]
    NotificationClient(#[source] reqwest::Error),
    /// The update check client could not be built.
    #[error("initialize the update check client")]
    UpdateClient(#[source] reqwest::Error),
    /// The push relay client could not be built.
    #[error("initialize the push relay client")]
    PushClient(#[source] reqwest::Error),
}
