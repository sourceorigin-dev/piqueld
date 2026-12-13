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
    /// Whether the gateway is enabled and whether the configuration file fixes that setting.
    pub gateway: SetupRouteSwitch,
    /// The saved or configured connector, if any.
    pub tunnel: Option<TunnelStatus>,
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
    /// Use the tunnel instead of host ports when the gateway runs.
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
    /// Create a new locally managed tunnel and enable it.
    Create {
        /// DNS provider, Cloudflare account and tunnel name.
        owner: TunnelOwner,
    },
    /// Connect a locally managed tunnel created elsewhere.
    Import {
        /// Contents of the credentials JSON file. Never returned.
        credentials: String,
    },
    /// Use the saved tunnel for public routes.
    Connect {
        /// The saved tunnel ID.
        id: String,
    },
    /// Publish host ports 80 and 443 and keep the tunnel for later.
    Ports {
        /// The tunnel to stop using.
        id: String,
    },
    /// Remove local credentials, leaving Cloudflare unchanged.
    Forget {
        /// The disconnected tunnel ID.
        id: String,
    },
    /// Delete a disconnected tunnel piqueld created, including at Cloudflare.
    Delete {
        /// The tunnel ID confirmed for deletion.
        id: String,
    },
}
