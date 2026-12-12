//! First-run onboarding requests and responses: starting a setup session,
//! inspecting onboarding state, and choosing the dashboard's and the MCP
//! endpoint's addresses.
use super::{DnsProviders, SettingSource, TailnetStatus};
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

/// The addresses piqueld serves itself at, and where each comes from. A
/// change applies when piqueld restarts.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct Addresses {
    /// The dashboard's origin (`auth.public_url`).
    pub public_url: String,
    /// Where it comes from. The configuration file sets it directly, through
    /// `ingress.private.dashboard_hostname`, or through `[tailscale]`.
    pub public_url_source: SettingSource,
    /// The public hostname serving the MCP endpoint
    /// (`ingress.mcp_hostname`), which agents on the internet, such as
    /// claude.ai, connect to; none when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_hostname: Option<Hostname>,
    /// Where it comes from.
    pub mcp_hostname_source: SettingSource,
}

impl Addresses {
    /// Whether the configuration file sets the dashboard's address.
    #[must_use]
    pub const fn public_url_pinned(&self) -> bool {
        matches!(self.public_url_source, SettingSource::Configured)
    }

    /// Whether the configuration file sets the MCP hostname.
    #[must_use]
    pub const fn mcp_hostname_pinned(&self) -> bool {
        matches!(self.mcp_hostname_source, SettingSource::Configured)
    }
}

/// Everything onboarding shows before the first account exists.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SetupStatus {
    /// The dashboard's and the MCP endpoint's addresses.
    pub addresses: Addresses,
    /// Status of piqueld's tailnet node, including its login URL while waiting.
    pub tailnet: TailnetStatus,
    /// Stored DNS provider accounts, and whether the configuration file pins
    /// its own instead.
    pub dns_providers: DnsProviders,
}

/// Which address the dashboard should be reached from.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SetupAddress {
    /// Keep the dashboard's current address; no restart is needed.
    Current,
    /// Serve the dashboard at piqueld's running tailnet node's HTTPS address
    /// and restart to apply it.
    Tailnet,
    /// Reset a stored dashboard address back to `http://localhost:7845` and
    /// restart to apply it.
    Localhost,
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
