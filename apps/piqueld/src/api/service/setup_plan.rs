//! The steps that remain to reach a first-run dashboard address, derived
//! from piqueld's effective state on every request rather than stored, and
//! taking the next one through the same operations onboarding uses.
use super::{ApplicationError, ApplicationService, Author};
use crate::auth::{Auth, AuthError};
use crate::tailnet::TailnetControl;
use piqueld_config::dns::ZoneError;
use piqueld_core::api::{
    BackendState, CheckAction, CheckState, IngressStatus, SettingSource, SetupAdvance, SetupGoal,
    SetupPlan, SetupRoutes, SetupStep, SetupStepId as Id, TailnetHostname, TailnetNodeRequest,
    TailscaleProgram,
};
use piqueld_core::auth::SetupLinkAccess;
use piqueld_core::manifest::Hostname;
use piqueld_core::settings::INGRESS_PRIVATE;

impl ApplicationService {
    /// The steps that remain to reach `goal`, or the goal inferred from
    /// where the dashboard is when `None`.
    ///
    /// # Errors
    /// Setup-completed once the first account exists, or storage errors.
    pub async fn setup_plan(&self, goal: Option<SetupGoal>) -> Result<SetupPlan, ApplicationError> {
        if self.store.auth_initialized().await? {
            return Err(AuthError::SetupCompleted.into());
        }
        let goal = goal.or_else(|| self.inferred_goal());
        let address = self.address_step(goal.as_ref());
        let moved = address.ready();
        let mut steps = match &goal {
            Some(SetupGoal::Tailscale { hostname }) => vec![self.tailnet_step(hostname.as_ref())],
            Some(SetupGoal::Domain { hostname }) => {
                let routes = self.setup_routes().await?;
                vec![
                    self.dns_zone_step(hostname, moved).await?,
                    Self::private_step(&routes, &self.ingress_status().await),
                ]
            }
            Some(SetupGoal::Localhost) | None => Vec::new(),
        };
        steps.push(address);
        steps.push(self.access_step(moved).await?);
        steps.push(
            SetupStep::new(
                Id::Account,
                CheckState::Pending,
                "Open the setup link at the dashboard's address and register the first account's passkey.".to_owned(),
            )
            .next_step("Run `piquelctl setup` on the daemon host to print the link."),
        );
        Ok(SetupPlan {
            goal,
            url: self.public_url.clone(),
            steps,
            restarting: self.restart_requested(),
        })
    }

    /// Takes the plan's next step toward `goal` when setup can take it
    /// itself, through the operation onboarding uses for it: connecting the
    /// tailnet node, turning private routes on, or moving the dashboard,
    /// which restarts piqueld and returns the new address with its rotated
    /// onboarding link. Takes nothing otherwise.
    ///
    /// # Errors
    /// The plan's errors, or the refusal of the step's operation.
    pub async fn advance_setup(
        &self,
        author: Author<'_>,
        auth: &Auth,
        goal: Option<SetupGoal>,
    ) -> Result<SetupAdvance, ApplicationError> {
        let plan = self.setup_plan(goal).await?;
        let next = plan
            .next()
            .filter(|step| step.automatic)
            .map(|step| step.id);
        let mut address = None;
        let id = match (&plan.goal, next) {
            (Some(SetupGoal::Tailscale { hostname }), Some(id @ Id::TailnetNode)) => {
                let status = self.tailnet_status();
                let request = match (status.enabled, status.hostname) {
                    (true, Some(hostname)) => TailnetNodeRequest { hostname },
                    _ => TailnetNodeRequest {
                        hostname: hostname.clone().unwrap_or_else(TailnetHostname::piqueld),
                    },
                };
                self.connect_tailnet(author, request).await?;
                id
            }
            (_, Some(id @ Id::PrivateRoutes)) => {
                self.enable_private_routes(author).await?;
                id
            }
            (Some(goal), Some(id @ Id::Address)) => {
                address = Some(
                    self.apply_setup_address(author, auth, goal.address())
                        .await?,
                );
                id
            }
            _ => {
                return Ok(SetupAdvance {
                    applied: None,
                    address: None,
                    plan,
                });
            }
        };
        Ok(SetupAdvance {
            applied: Some(id),
            address,
            plan: self.setup_plan(plan.goal).await?,
        })
    }

    /// The goal the dashboard is at: localhost, its hostname, or the tailnet
    /// node's address. `None` for an address the configuration
    /// file sets that no goal names.
    fn inferred_goal(&self) -> Option<SetupGoal> {
        let pinned = self.addresses().public_url_pinned();
        let named = |goal: SetupGoal| (!pinned || self.at_goal(&goal)).then_some(goal);
        if self.local_origin().is_some() {
            return named(SetupGoal::Localhost);
        }
        if let Some(goal) = self
            .dashboard_hostname()
            .and_then(|hostname| named(SetupGoal::Domain { hostname }))
        {
            return Some(goal);
        }
        let tailscale = SetupGoal::Tailscale { hostname: None };
        (self.at_goal(&tailscale) || self.chose_tailnet_address()).then_some(tailscale)
    }

    /// The effective private dashboard hostname, stored or configured.
    fn dashboard_hostname(&self) -> Option<Hostname> {
        self.configuration
            .as_ref()
            .and_then(|config| config.daemon.ingress.private.dashboard_hostname.clone())
    }

    /// Whether the dashboard's address was chosen during setup and names no
    /// hostname, which only the tailnet node's address does. With the node
    /// turned off, a reverse proxy serves it instead.
    fn chose_tailnet_address(&self) -> bool {
        self.address_sources.public_url == SettingSource::Changed
            && self.local_origin().is_none()
            && self.dashboard_hostname().is_none()
            && !self.tailnet_off()
    }

    /// Whether the dashboard's origin is `goal`'s: the running localhost
    /// listener's, the running tailnet node's, or the address chosen for the
    /// node while it is down, or `https://<hostname>` with `hostname` the
    /// private dashboard hostname.
    fn at_goal(&self, goal: &SetupGoal) -> bool {
        let origin = |url: &str| url::Url::parse(url).ok().map(|url| url.origin());
        let current = origin(&self.public_url);
        match goal {
            SetupGoal::Localhost => {
                self.listener().is_some() && current == origin(&self.localhost_url())
            }
            SetupGoal::Tailscale { .. } => match self.tailnet_status().url {
                Some(url) => current == origin(&url),
                None => self.chose_tailnet_address(),
            },
            SetupGoal::Domain { hostname } => {
                self.dashboard_hostname().as_ref() == Some(hostname)
                    && current == origin(&format!("https://{hostname}"))
            }
        }
    }

    /// Whether the dashboard is at `goal`'s address, moving there, or what
    /// keeps it from moving: an address the configuration file sets, or a
    /// localhost listener that is off.
    fn address_step(&self, goal: Option<&SetupGoal>) -> SetupStep {
        let url = &self.public_url;
        let step = |state, message: String| SetupStep::new(Id::Address, state, message);
        let pinned = self.addresses().public_url_pinned();
        let Some(goal) = goal.filter(|goal| !self.at_goal(goal)) else {
            let source = if pinned {
                ", which the configuration file sets"
            } else {
                ""
            };
            return step(
                CheckState::Ready,
                format!("The dashboard is at {url}{source}."),
            );
        };
        let target = match goal {
            SetupGoal::Localhost => "localhost".to_owned(),
            SetupGoal::Tailscale { .. } => "the tailnet node's address".to_owned(),
            SetupGoal::Domain { hostname } => format!("https://{hostname}"),
        };
        if self.restart_requested() {
            return step(
                CheckState::Pending,
                format!("piqueld is restarting to move the dashboard to {target}."),
            );
        }
        let tailnet = self.tailnet_status();
        let node_port = self
            .configuration
            .as_ref()
            .map_or(443, |config| config.daemon.tailscale.https_port.get());
        let node_origin = url::Url::parse(url).is_ok_and(|url| {
            url.host_str().is_some_and(|host| host.ends_with(".ts.net"))
                && url.port_or_known_default() == Some(node_port)
        });
        if matches!(goal, SetupGoal::Tailscale { .. })
            && tailnet.url.is_none()
            && (!pinned || node_origin)
        {
            return step(
                CheckState::Pending,
                "Waits for the tailnet node's address.".to_owned(),
            );
        }
        if *goal == SetupGoal::Localhost && self.listener().is_none() {
            return step(
                CheckState::Blocked,
                "server.listen_mode is off, so nothing serves localhost.".to_owned(),
            )
            .next_step("Set server.listen_mode = \"localhost\" in the configuration file and restart piqueld.")
            .action(CheckAction::configure("server.listen_mode"));
        }
        if pinned {
            return step(
                CheckState::Blocked,
                format!("The configuration file sets the dashboard's address, {url}."),
            )
            .next_step(format!(
                "Remove auth.public_url, ingress.private.dashboard_hostname or [tailscale] from the configuration file and restart piqueld to move it to {target}."
            ))
            .action(CheckAction::configure("auth.public_url"));
        }
        SetupStep::automatic(
            Id::Address,
            format!("The dashboard is at {url}."),
            &format!("Setup moves it to {target}, rotates the setup link and restarts piqueld."),
        )
    }

    /// Whether a browser reaches the dashboard's address, once it is the
    /// goal's (`moved`).
    async fn access_step(&self, moved: bool) -> Result<SetupStep, ApplicationError> {
        let step = |state, message: String| SetupStep::new(Id::Access, state, message);
        if !moved {
            return Ok(step(
                CheckState::Pending,
                "Waits for the dashboard's new address.".to_owned(),
            ));
        }
        Ok(match self.dashboard_access().await? {
            SetupLinkAccess::Localhost { port } => step(
                CheckState::Ready,
                format!("piqueld's localhost listener serves it on port {port}."),
            ),
            SetupLinkAccess::Origin => {
                step(CheckState::Ready, format!("{} serves it.", self.public_url))
            }
            SetupLinkAccess::ListenerOff => step(
                CheckState::Blocked,
                "Nothing serves it: it is on localhost, and server.listen_mode is off."
                    .to_owned(),
            )
            .next_step("Set server.listen_mode = \"localhost\" in the configuration file, or configure [tailscale], and restart piqueld.")
            .action(CheckAction::configure("server.listen_mode")),
            SetupLinkAccess::Pending { .. } => step(
                CheckState::Pending,
                "piqueld's tailnet node or private gateway doesn't serve it yet.".to_owned(),
            ),
        })
    }

    /// Whether piqueld's tailnet node runs with HTTPS, what it waits for,
    /// or why it can't: a missing Tailscale program, a failed start, or a
    /// node the configuration file sets or turns off. A node that failed is connected
    /// again, and a new one connects as `hostname`.
    fn tailnet_step(&self, hostname: Option<&TailnetHostname>) -> SetupStep {
        let status = self.tailnet_status();
        let step = |state, message: &str| SetupStep::new(Id::TailnetNode, state, message);
        let missing = |program: TailscaleProgram| {
            step(
                CheckState::Blocked,
                &format!("piqueld can't find Tailscale's {program} program."),
            )
            .next_step(TailscaleProgram::INSTALL)
        };
        if self.tailnet_off() {
            return step(CheckState::Blocked, &format!("{}.", status.message))
                .next_step(TailnetControl::TURN_ON)
                .action(CheckAction::configure("tailscale.enabled"));
        }
        if !status.enabled {
            return match status.missing_program {
                Some(program) => missing(program),
                None => SetupStep::automatic(
                    Id::TailnetNode,
                    "No tailnet node is connected.",
                    &format!(
                        "Setup connects a dedicated node named {}, which a person then approves on the tailnet.",
                        hostname.cloned().unwrap_or_else(TailnetHostname::piqueld)
                    ),
                ),
            };
        }
        let pinned = status.source == SettingSource::Configured;
        let name = status
            .dns_name
            .as_deref()
            .unwrap_or("piqueld's tailnet node");
        if let Some(url) = status.serving_url() {
            return step(
                CheckState::Ready,
                &format!(
                    "{name} is logged in and serves {url}{}.",
                    if pinned {
                        ", as the configuration file sets"
                    } else {
                        ""
                    }
                ),
            );
        }
        match status.state {
            BackendState::Failed => match status.missing_program {
                Some(program) => missing(program),
                None if pinned => step(CheckState::Blocked, &status.message)
                    .next_step("Check [tailscale] in the configuration file and restart piqueld; its logs have details.")
                    .action(CheckAction::configure("tailscale")),
                None => SetupStep {
                    automatic: true,
                    ..step(CheckState::Blocked, &status.message)
                        .next_step("Resume setup toward the tailnet to connect the node again; piqueld's logs have details.")
                },
            },
            BackendState::NeedsLogin => step(
                CheckState::Pending,
                &format!("{name} waits for a person to approve it on the tailnet."),
            )
            .next_step("Open the login URL and approve the device.")
            .url(status.login_url.clone()),
            BackendState::NeedsMachineAuth => step(
                CheckState::Pending,
                &format!("{name} {}", crate::tailnet::MACHINE_APPROVAL),
            ),
            BackendState::Running if status.url.is_some() => step(CheckState::Blocked, &status.message)
                .next_step("Enable HTTPS certificates in the tailnet's DNS settings; piqueld's logs have details."),
            _ => step(CheckState::Pending, &status.message),
        }
    }

    /// Whether a DNS provider manages `hostname`'s zone, which the private
    /// gateway needs for its certificate. Until the dashboard has `moved`
    /// there, the provider's last check must also have succeeded.
    async fn dns_zone_step(
        &self,
        hostname: &Hostname,
        moved: bool,
    ) -> Result<SetupStep, ApplicationError> {
        let step = |state, message: String| SetupStep::new(Id::DnsZone, state, message);
        let providers = self.dns_providers().await?;
        if !providers.configured() {
            return Ok(
                step(CheckState::Blocked, "No DNS provider is set up.".to_owned())
                    .next_step(format!(
                        "Store a Cloudflare or OVH account whose zone contains {hostname}."
                    ))
                    .action(CheckAction::Command {
                        command: "piquelctl dns provider set <name> --cloudflare".to_owned(),
                    }),
            );
        }
        let Some(ingress) = &self.ingress else {
            return Ok(step(
                CheckState::Blocked,
                "piqueld runs without its gateway, which manages certificates.".to_owned(),
            ));
        };
        if ingress.dns_status().await.providers.len()
            < providers.file.len() + providers.active_accounts().count()
        {
            return Ok(step(
                CheckState::Pending,
                "piqueld hasn't loaded the saved DNS providers yet, which it does once Docker Swarm is ready; its logs say why if it doesn't.".to_owned(),
            ));
        }
        let checked = if moved {
            ingress.check_dashboard_zone(hostname).await
        } else {
            ingress.check_setup_zone(hostname).await
        };
        Ok(match checked {
            Ok(()) => step(
                CheckState::Ready,
                format!("A DNS provider manages {hostname}'s zone."),
            ),
            Err(error @ ZoneError::Conflict(_)) => step(CheckState::Blocked, error.to_string())
                .next_step("Keep one provider for this zone. Remove the duplicate with `piquelctl dns provider delete NAME` or edit the configuration file and restart piqueld.")
                .action(CheckAction::command("piquelctl dns provider list")),
            Err(error @ ZoneError::NoZone(_)) => step(CheckState::Blocked, error.to_string())
                .next_step(format!("Change an account so that its zones contain {hostname}, store another that does, or check the providers' zones again."))
                .action(CheckAction::command("piquelctl dns refresh")),
            Err(error @ ZoneError::CheckFailed { .. }) => step(CheckState::Blocked, error.to_string())
                .next_step("Fix the provider's credentials, or check again once the provider answers.")
                .action(CheckAction::command("piquelctl dns refresh")),
        })
    }

    /// Whether private routes are on and the apps node serves them, or what
    /// it waits for: blocked by a configuration file that turns them off, or
    /// once the gateway or the apps node in `ingress` failed, and pending
    /// while they start or a person logs the node in or approves it.
    fn private_step(routes: &SetupRoutes, ingress: &IngressStatus) -> SetupStep {
        let step = |state, message: &str| SetupStep::new(Id::PrivateRoutes, state, message);
        if routes.private_ready {
            return step(CheckState::Ready, "The apps node serves private routes.");
        }
        if !routes.private.enabled {
            return if routes.private.pinned {
                step(
                    CheckState::Blocked,
                    "The configuration file turns private routes off.",
                )
                .next_step("Set private = true under [settings.ingress] in the configuration file, removing any [ingress.private] enabled or [settings.ingress] private_enabled, and restart piqueld.")
                .action(CheckAction::configure(INGRESS_PRIVATE))
            } else {
                SetupStep::automatic(
                    Id::PrivateRoutes,
                    "Private routes are off.",
                    "Setup turns them on, which adds the apps node to your tailnet for a person to approve.",
                )
            };
        }
        let private = &ingress.private;
        if private.failed() {
            return if ingress.gateway {
                step(CheckState::Blocked, &private.message).next_step(
                    "Check that the apps node can start and join your tailnet. piqueld retries automatically and keeps your domain.",
                )
            } else {
                step(CheckState::Blocked, &ingress.message).next_step(
                    "Your domain needs the private gateway. piqueld retries automatically. You can keep this address and continue once the gateway is ready.",
                )
            };
        }
        if routes.login_url.is_some() {
            return step(
                CheckState::Pending,
                "The apps node waits for a person to approve it on the tailnet.",
            )
            .next_step("Open the login URL and approve the device.")
            .url(routes.login_url.clone());
        }
        match BackendState::from(private.state.clone()) {
            BackendState::NeedsLogin => step(
                CheckState::Pending,
                "The apps node is logging in. If a person must do it, its login link comes next.",
            ),
            BackendState::NeedsMachineAuth => step(
                CheckState::Pending,
                &format!("The apps node {}", crate::tailnet::MACHINE_APPROVAL),
            ),
            _ => step(
                CheckState::Pending,
                routes
                    .private_message
                    .as_deref()
                    .unwrap_or("The apps node is starting."),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use piqueld_core::api::{PrivateIngressStatus, SetupRouteSwitch};

    /// Only a private listener that failed blocks setup, naming the gateway
    /// when that is what failed, even with a stale login link; one starting
    /// or waiting for a person stays pending.
    #[test]
    fn only_a_failed_private_listener_blocks_setup() {
        let on = SetupRouteSwitch {
            enabled: true,
            pinned: false,
        };
        for (state, gateway, link, expected, message) in [
            ("", true, None, CheckState::Pending, "starting"),
            ("NeedsLogin", true, None, CheckState::Pending, "login link"),
            (
                "NeedsLogin",
                true,
                Some("https://login.example.com"),
                CheckState::Pending,
                "a person",
            ),
            ("NeedsMachineAuth", true, None, CheckState::Pending, "admin"),
            (
                "Failed",
                true,
                Some("https://login.example.com"),
                CheckState::Blocked,
                "node down",
            ),
            ("Failed", false, None, CheckState::Blocked, "ports taken"),
        ] {
            let routes = SetupRoutes {
                private: on,
                login_url: link.map(str::to_owned),
                ..SetupRoutes::default()
            };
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
            let step = ApplicationService::private_step(&routes, &ingress);
            assert_eq!(step.state, expected, "{state}");
            assert!(step.message.contains(message), "{}", step.message);
            assert_eq!(step.url.is_some(), link.is_some() && state != "Failed");
            assert!(expected != CheckState::Blocked || step.next_step.is_some());
        }
    }
}
