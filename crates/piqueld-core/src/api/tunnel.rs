//! Managing a locally configured Cloudflare Tunnel for all public routes.
use super::{CloudflareAccount, SetupRouteSwitch, TunnelOwner};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The accounts a Cloudflare DNS provider can see.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TunnelAccounts {
    /// Each account owning a visible zone, once.
    pub accounts: Vec<CloudflareAccount>,
}

/// The connector and current public traffic mode.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TunnelState {
    /// Whether public traffic, `ingress.public`, is on, and whether the
    /// configuration file pins it.
    pub public: SetupRouteSwitch,
    /// How public routes arrive now.
    pub mode: super::PublicTraffic,
    /// The saved or configured connector, if any.
    pub tunnel: Option<TunnelStatus>,
    /// The saved connector the configuration file's overrides, if any. It is
    /// unused and can only be forgotten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overridden: Option<TunnelStatus>,
    /// Whether the configuration file turns every tunnel off, with
    /// `[ingress.tunnel] enabled = false`. A saved one stays saved. While it is
    /// selected, public routes aren't served and the host's ports stay closed.
    #[serde(default)]
    pub off: bool,
}

/// Where the connector gets its credentials.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TunnelSource {
    /// Pinned by the configuration file.
    Configured,
    /// Encrypted in the daemon's store.
    Stored,
    /// Discarded during secret key recovery.
    Missing,
}

/// A connector, without its secret.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TunnelStatus {
    /// Tunnel ID as shown in Cloudflare.
    pub id: String,
    /// The account used to create it. Absent for imports and file credentials.
    pub owner: Option<TunnelOwner>,
    /// Source of the tunnel credentials.
    pub source: TunnelSource,
    /// Use the tunnel instead of host ports while public traffic is on.
    pub selected: bool,
    /// The connector has reached Cloudflare.
    pub connected: bool,
    /// The latest connection diagnostic.
    pub message: String,
}

/// A change to the public transport. Changes to a saved tunnel name its ID.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TunnelChange {
    /// Create a new locally managed tunnel, select it and turn public
    /// traffic on.
    Create {
        /// DNS provider, Cloudflare account and tunnel name.
        owner: TunnelOwner,
    },
    /// Connect a locally managed tunnel created elsewhere.
    Import {
        /// Contents of the credentials JSON file. Never returned.
        credentials: String,
    },
    /// Use the saved tunnel for public routes, and turn public traffic on.
    Connect {
        /// The saved tunnel ID.
        id: String,
    },
    /// Publish host ports 80 and 443, turning public traffic on, and keep
    /// the tunnel for later.
    Ports {
        /// The tunnel to stop using.
        id: String,
    },
    /// Remove the saved credentials from piqueld, leaving Cloudflare
    /// unchanged. The only change allowed while the configuration file sets
    /// the tunnel, whose connector keeps running.
    Forget {
        /// The ID of the disconnected or overridden tunnel.
        id: String,
    },
    /// Delete a disconnected tunnel piqueld created, including at Cloudflare.
    Delete {
        /// The tunnel ID confirmed for deletion.
        id: String,
    },
}

impl TunnelChange {
    /// Whether it puts a tunnel in use, which the configuration file's
    /// `[ingress.tunnel] enabled = false` refuses.
    #[must_use]
    pub const fn starts_tunnel(&self) -> bool {
        matches!(
            self,
            Self::Create { .. } | Self::Import { .. } | Self::Connect { .. }
        )
    }
}
