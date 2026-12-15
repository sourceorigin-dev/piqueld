//! First-run onboarding requests and responses: starting a setup session,
//! inspecting onboarding state, choosing the dashboard's and the MCP
//! endpoint's addresses, and the steps that remain to reach a dashboard
//! address.
use super::{Addresses, CheckAction, CheckState, DnsProviders, TailnetHostname, TailnetStatus};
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

/// The dashboard address first-run setup works toward.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SetupGoal {
    /// piqueld's loopback HTTP listener, `http://localhost:<server.port>`.
    Localhost,
    /// piqueld's own tailnet node's HTTPS address.
    Tailscale {
        /// The name to connect a new node as, which becomes
        /// `<hostname>.<tailnet>.ts.net`; `piqueld` when none. A node
        /// already connected keeps its name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hostname: Option<TailnetHostname>,
    },
    /// A hostname in a DNS provider's zone, served over HTTPS on the
    /// tailnet by the private gateway.
    Domain {
        /// The dashboard's hostname, such as `dashboard.example.com`.
        hostname: Hostname,
    },
}

impl SetupGoal {
    /// The address setup chooses to reach the goal.
    #[must_use]
    pub fn address(&self) -> SetupAddress {
        match self {
            Self::Localhost => SetupAddress::Localhost,
            Self::Tailscale { .. } => SetupAddress::Tailnet,
            Self::Domain { hostname } => SetupAddress::Custom {
                hostname: hostname.clone(),
            },
        }
    }
}

/// Asks for the steps that remain to reach a dashboard address.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetupPlanRequest {
    /// The address to reach. Without one, piqueld infers it from where the
    /// dashboard is: localhost, a dashboard hostname, or the tailnet node.
    /// An address the dashboard isn't at yet must be named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<SetupGoal>,
}

/// Identifies a setup step. A new step adds its own variant.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SetupStepId {
    /// piqueld's tailnet node is logged in and serves HTTPS.
    TailnetNode,
    /// A DNS provider manages the dashboard hostname's zone.
    DnsZone,
    /// Private routes are on and the apps node is logged in.
    PrivateRoutes,
    /// The dashboard's address is the goal's.
    Address,
    /// A browser can reach the dashboard's address.
    Access,
    /// Someone registers the first account's passkey at the dashboard's
    /// address.
    Account,
    /// A step a newer daemon added, which this client can't name.
    #[serde(other)]
    Other,
}

impl SetupStepId {
    /// Display name, e.g. `Tailnet node`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::TailnetNode => "Tailnet node",
            Self::DnsZone => "DNS zone",
            Self::PrivateRoutes => "Private routes",
            Self::Address => "Dashboard address",
            Self::Access => "Browser access",
            Self::Account => "First account",
            Self::Other => "Other step",
        }
    }
}

/// One step toward a [`SetupGoal`], derived from piqueld's effective state.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SetupStep {
    /// Which step.
    pub id: SetupStepId,
    /// Where it stands: `ready` once done, `pending` while piqueld or a
    /// person is on it, and `blocked` until the operator acts.
    pub state: CheckState,
    /// What was found, without secrets.
    pub message: String,
    /// What to do next; absent when nothing is needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
    /// What the next step changes outside setup, such as a setting the
    /// configuration file pins; absent when setup can take it itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<CheckAction>,
    /// Whether `POST /api/v1/setup/advance` takes the step when it is the
    /// plan's next step.
    #[serde(default)]
    pub automatic: bool,
    /// A page where a person approves the step, such as a Tailscale login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl SetupStep {
    /// A step in `state`, needing nothing.
    #[must_use]
    pub fn new(id: SetupStepId, state: CheckState, message: impl Into<String>) -> Self {
        Self {
            id,
            state,
            message: message.into(),
            next_step: None,
            action: None,
            automatic: false,
            url: None,
        }
    }

    /// A step setup takes itself, as `next_step` describes.
    #[must_use]
    pub fn automatic(id: SetupStepId, message: impl Into<String>, next_step: &str) -> Self {
        Self {
            automatic: true,
            ..Self::new(id, CheckState::Pending, message).next_step(next_step)
        }
    }

    /// Adds what to do next.
    #[must_use]
    pub fn next_step(mut self, step: impl Into<String>) -> Self {
        self.next_step = Some(step.into());
        self
    }

    /// Adds what the next step changes.
    #[must_use]
    pub fn action(mut self, action: CheckAction) -> Self {
        self.action = Some(action);
        self
    }

    /// Adds the page where a person approves the step.
    #[must_use]
    pub fn url(mut self, url: Option<String>) -> Self {
        self.url = url;
        self
    }

    /// Whether the step is done.
    #[must_use]
    pub fn ready(&self) -> bool {
        self.state == CheckState::Ready
    }
}

/// The steps that remain to reach a dashboard address, derived from
/// piqueld's effective state rather than stored progress.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SetupPlan {
    /// The address setup works toward; none when the configuration file
    /// sets an address no goal names, which setup keeps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<SetupGoal>,
    /// The dashboard's current address.
    pub url: String,
    /// Every step, in order, done ones included.
    pub steps: Vec<SetupStep>,
    /// Whether piqueld is restarting to apply a new address.
    pub restarting: bool,
}

impl SetupPlan {
    /// The step to work on: the first blocked one only a person or the
    /// configuration file can take, else the first blocked one, else the
    /// first not done yet.
    #[must_use]
    pub fn next(&self) -> Option<&SetupStep> {
        let blocked = |step: &&SetupStep| step.state == CheckState::Blocked;
        self.steps
            .iter()
            .filter(blocked)
            .find(|step| !step.automatic)
            .or_else(|| self.steps.iter().find(blocked))
            .or_else(|| self.steps.iter().find(|step| !step.ready()))
    }

    /// What to do about the [`next`](Self::next) step.
    #[must_use]
    pub fn action(&self) -> SetupAction {
        match self.next() {
            _ if self.restarting => SetupAction::Restart,
            None => SetupAction::Account,
            Some(step) if step.id == SetupStepId::Account => SetupAction::Account,
            Some(step) if step.automatic => SetupAction::Advance { step: step.id },
            Some(step) if step.state == CheckState::Blocked => {
                SetupAction::Blocked { step: step.id }
            }
            Some(step) => SetupAction::Wait { step: step.id },
        }
    }
}

/// What to do about a [`SetupPlan`]'s next step.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SetupAction {
    /// Take `step` with `POST /api/v1/setup/advance`.
    Advance {
        /// The step setup takes.
        step: SetupStepId,
    },
    /// Wait while a person approves `step` at its `url`, or piqueld finishes
    /// it.
    Wait {
        /// The step waited on.
        step: SetupStepId,
    },
    /// Wait while piqueld restarts to apply a new address.
    Restart,
    /// Only the operator or the configuration file can take `step`, as its
    /// `next_step` says.
    Blocked {
        /// The step that blocks setup.
        step: SetupStepId,
    },
    /// Only the first account remains: a person opens the setup link and
    /// registers its passkey.
    Account,
}

/// The result of taking the next setup step.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SetupAdvance {
    /// The step piqueld took; none when the next one isn't automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<SetupStepId>,
    /// The steps afterwards.
    pub plan: SetupPlan,
}
