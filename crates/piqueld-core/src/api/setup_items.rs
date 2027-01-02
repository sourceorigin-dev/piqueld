//! The items of the dashboard's setup checklist, and which of them an
//! account hides from its own.
use super::SystemCheckId;
use crate::names::string_enum;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

string_enum! {
    #[serde]
    /// An optional feature the setup checklist follows, which one
    /// installation check reports: [`SetupItem::of`] finds it.
    pub enum SetupItem {
        /// Public or private traffic through the gateway.
        Traffic => "traffic",
        /// A DNS provider.
        Dns => "dns",
        /// The ACME account certificates are ordered with.
        Certificates => "certificates",
        /// The GitHub App.
        GithubApp => "github_app",
        /// The hostname GitHub delivers pushes to.
        WebhookHostname => "webhook_hostname",
        /// The build machine.
        Builder => "builder",
        /// The telemetry collector.
        Telemetry => "telemetry",
    }
}

impl SetupItem {
    /// The item check `id` reports, if it is one.
    #[must_use]
    pub const fn of(id: SystemCheckId) -> Option<Self> {
        match id {
            SystemCheckId::Ingress => Some(Self::Traffic),
            SystemCheckId::Dns => Some(Self::Dns),
            SystemCheckId::Certificates => Some(Self::Certificates),
            SystemCheckId::GithubApp => Some(Self::GithubApp),
            SystemCheckId::WebhookHostname => Some(Self::WebhookHostname),
            SystemCheckId::Builder => Some(Self::Builder),
            SystemCheckId::Telemetry => Some(Self::Telemetry),
            SystemCheckId::PublicUrl
            | SystemCheckId::Docker
            | SystemCheckId::IngressPorts
            | SystemCheckId::SecretKey
            | SystemCheckId::RuntimeDirectory
            | SystemCheckId::Tailnet
            | SystemCheckId::Mcp
            | SystemCheckId::Backups
            | SystemCheckId::PushRelay
            | SystemCheckId::Heartbeat
            | SystemCheckId::Other => None,
        }
    }

    /// Its title, such as `GitHub App`.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Traffic => "Route traffic",
            Self::Dns => "DNS provider",
            Self::Certificates => "Certificates",
            Self::GithubApp => "GitHub App",
            Self::WebhookHostname => "Webhook hostname",
            Self::Builder => "Build machine",
            Self::Telemetry => "Telemetry export",
        }
    }
}

/// The setup items the signed-in account hides from its own checklist. An
/// item whose check fails shows anyway.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct HiddenSetupItems {
    /// The hidden items.
    pub items: Vec<SetupItem>,
}
