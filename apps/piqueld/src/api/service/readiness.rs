//! Whether the parts of an installation that several surfaces report on are
//! ready: piqueld's two tailnet nodes. The installation checks, first-run
//! setup and the Tailscale overview each show the [`Readiness`] decided here.
use super::ApplicationService;
use piqueld_core::api::{
    BackendState, CheckAction, CheckState, IngressStatus, SettingSource, SetupStep, SetupStepId,
    SystemCheck, SystemCheckId, TailnetStatus, TailscaleCapability, TailscaleCapabilityId,
    TailscaleProgram,
};

/// Where a part of the installation stands, what was found, and what to do
/// about it.
#[derive(Clone, Debug)]
pub(super) struct Readiness {
    /// Where it stands.
    state: CheckState,
    /// What was found, without secrets.
    message: String,
    /// What to do next, if anything.
    next_step: Option<String>,
    /// What the next step changes in piqueld.
    action: Option<CheckAction>,
}

impl Readiness {
    /// How to connect Tailscale.
    pub(super) const CONNECT_TAILSCALE: &str =
        "Connect Tailscale in Settings, or run `piquelctl tailnet connect`.";
    /// How to approve a node on a tailnet with device approval.
    const APPROVE: &str = "Approve it on the Machines page of the Tailscale admin console.";

    /// A part in `state`, needing nothing.
    fn new(state: CheckState, message: impl Into<String>) -> Self {
        Self {
            state,
            message: message.into(),
            next_step: None,
            action: None,
        }
    }

    /// Adds what to do next.
    fn next_step(mut self, step: impl Into<String>) -> Self {
        self.next_step = Some(step.into());
        self
    }

    /// Adds what the next step changes.
    fn action(mut self, action: CheckAction) -> Self {
        self.action = Some(action);
        self
    }

    /// Where it stands.
    pub(super) const fn state(&self) -> CheckState {
        self.state
    }

    /// It as the installation check `id`.
    pub(super) fn check(self, id: SystemCheckId) -> SystemCheck {
        SystemCheck {
            next_step: self.next_step,
            action: self.action,
            ..SystemCheck::new(id, self.state, self.message)
        }
    }

    /// It as the setup step `id`, which setup can't take itself.
    pub(super) fn step(self, id: SetupStepId) -> SetupStep {
        SetupStep {
            next_step: self.next_step,
            action: self.action,
            ..SetupStep::new(id, self.state, self.message)
        }
    }

    /// It as the Tailscale capability `id`.
    pub(super) fn capability(self, id: TailscaleCapabilityId) -> TailscaleCapability {
        TailscaleCapability {
            id,
            state: self.state,
            message: self.message,
            next_step: self.next_step,
        }
    }

    /// A tailnet node that can't run while `program` isn't on piqueld's
    /// `PATH`.
    pub(super) fn missing(program: TailscaleProgram) -> Self {
        Self::new(
            CheckState::Blocked,
            format!("piqueld can't find Tailscale's {program} program"),
        )
        .next_step(TailscaleProgram::INSTALL)
    }

    /// The dashboard's node in `status`: disabled while the configuration
    /// file turns it off, unconfigured while none is connected or connecting,
    /// pending while it starts or waits for a person, ready once it serves,
    /// degraded while its state can't be read, and blocked once it failed, was
    /// logged out or disconnected, or can't serve HTTPS.
    pub(super) fn dashboard_node(status: &TailnetStatus) -> Self {
        let name = (status.dns_name.as_deref()).unwrap_or("piqueld's tailnet node");
        if status.turned_off() {
            return Self::new(CheckState::Disabled, &status.message);
        }
        if !status.enabled {
            return Self::new(CheckState::Unconfigured, "No tailnet node is connected")
                .next_step(Self::CONNECT_TAILSCALE);
        }
        if let Some(url) = status.serving_url() {
            return Self::new(
                CheckState::Ready,
                format!("{name} is logged in and serves {url}"),
            );
        }
        let served = status.url.is_some();
        match &status.state {
            BackendState::Failed => match status.missing_program {
                Some(program) => Self::missing(program),
                None if status.source == SettingSource::Configured => {
                    Self::new(CheckState::Blocked, &status.message)
                        .next_step("Check [tailscale] in the configuration file and restart piqueld; its logs have details.")
                        .action(CheckAction::configure("tailscale"))
                }
                None => {
                    let hostname = (status.hostname.as_ref())
                        .map_or_else(String::new, |hostname| format!(" {hostname}"));
                    Self::new(CheckState::Blocked, &status.message).next_step(format!(
                        "Connect the node again in Settings, or with `piquelctl tailnet connect{hostname}`; piqueld's logs have details."
                    ))
                }
            },
            BackendState::NeedsLogin if status.login_url.is_some() => Self::new(
                CheckState::Pending,
                format!("{name} waits for a person to log it in to the tailnet"),
            )
            .next_step(
                "Open its login link, which `piquelctl tailnet status` prints, and approve the device.",
            ),
            BackendState::NeedsLogin if served => Self::new(
                CheckState::Blocked,
                format!("{name} is logged out of the tailnet"),
            )
            .next_step("Restart piqueld to get a new login link.")
            .action(CheckAction::Restart),
            BackendState::NeedsLogin => Self::new(
                CheckState::Pending,
                format!("{name} is logging in. If a person must do it, its login link comes next"),
            ),
            BackendState::NeedsMachineAuth => Self::new(
                CheckState::Pending,
                format!("{name} waits for a tailnet admin to approve it"),
            )
            .next_step(Self::APPROVE),
            BackendState::Running if served => Self::new(CheckState::Blocked, &status.message)
                .next_step("Enable HTTPS certificates in the tailnet's DNS settings; piqueld's logs have details."),
            BackendState::Stopped | BackendState::InUseOtherUser if served => {
                Self::new(CheckState::Blocked, &status.message)
                    .next_step("Restart piqueld to connect the node again; its logs have details.")
                    .action(CheckAction::Restart)
            }
            BackendState::Unknown(_) if served => Self::new(
                CheckState::Degraded,
                format!("piqueld can't read the state of {name}"),
            )
            .next_step("piqueld tries again every minute; its logs say why it fails."),
            _ => Self::new(CheckState::Pending, &status.message),
        }
    }

    /// The apps node in `ingress`, which piqueld can log in through `login`:
    /// disabled unless private routes are `on`, ready once it serves them,
    /// blocked once it failed, with the gateway's message when the gateway is
    /// down, and pending while it starts or waits for a person.
    fn apps_node(ingress: &IngressStatus, on: bool, login: AppsLogin) -> Self {
        let node = &ingress.private;
        if !on {
            return Self::new(
                CheckState::Disabled,
                "Private routes are off, so the apps node doesn't run",
            );
        }
        if !node.enabled {
            return Self::new(CheckState::Pending, "The apps node is starting");
        }
        if node.healthy {
            let name = node.dns_name.as_deref().unwrap_or("The apps node");
            return Self::new(CheckState::Ready, format!("{name} serves private routes"));
        }
        match BackendState::from(node.state.clone()) {
            BackendState::Failed if !ingress.gateway => {
                Self::new(CheckState::Blocked, &ingress.message)
                    .next_step("piqueld keeps retrying. Its logs say why it fails.")
            }
            BackendState::Failed => Self::new(CheckState::Blocked, &node.message).next_step(
                if login.static_key {
                    "piqueld keeps retrying, and its logs say why it fails. If Tailscale refuses the key in `[ingress.private] auth_key_file`, replace it, or remove it so a tagged OAuth client logs the node in, then restart piqueld."
                } else {
                    "piqueld keeps retrying. Its logs say why it fails."
                },
            ),
            BackendState::NeedsLogin if login.link => {
                let or_client = if login.mints {
                    ""
                } else {
                    ", or connect an OAuth client with a tag so piqueld logs it in"
                };
                Self::new(
                    CheckState::Pending,
                    "The apps node waits for a person to log it in to the tailnet",
                )
                .next_step(format!(
                    "Open its login link, which `piquelctl tailnet services status` prints, and approve the device{or_client}."
                ))
            }
            BackendState::NeedsLogin => Self::new(
                CheckState::Pending,
                if login.static_key {
                    "piqueld logs the apps node in with the key in `[ingress.private] auth_key_file`"
                } else if login.mints {
                    "piqueld logs the apps node in with a key the OAuth client mints"
                } else {
                    "The apps node is logging in. If a person must do it, its login link comes next"
                },
            ),
            BackendState::NeedsMachineAuth => Self::new(
                CheckState::Pending,
                "The apps node waits for a tailnet admin to approve it",
            )
            .next_step(Self::APPROVE),
            _ if node.message.is_empty() => {
                Self::new(CheckState::Pending, "The apps node is starting")
            }
            _ => Self::new(CheckState::Pending, &node.message),
        }
    }
}

impl ApplicationService {
    /// Whether the apps node in `ingress` serves private routes.
    pub(super) fn apps_node(&self, ingress: &IngressStatus) -> Readiness {
        let on = self.store.settings().ingress.private;
        let login = AppsLogin {
            link: self.apps_login_url().is_some(),
            static_key: (self.configuration.as_ref())
                .is_some_and(|config| config.daemon.ingress.private.auth_key.is_some()),
            mints: (self.ingress.as_ref()).is_some_and(|ingress| ingress.mints_apps_login()),
        };
        Readiness::apps_node(ingress, on, login)
    }
}

/// How piqueld can log a new apps node in.
#[derive(Clone, Copy, Default)]
struct AppsLogin {
    /// Through its login link, which a person opens.
    link: bool,
    /// With the key `[ingress.private] auth_key_file` sets.
    static_key: bool,
    /// With a key a healthy, tagged OAuth client mints.
    mints: bool,
}

#[cfg(test)]
mod tests {
    use super::{BackendState as Node, CheckState::*, *};
    use piqueld_core::api::{PrivateIngressStatus, TailnetHostname};

    #[test]
    fn a_dashboard_node_waiting_for_a_person_is_pending() {
        for (state, link, served, expected, next) in [
            (Node::Starting, false, false, Pending, ""),
            (Node::Running, false, false, Pending, ""),
            (Node::NeedsLogin, false, false, Pending, ""),
            (Node::NeedsLogin, true, false, Pending, "login link"),
            (Node::NeedsLogin, false, true, Blocked, "Restart"),
            (Node::NeedsMachineAuth, false, false, Pending, "Approve"),
            (Node::Running, false, true, Blocked, "certificates"),
            (Node::Stopped, false, true, Blocked, "Restart"),
            (
                Node::Unknown("Unknown".into()),
                false,
                true,
                Degraded,
                "logs",
            ),
            (Node::Failed, false, false, Blocked, "connect home`"),
        ] {
            let status = TailnetStatus {
                enabled: true,
                source: SettingSource::Changed,
                hostname: Some(TailnetHostname::parse("home").expect("a name")),
                state,
                login_url: link.then(|| "https://login.example.com".into()),
                url: served.then(|| "https://piqueld.tail.ts.net".into()),
                ..TailnetStatus::default()
            };
            let node = Readiness::dashboard_node(&status);
            assert_eq!(node.state, expected, "{status:?}");
            let step = node.next_step.unwrap_or_default();
            assert_eq!(step.is_empty(), next.is_empty(), "{status:?}: {step}");
            assert!(step.contains(next), "{status:?}: {step}");
        }
    }

    #[test]
    fn only_a_failed_apps_node_is_blocked() {
        for (state, gateway, link, mints, expected, message) in [
            ("", true, false, false, Pending, "node down"),
            ("NeedsLogin", true, false, false, Pending, "login link"),
            ("NeedsLogin", true, true, false, Pending, "a person"),
            ("NeedsLogin", true, false, true, Pending, "mints"),
            ("NeedsLogin", true, true, true, Pending, "a person"),
            ("NeedsMachineAuth", true, false, false, Pending, "admin"),
            ("Failed", true, false, false, Blocked, "node down"),
            ("Failed", false, false, false, Blocked, "ports taken"),
        ] {
            let ingress = IngressStatus {
                gateway,
                message: "ports taken".into(),
                private: PrivateIngressStatus {
                    enabled: true,
                    state: state.into(),
                    message: "node down".into(),
                    ..PrivateIngressStatus::default()
                },
                ..IngressStatus::default()
            };
            let login = AppsLogin {
                link,
                mints,
                ..AppsLogin::default()
            };
            let node = Readiness::apps_node(&ingress, true, login);
            assert_eq!(node.state, expected, "{state}");
            assert!(node.message.contains(message), "{}", node.message);
            assert!(expected != Blocked || node.next_step.is_some());
        }
    }
}
