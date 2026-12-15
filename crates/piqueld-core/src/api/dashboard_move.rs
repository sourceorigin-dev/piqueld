//! Moving the dashboard to another address once accounts exist: checking
//! the move, starting it, confirming it from the new address, and rolling it
//! back to the prior one.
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
    /// The dashboard's origin now, which stays restorable after the move.
    pub prior_origin: String,
    /// The origin it moves to.
    pub origin: String,
    /// The accounts that sign in with passkeys. Passkeys belong to an
    /// address, so each needs a new one at the new address.
    pub accounts: Vec<DashboardMoveAccount>,
    /// What else follows the dashboard's address and needs changing.
    pub dependencies: Vec<DashboardMoveDependency>,
    /// Seconds the move has to be confirmed from the new address in, before
    /// piqueld moves back on its own.
    pub confirm_within_secs: i64,
    /// Seconds the prior address stays restorable once the move is confirmed.
    pub rollback_within_secs: i64,
}

/// An account a dashboard move affects, and the passkeys it has at the new
/// address.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DashboardMoveAccount {
    /// Account ID, for an enrollment link.
    pub id: String,
    /// Username.
    pub username: String,
    /// Passkeys the account added since the move started, which work at the
    /// new address; zero before it starts.
    pub passkeys: u32,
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
    /// The connected GitHub App returns to the dashboard's address after
    /// installation: change its URLs in the app's settings on GitHub.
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
                "The connected GitHub App returns to the dashboard after installation: change its homepage, callback and setup URLs in the app's settings on GitHub."
            }
        }
    }
}

/// Where a dashboard move stands.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DashboardMoveState {
    /// Waiting for an account to sign in at the new address with a passkey
    /// and confirm it. piqueld moves back on its own at `confirm_by`.
    Pending {
        /// When piqueld moves back, in Unix seconds.
        confirm_by: i64,
    },
    /// Confirmed from the new address. The prior address stays restorable
    /// until `rollback_until`.
    Confirmed {
        /// When it was confirmed, in Unix seconds.
        confirmed_at: i64,
        /// When the prior address stops being restorable, in Unix seconds.
        rollback_until: i64,
    },
}

/// A dashboard move that is pending, or confirmed and still restorable.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DashboardMove {
    /// The origin it moved from, which rolling back restores.
    pub prior_origin: String,
    /// The origin it moved to.
    pub origin: String,
    /// Where it stands.
    #[serde(flatten)]
    pub state: DashboardMoveState,
    /// When it started, in Unix seconds.
    pub staged_at: i64,
    /// The username of the account that started it; none once deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initiator: Option<String>,
    /// Every account, and the passkeys each added at the new address.
    pub accounts: Vec<DashboardMoveAccount>,
}

/// The dashboard's address and the move in progress, if any.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DashboardMoveStatus {
    /// The dashboard's origin now.
    pub public_url: String,
    /// Whether the configuration file sets the dashboard's address, so it
    /// can't move.
    pub pinned: bool,
    /// The move in progress, or confirmed and still restorable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<DashboardMove>,
}

/// A started dashboard move: piqueld restarts at the new address.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DashboardMoveStarted {
    /// What the move involves.
    pub plan: DashboardMovePlan,
    /// A one-time link that adds a passkey to the caller's account at the
    /// new address, valid for a day. Open it once piqueld restarts, then
    /// confirm the move from there.
    pub enrollment_url: String,
    /// When piqueld moves back unless confirmed, in Unix seconds.
    pub confirm_by: i64,
}

/// A rolled back dashboard move: piqueld restarts at the prior address.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DashboardMoveRollback {
    /// The origin the dashboard returns to.
    pub origin: String,
}
