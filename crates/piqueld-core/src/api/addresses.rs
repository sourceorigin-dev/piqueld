//! The addresses piqueld serves itself at: the dashboard's origin and the
//! public MCP hostname, and changing the MCP hostname once set up.
use super::SettingSource;
use crate::manifest::Hostname;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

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

/// Sets the public hostname serving the MCP endpoint.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct McpHostnameRequest {
    /// The hostname, such as `mcp.example.com`. Its DNS record must point at
    /// this server, and the gateway serve public routes.
    pub hostname: Hostname,
}

/// A change to the addresses: the addresses piqueld serves once it
/// restarts, and whether it is restarting to apply them.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct AddressesChange {
    /// The addresses once the change applies.
    pub addresses: Addresses,
    /// Whether piqueld is restarting to apply them; `false` when nothing
    /// changed.
    pub restart: bool,
}
