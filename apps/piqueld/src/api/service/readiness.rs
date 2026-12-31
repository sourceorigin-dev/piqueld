//! Whether the parts of an installation that several surfaces report on are
//! ready: piqueld's two tailnet nodes, its gateway and its DNS providers. The
//! installation checks, first-run setup and the Tailscale overview each show
//! the [`Readiness`] decided here.
use super::{ApplicationError, ApplicationService};
use crate::{
    ingress::{GatewayHealth, Ingress},
    tailnet::Node,
};
use piqueld_config::dns::ZoneError;
use piqueld_core::ErrorChain as _;
use piqueld_core::api::{
    BackendState, CheckAction, CheckState, DnsProviderStatus, DnsStatus, IngressStatus,
    PublicIngressStatus, SettingSource, SetupStep, SetupStepId, SystemCheck, SystemCheckId,
    TailnetStatus, TailscaleCapability, TailscaleCapabilityId, TailscaleProgram,
};
use piqueld_core::manifest::Hostname;
use piqueld_core::settings::{INGRESS_PRIVATE, INGRESS_PUBLIC};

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

    /// The gateway or a listener of it that fails because of `cause`.
    fn failing(cause: impl Into<String>) -> Self {
        Self::new(CheckState::Degraded, cause).next_step(
            "The ingress status on the Daemon status page and the daemon logs have details.",
        )
    }

    /// `node`, the dashboard's, with where it stands, and why while it isn't
    /// ready, followed by what else is wrong with it.
    pub(super) fn of_tailnet(mut node: TailnetStatus) -> TailnetStatus {
        let Self { state, message, .. } = Self::dashboard_node(&node);
        node.readiness = Some(state);
        if state != CheckState::Ready && message != node.message {
            let problem = Node::state_problem(&node.state);
            let others = node.message.strip_prefix(&problem).unwrap_or_default();
            node.message = format!("{message}{others}");
        }
        node
    }

    /// `dns` with where each of its providers stands.
    pub(super) fn of_dns(mut dns: DnsStatus) -> DnsStatus {
        for provider in &mut dns.providers {
            provider.readiness = Some(Self::dns_provider(provider).state);
        }
        dns
    }

    /// The latest zone discovery of `provider`: pending until it finds a
    /// zone, degraded while it fails or another provider claims a zone.
    fn dns_provider(provider: &DnsProviderStatus) -> Self {
        let name = (provider.name.as_ref()).map_or(provider.kind.as_str(), |name| name.as_str());
        let found = |state| Self::new(state, format!("{name}: {}", provider.message));
        let refresh = || CheckAction::command("piquelctl dns refresh");
        if !provider.healthy {
            found(CheckState::Degraded)
                .next_step(
                    "Fix the provider's credentials or zones, then run `piquelctl dns refresh`.",
                )
                .action(refresh())
        } else if provider.zones.is_empty() {
            found(CheckState::Pending)
                .next_step(
                    "Wait for discovery, or run `piquelctl dns refresh`; if it still finds none, give the credentials access to a zone.",
                )
                .action(refresh())
        } else {
            found(CheckState::Ready)
        }
    }
}

/// A part piqueld couldn't read the state of: degraded, with the error and
/// its causes as the message.
impl From<ApplicationError> for Readiness {
    fn from(error: ApplicationError) -> Self {
        Self::new(CheckState::Degraded, error.chain())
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

    /// Whether the managed gateway serves routes. While it is stopped or hasn't
    /// run yet: unconfigured if `ingress.public` and `ingress.private` are
    /// unset, else disabled. Pending while it, its tunnel or the apps node
    /// starts, the node waits for a person, or a switch applies. Degraded while
    /// the gateway, its tunnel, an application's network, the private listener
    /// or the apps node fails.
    pub(super) fn gateway(&self, ingress: &GatewayHealth) -> Readiness {
        let alone = self.gateway_alone(ingress);
        if alone.state != CheckState::Ready {
            return alone;
        }
        let public = self.public_routes(ingress);
        if matches!(public.state, CheckState::Pending | CheckState::Degraded) {
            return public;
        }
        let node = self.apps_node(ingress);
        let message = format!("private routes: {}", node.message);
        match node.state {
            CheckState::Pending => Readiness { message, ..node },
            CheckState::Blocked => Readiness {
                state: CheckState::Degraded,
                message,
                ..node
            },
            _ if !ingress.private.healthy => {
                Readiness::failing(format!("private routes: {}", ingress.private.message))
            }
            _ => alone,
        }
    }

    /// `ingress` with where the gateway, public routes and the apps node each
    /// stand, and why the node does until a gateway pass says it.
    pub(super) fn ingress_readiness(&self, mut ingress: GatewayHealth) -> IngressStatus {
        let node = self.apps_node(&ingress);
        ingress.private.readiness = Some(node.state);
        if ingress.private.enabled && ingress.private.message.is_empty() {
            ingress.private.message = node.message;
        }
        ingress.public_readiness = Some(self.public_routes(&ingress).state);
        ingress.readiness = Some(self.gateway_alone(&ingress).state);
        ingress.status
    }

    /// Where the gateway in `ingress` stands, leaving out the apps node:
    /// unconfigured or disabled while it is off, pending while it or its tunnel
    /// starts or a change to its listeners or tunnel applies, and degraded while
    /// it, its tunnel or an application's network fails.
    fn gateway_alone(&self, ingress: &GatewayHealth) -> Readiness {
        let saved = self.store.settings().ingress;
        if self.ingress.is_some()
            && (saved.serves() != ingress.enabled
                || saved.public != (ingress.public != PublicIngressStatus::Off)
                || saved.private != ingress.private.enabled)
        {
            return Readiness::new(
                CheckState::Pending,
                "the gateway is applying a change to its listeners",
            );
        }
        if !ingress.enabled {
            if !ingress.healthy && ingress.reconciled() {
                return Readiness::failing(&ingress.message);
            }
            let unset = self.store.setting_views().into_iter().all(|setting| {
                ![INGRESS_PUBLIC, INGRESS_PRIVATE].contains(&setting.key.as_str())
                    || setting.source == SettingSource::Default
            });
            return if unset {
                Readiness::new(
                    CheckState::Unconfigured,
                    "public and private traffic are off, as they are by default, so piqueld serves no route",
                )
            } else {
                Readiness::new(
                    CheckState::Disabled,
                    "public and private traffic are turned off, so piqueld serves no route",
                )
            };
        }
        if ingress.awaits_tunnel() {
            self.public_routes(ingress)
        } else if ingress.healthy && ingress.reconciled() {
            Readiness::new(CheckState::Ready, "the managed gateway serves routes")
        } else {
            self.unhealthy_gateway(ingress)
        }
    }

    /// Why the gateway in `ingress` isn't ready: pending while no pass has
    /// ended since the daemon started or the tunnel changed, and degraded
    /// otherwise.
    fn unhealthy_gateway(&self, ingress: &GatewayHealth) -> Readiness {
        if self.ingress.is_none() || ingress.reconciled() {
            Readiness::failing(&ingress.message)
        } else {
            Readiness::new(CheckState::Pending, &ingress.message)
        }
    }

    /// Whether public routes reach the gateway in `ingress`: pending until its
    /// first pass ends, while a switch applies or its tunnel starts, degraded
    /// while it or its tunnel fails, and disabled while public traffic is off.
    pub(super) fn public_routes(&self, ingress: &GatewayHealth) -> Readiness {
        if !ingress.gateway {
            return self.unhealthy_gateway(ingress);
        }
        if !ingress.reconciled() || !(self.ingress.as_deref()).is_none_or(Ingress::is_converged) {
            return Readiness::new(
                CheckState::Pending,
                "the gateway is applying a change to how routes arrive",
            );
        }
        match &ingress.public {
            PublicIngressStatus::Off => {
                Readiness::new(CheckState::Disabled, "public traffic is off")
            }
            PublicIngressStatus::Tunnel {
                connected: false,
                message,
                ..
            } => {
                if ingress.tunnel_starting() {
                    Readiness::new(CheckState::Pending, message)
                } else {
                    Readiness::failing(message)
                }
            }
            PublicIngressStatus::Direct | PublicIngressStatus::Tunnel { .. } => {
                Readiness::new(CheckState::Ready, "public routes reach the gateway")
            }
        }
    }

    /// Whether every DNS provider answered its latest zone discovery with its
    /// zones: unconfigured without one, pending while saved ones aren't loaded,
    /// degraded while piqueld can't read them, and otherwise as the worst of
    /// them.
    pub(super) async fn dns(&self) -> Readiness {
        let loaded = self.dns_status().await.providers;
        match self.dns_unloaded(loaded.len()).await {
            Ok(None) => {}
            Ok(Some(unloaded)) => return unloaded,
            Err(error) => return error.into(),
        }
        let providers: Vec<_> = loaded.iter().map(Readiness::dns_provider).collect();
        for state in [CheckState::Degraded, CheckState::Pending] {
            let mut found = providers.iter().filter(|provider| provider.state == state);
            if let Some(first) = found.next() {
                return found.fold(first.clone(), |all, next| Readiness {
                    message: format!("{}; {}", all.message, next.message),
                    ..all
                });
            }
        }
        Readiness::new(
            CheckState::Ready,
            match providers.len() {
                1 => "the DNS provider answered with its zones".to_owned(),
                count => format!("all {count} DNS providers answered with their zones"),
            },
        )
    }

    /// Why piqueld can't use every DNS provider yet, having loaded `loaded` of
    /// them: unconfigured while none is set up, pending while saved ones aren't
    /// loaded. `None` once all are.
    ///
    /// # Errors
    /// Why piqueld can't read the saved ones.
    async fn dns_unloaded(&self, loaded: usize) -> Result<Option<Readiness>, ApplicationError> {
        let providers = self.dns_providers().await?;
        if !providers.configured() {
            return Ok(Some(Readiness::new(
                CheckState::Unconfigured,
                "no DNS provider is set up, so routes' DNS records and certificates come from elsewhere",
            )));
        }
        let missing =
            (providers.file.len() + providers.active_accounts().count()).saturating_sub(loaded);
        if missing == 0 {
            return Ok(None);
        }
        self.active_dns_accounts().await?;
        Ok(Some(
            Readiness::new(
                CheckState::Pending,
                format!(
                    "piqueld hasn't loaded {missing} saved DNS provider(s)"
                ),
            )
            .next_step("piqueld loads them when it starts, and logs why if it can't. If this stays, restart piqueld.")
            .action(CheckAction::Restart),
        ))
    }

    /// Whether one DNS provider manages `hostname`'s zone and, unless the
    /// dashboard has `moved` there, passed its last check: ready if so, and
    /// blocked if not. Unconfigured without a provider, pending while saved
    /// ones aren't loaded, and degraded while piqueld can't read them.
    pub(super) async fn dns_zone(&self, hostname: &Hostname, moved: bool) -> Readiness {
        let loaded = self.dns_status().await.providers.len();
        match self.dns_unloaded(loaded).await {
            Ok(None) => {}
            Ok(Some(unloaded)) => return unloaded,
            Err(error) => return error.into(),
        }
        let checked = match &self.ingress {
            Some(ingress) if moved => ingress.check_dashboard_zone(hostname).await,
            Some(ingress) => ingress.check_setup_zone(hostname).await,
            None => Err(ZoneError::NoZone(hostname.clone())),
        };
        let Err(error) = checked else {
            return Readiness::new(
                CheckState::Ready,
                format!("A DNS provider manages {hostname}'s zone."),
            );
        };
        let (step, command) = match &error {
            ZoneError::Conflict(_) => (
                "Keep one provider for this zone. Remove the duplicate with `piquelctl dns provider delete NAME` or edit the configuration file and restart piqueld.".to_owned(),
                "piquelctl dns provider list",
            ),
            ZoneError::NoZone(_) => (
                format!("Change an account so that its zones contain {hostname}, store another that does, or check the providers' zones again."),
                "piquelctl dns refresh",
            ),
            ZoneError::CheckFailed { .. } => (
                "Fix the provider's credentials, or check again once the provider answers.".to_owned(),
                "piquelctl dns refresh",
            ),
        };
        Readiness::new(CheckState::Blocked, error.to_string())
            .next_step(step)
            .action(CheckAction::command(command))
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
