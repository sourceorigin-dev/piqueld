//! Moving the dashboard to another address once accounts exist.
use crate::manifest::Hostname;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// An address the dashboard can move to. None of them is public: each is
/// served only on this host, the tailnet, or through the private gateway.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DashboardAddress {
    /// The loopback HTTP listener's origin, `http://localhost:<server.port>`.
    /// Refused while `server.listen_mode` is `off`.
    Localhost,
    /// piqueld's running tailnet node's HTTPS address.
    Tailnet,
    /// A hostname of your own, served over HTTPS to the tailnet through the
    /// private gateway. Needs private routes, a signed-in apps node and a
    /// DNS provider for the hostname's zone.
    Custom {
        /// The hostname, such as `piqueld.example.com`.
        hostname: Hostname,
    },
}

/// Moves, or checks moving, the dashboard to `address`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DashboardMoveRequest {
    /// Where the dashboard moves.
    pub address: DashboardAddress,
}

/// What moving the dashboard to a new address involves.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DashboardMovePlan {
    /// The dashboard's origin now.
    pub from: String,
    /// The origin it moves to.
    pub to: String,
    /// The usernames of every account. Passkeys belong to an address, so
    /// each account needs a new one at the new address.
    pub accounts: Vec<String>,
    /// What else follows the dashboard's address and needs changing.
    pub dependencies: Vec<DashboardMoveDependency>,
}

/// Something that follows the dashboard's address and needs changing when it
/// moves.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DashboardMoveDependency {
    /// Browser sessions and `piquelctl` profiles use the old address: sign
    /// in again at the new one. API tokens and agents keep working.
    Sessions,
    /// No public MCP hostname is set, so agents connect at the dashboard's
    /// address: reconnect them at the new one.
    McpAtDashboard,
    /// The GitHub App may still point to the old dashboard address.
    GithubApp,
}

impl DashboardMoveDependency {
    /// What to do about it, as a sentence for the CLI and the dashboard.
    #[must_use]
    pub const fn advice(self) -> &'static str {
        match self {
            Self::Sessions => {
                "Browser sessions and piquelctl profiles use the old address: sign in again at the new one. API tokens and agents keep working."
            }
            Self::McpAtDashboard => {
                "Agents reach the MCP endpoint at the dashboard's address: reconnect them at the new one."
            }
            Self::GithubApp => {
                "In the GitHub App's settings, update any homepage, callback or setup URL that points to the old dashboard address."
            }
        }
    }
}

/// A dashboard move: piqueld restarts at the new address.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DashboardMoveStarted {
    /// What the move involves.
    pub plan: DashboardMovePlan,
    /// A one-time link that adds a passkey to the caller's account at the
    /// new address, valid for a day. Open it once piqueld restarts.
    pub enrollment_url: String,
}

/// A dashboard move no administrator has finished yet by signing in with a
/// passkey at the new address. The host operator can roll it back.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct PendingDashboardMove {
    /// The origin the dashboard had, which a rollback restores.
    pub from: String,
    /// The origin it moved to, where an administrator must sign in.
    pub to: String,
    /// When it moved, in Unix milliseconds.
    pub started_at_ms: i64,
}

/// A dashboard move the host operator rolled back.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DashboardRollback {
    /// The origin the abandoned move went to.
    pub from: String,
    /// The origin restored as the dashboard's saved address.
    pub to: String,
    /// Whether piqueld is restarting there; `false` while the configuration
    /// file sets the dashboard's address, which it keeps.
    pub restart: bool,
}
