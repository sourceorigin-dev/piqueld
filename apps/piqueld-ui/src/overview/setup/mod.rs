//! The Overview's setup checklist: the optional features the installation
//! checks report as not set up, or set up but not working, each with where
//! to set it up or repair it.
use piqueld_client::system::{CheckState, SystemCheck, SystemCheckId, SystemChecks};
use std::collections::BTreeSet;

/// Where a goal is set up.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SetupPlace {
    /// A dashboard address.
    Dashboard(&'static str),
    /// A page of the user guide, such as `applications/build-machine`, for
    /// a feature only the configuration file sets up.
    Guide(&'static str),
}

/// Declares [`SetupGoal`] with, for each goal, the check reporting it, its
/// title, its key in stored preferences and where it is set up.
macro_rules! setup_goals {
    ($($goal:ident => $check:ident, $title:literal, $key:literal, $place:expr;)+) => {
        /// An optional feature the checklist follows, reported by one
        /// installation check.
        #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
        pub enum SetupGoal {
            $(#[doc = $title] $goal,)+
        }

        impl SetupGoal {
            /// The goal check `id` reports, if it is one.
            #[must_use]
            pub const fn of(id: SystemCheckId) -> Option<Self> {
                match id {
                    $(SystemCheckId::$check => Some(Self::$goal),)+
                    _ => None,
                }
            }

            /// Its title, such as `GitHub App`.
            #[must_use]
            pub const fn title(self) -> &'static str {
                match self {
                    $(Self::$goal => $title,)+
                }
            }

            /// Its name in stored preferences, such as `github-app`.
            #[must_use]
            pub const fn key(self) -> &'static str {
                match self {
                    $(Self::$goal => $key,)+
                }
            }

            /// The goal named `key`, as [`Self::key`] gives it.
            #[must_use]
            pub fn parse(key: &str) -> Option<Self> {
                match key {
                    $($key => Some(Self::$goal),)+
                    _ => None,
                }
            }

            /// Where it is set up.
            #[must_use]
            pub const fn place(self) -> SetupPlace {
                match self {
                    $(Self::$goal => $place,)+
                }
            }
        }
    };
}

/// The Settings tab holding the ingress switches, addresses and certificate
/// authority.
const NETWORKING_TAB: &str = "/dashboard/settings?tab=networking";
/// The Settings tab holding GitHub and the DNS providers.
const CONNECTIONS_TAB: &str = "/dashboard/settings?tab=connections";
/// Where traffic, addresses and certificates are set up.
const NETWORKING: SetupPlace = SetupPlace::Dashboard(NETWORKING_TAB);
/// Where GitHub and the DNS providers are set up.
const CONNECTIONS: SetupPlace = SetupPlace::Dashboard(CONNECTIONS_TAB);

setup_goals! {
    Traffic => Ingress, "Route traffic", "traffic", NETWORKING;
    Dns => Dns, "DNS provider", "dns", CONNECTIONS;
    Certificates => Certificates, "Certificates", "certificates", NETWORKING;
    GithubApp => GithubApp, "GitHub App", "github-app", CONNECTIONS;
    WebhookHostname => WebhookHostname, "Webhook hostname", "webhook-hostname", NETWORKING;
    Builder => Builder, "Build machine", "builder", SetupPlace::Guide("applications/build-machine");
    Telemetry => Telemetry, "Telemetry export", "telemetry", SetupPlace::Guide("operations/telemetry");
}

impl SetupGoal {
    /// Where it is repaired: the page showing what failed, or where it is
    /// set up.
    #[must_use]
    pub const fn repair(self) -> &'static str {
        match self {
            Self::Builder => "/dashboard/builds",
            Self::Traffic | Self::Certificates | Self::Telemetry => "/dashboard/system",
            Self::Dns | Self::GithubApp => CONNECTIONS_TAB,
            Self::WebhookHostname => NETWORKING_TAB,
        }
    }

    /// The goals `keys` names, as [`Self::list`] writes them; unknown
    /// names are left out.
    #[must_use]
    pub fn parse_list(keys: &str) -> BTreeSet<Self> {
        keys.split(',').filter_map(Self::parse).collect()
    }

    /// `goals` as one stored value, which [`Self::parse_list`] reads.
    #[must_use]
    pub fn list(goals: &BTreeSet<Self>) -> String {
        goals
            .iter()
            .map(|goal| goal.key())
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// A goal the checklist shows, with its check's verdict.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SetupItem {
    /// The goal.
    pub goal: SetupGoal,
    /// Its check.
    pub check: SystemCheck,
}

/// What the checklist shows from one run of the installation checks.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SetupChecklist {
    /// Goals never set up and not dismissed, which the account may dismiss.
    pub to_set_up: Vec<SetupItem>,
    /// Goals set up but degraded or blocked, which can't be dismissed: they
    /// are incidents, not setup.
    pub to_repair: Vec<SetupItem>,
    /// Goals set up and working, or on their way, such as a GitHub App
    /// waiting for its first push since the daemon started.
    pub done: usize,
}

impl SetupChecklist {
    /// The checklist of `checks`, leaving out goals in `dismissed` while
    /// they are not set up, and goals turned off on purpose.
    #[must_use]
    pub fn new(checks: &SystemChecks, dismissed: &BTreeSet<SetupGoal>) -> Self {
        let mut list = Self::default();
        for check in checks.all() {
            let (Some(goal), Some(state)) = (SetupGoal::of(check.id), check.state) else {
                continue;
            };
            let item = SetupItem {
                goal,
                check: check.clone(),
            };
            match state {
                CheckState::Ready | CheckState::Pending => list.done += 1,
                CheckState::Unconfigured if !dismissed.contains(&goal) => {
                    list.to_set_up.push(item);
                }
                CheckState::Unconfigured | CheckState::Disabled => {}
                CheckState::Degraded | CheckState::Blocked => {
                    list.to_repair.push(item);
                }
            }
        }
        list
    }

    /// Whether nothing is left to show.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.to_set_up.is_empty() && self.to_repair.is_empty()
    }

    /// Goals that apply: set up, or left to set up or repair.
    #[must_use]
    pub fn total(&self) -> usize {
        self.done + self.to_set_up.len() + self.to_repair.len()
    }
}

#[cfg(test)]
mod tests;
