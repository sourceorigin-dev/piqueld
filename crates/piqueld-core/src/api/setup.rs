//! First-run onboarding requests and responses: starting a setup session,
//! inspecting onboarding state, and choosing the dashboard's and the MCP
//! endpoint's addresses.
use super::{Addresses, DnsProviders, TailnetStatus};
use crate::manifest::Hostname;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Redeems the first-account setup secret to start a short-lived setup
/// session on this origin.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetupSessionRequest {
    /// The one-time secret from `piquelctl setup`'s `#invite=` link.
    pub secret: String,
}

/// Everything onboarding shows before the first account exists.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SetupStatus {
    /// The dashboard's and the MCP endpoint's addresses.
    pub addresses: Addresses,
    /// The origin piqueld's loopback HTTP listener serves, such as
    /// `http://localhost:7845`; none while `server.listen_mode` is `off`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub localhost: Option<String>,
    /// Status of piqueld's tailnet node, including its login URL while waiting.
    pub tailnet: TailnetStatus,
    /// Stored DNS provider accounts, and whether the configuration file pins
    /// its own instead.
    pub dns_providers: DnsProviders,
    /// Public and private traffic, including a pending apps node login.
    #[serde(default)]
    pub routes: SetupRoutes,
}

/// A route switch and whether setup can change it.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SetupRouteSwitch {
    /// Whether the switch is on.
    pub enabled: bool,
    /// Whether the configuration file controls the switch.
    pub pinned: bool,
}

/// Route settings and apps node status during first-run setup. Public and
/// private traffic are independent.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SetupRoutes {
    /// Public traffic, `ingress.public`.
    pub public: SetupRouteSwitch,
    /// How public routes arrive now.
    #[serde(default)]
    pub mode: super::PublicTraffic,
    /// Private traffic through the apps node, `ingress.private`.
    pub private: SetupRouteSwitch,
    /// The selected or saved Cloudflare connector.
    pub cloudflare: Option<super::TunnelStatus>,
    /// Diagnostic or next step from the private listener while it is unavailable.
    pub private_message: Option<String>,
    /// Whether the apps node can serve private routes.
    pub private_ready: bool,
    /// Tailnet addresses for manual DNS records.
    #[serde(default)]
    pub private_addresses: Vec<String>,
    /// Pending Tailscale login for the apps node.
    pub login_url: Option<String>,
}

/// A single route change during setup. Turning public traffic on names how
/// it arrives, which must be the selected one.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SetupRouteChange {
    /// Turn public traffic on, on ports 80 and 443 of the host.
    Ports,
    /// Turn public traffic on, through the selected Cloudflare Tunnel.
    Tunnel,
    /// Turn public traffic off. Private traffic is unchanged.
    Off,
    /// Turn private traffic on or off, whatever public traffic does.
    Private {
        /// Start the apps node when true.
        enabled: bool,
    },
}

/// Which address the dashboard should be reached from.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SetupAddress {
    /// Keep the dashboard's current address; no restart is needed.
    Current,
    /// Serve the dashboard at piqueld's running tailnet node's HTTPS address
    /// and restart to apply it.
    Tailnet,
    /// Reset a stored dashboard address back to the loopback HTTP
    /// listener's origin, `http://localhost:<server.port>`, and restart to
    /// apply it. Refused while `server.listen_mode` is `off`.
    Localhost,
    /// Serve the dashboard over HTTPS through the private gateway.
    Custom {
        /// Exact hostname in a zone managed by a DNS provider.
        hostname: Hostname,
    },
}

/// Selects the dashboard's address, and the MCP hostname, during
/// onboarding.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetupAddressRequest {
    /// The chosen dashboard address.
    pub address: SetupAddress,
    /// The public hostname to serve the MCP endpoint on; none serves it only
    /// at the dashboard's address. Refused when the configuration file sets
    /// a different one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_hostname: Option<Hostname>,
}

/// Result of choosing the addresses during onboarding.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SetupAddressResult {
    /// The chosen dashboard origin.
    pub url: String,
    /// Whether piqueld is restarting to apply the new addresses.
    pub restart: bool,
    /// Fresh onboarding link on the new origin when `restart` is `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub onboarding_url: Option<String>,
}
