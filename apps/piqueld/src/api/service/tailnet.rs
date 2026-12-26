//! Tailscale through the API: piqueld's tailnet node, its connection
//! stored in the database and handed to the running supervisor; the
//! Tailscale Services OAuth client; and how ready each capability they give
//! is.
use super::{ApplicationError, ApplicationService, Author};
use crate::auth::TokenPolicy;
use crate::tailnet::{Enrollment, MissingProgram, TailnetControl};
use piqueld_config::{Credential, TailscaleApiConfig};
use piqueld_core::api::{
    AppsHostname, BackendState, CheckState, PrivateIngressStatus, SettingSource, SystemCheck,
    TailnetNodeRequest, TailnetServicesIntegration, TailnetServicesRequest, TailnetStatus,
    TailscaleCapability, TailscaleCapabilityId, TailscaleOverview, TailscaleRequest,
};
use piqueld_store::{StoreError, StoredTailnetServices, TailnetServicesError};

/// How to connect what's missing.
const CONNECT_STEP: &str = "Connect Tailscale in Settings, or run `piquelctl tailnet connect`.";

impl ApplicationService {
    /// How ready each Tailscale capability is, with the dashboard node and
    /// the OAuth client behind them.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn tailscale_overview(&self) -> Result<TailscaleOverview, ApplicationError> {
        let unconfigured = piqueld_config::DaemonConfig::default();
        let config = (self.configuration.as_ref()).map_or(&unconfigured, |config| &config.daemon);
        let bindings = TokenPolicy::new(config, self.tailnet.clone()).tailnet();
        let dashboard = self.tailnet_status();
        let services = self.tailnet_services_integration().await?;
        let ingress = self.ingress_status().await;
        let capabilities = vec![
            Self::dashboard_capability(
                &dashboard,
                self.tailnet_check(self.move_to_tailnet().await),
            ),
            Self::apps_capability(&ingress.private, self.apps_login(&services)),
            Self::services_capability(&services),
            self.bindings_capability(&dashboard, bindings),
        ];
        Ok(TailscaleOverview {
            capabilities,
            dashboard,
            services,
        })
    }

    /// Connects what `request` names: the OAuth client, checked with
    /// Tailscale, then a dedicated dashboard node, which logs in with a key
    /// the client mints when it has a tag. Checks both first, so a refusal
    /// changes nothing.
    ///
    /// # Errors
    /// [`ApplicationError::EmptyTailscaleRequest`] when `request` names
    /// neither; otherwise as [`Self::put_tailnet_services`] and
    /// [`Self::connect_tailnet`].
    pub async fn connect_tailscale(
        &self,
        author: Author<'_>,
        request: TailscaleRequest,
    ) -> Result<(), ApplicationError> {
        let TailscaleRequest { hostname, oauth } = request;
        let node = hostname.map(|hostname| TailnetNodeRequest { hostname });
        if node.is_none() && oauth.is_none() {
            return Err(ApplicationError::EmptyTailscaleRequest);
        }
        if node.is_some() {
            self.check_tailnet_connectable()?;
        }
        if oauth.is_some() {
            self.tailnet_services.require_unpinned()?;
        }
        let _applying = self.addresses_applying.lock().await;
        if let Some(node) = &node {
            self.check_tailnet_change(Some(node)).await?;
        }
        if let Some(oauth) = oauth {
            self.put_tailnet_services(author, oauth).await?;
        }
        if let Some(node) = node {
            self.store.put_tailnet_node(author, &node).await?;
            self.apply_tailnet_node().await;
        }
        Ok(())
    }

    /// Disconnects the dashboard node the API connected, or forgets a saved
    /// one the configuration file turns off, and removes the stored OAuth
    /// client. Refuses, changing nothing, while the dashboard is in use at
    /// the node's address. Holds `addresses_applying` throughout.
    ///
    /// # Errors
    /// As [`Self::disconnect_tailnet`] and [`Self::delete_tailnet_services`];
    /// absence when neither is connected.
    pub async fn disconnect_tailscale(&self, author: Author<'_>) -> Result<(), ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        let services = self.store.tailnet_services_api().await?.is_some();
        if self.tailnet_status().hostname.is_some() || !services {
            self.remove_tailnet_node(author).await?;
        }
        if services {
            self.delete_tailnet_services(author).await?;
        }
        Ok(())
    }

    /// The dashboard node's readiness, from the installation check: a node
    /// that serves is ready even where sign-in stays at another address.
    fn dashboard_capability(dashboard: &TailnetStatus, check: SystemCheck) -> TailscaleCapability {
        let capability = |state, message: String, next_step| TailscaleCapability {
            id: TailscaleCapabilityId::DashboardNode,
            state,
            message,
            next_step,
        };
        match &dashboard.url {
            Some(url) if dashboard.healthy => capability(
                CheckState::Ready,
                format!("Serves the dashboard and API at {url}"),
                None,
            ),
            _ if dashboard.source == SettingSource::Default => capability(
                check.state.unwrap_or(CheckState::Unconfigured),
                check.message,
                Some(CONNECT_STEP.to_owned()),
            ),
            _ => capability(
                check.state.unwrap_or(CheckState::Unconfigured),
                check.message,
                check.next_step,
            ),
        }
    }

    /// Whether tokens can be bound to a tailnet identity: ready once
    /// `bindings` allows it, pending while the dashboard node connects.
    fn bindings_capability(
        &self,
        dashboard: &TailnetStatus,
        bindings: bool,
    ) -> TailscaleCapability {
        let capability = |state, message: &str, next_step: Option<&str>| TailscaleCapability {
            id: TailscaleCapabilityId::TokenBindings,
            state,
            message: message.to_owned(),
            next_step: next_step.map(str::to_owned),
        };
        if bindings {
            capability(
                CheckState::Ready,
                "Tokens and agents can be bound to a tailnet user or tag",
                None,
            )
        } else if dashboard.enabled && dashboard.state == BackendState::Failed {
            capability(
                CheckState::Blocked,
                "Available once the dashboard node serves",
                Some("Connect the dashboard node again."),
            )
        } else if dashboard.enabled {
            capability(
                CheckState::Pending,
                "Available once the dashboard node serves",
                None,
            )
        } else {
            capability(
                CheckState::Unconfigured,
                "Binding a token to a tailnet user or tag needs a serving dashboard node or a dashboard hostname",
                Some(if self.tailnet_off() {
                    TailnetControl::TURN_ON
                } else {
                    CONNECT_STEP
                }),
            )
        }
    }

    /// The readiness of the apps node in `apps`, as
    /// [`Self::tailscale_overview`] reports it.
    ///
    /// # Errors
    /// Returns storage failures.
    pub(super) async fn apps_node(
        &self,
        apps: &PrivateIngressStatus,
    ) -> Result<TailscaleCapability, ApplicationError> {
        let services = self.tailnet_services_integration().await?;
        Ok(Self::apps_capability(apps, self.apps_login(&services)))
    }

    /// How piqueld logs the apps node in, with the OAuth client in
    /// `services`.
    fn apps_login(&self, services: &TailnetServicesIntegration) -> AppsLogin {
        if (self.configuration.as_ref())
            .is_some_and(|config| config.daemon.ingress.private.auth_key.is_some())
        {
            AppsLogin::StaticKey
        } else if services.tag.is_some()
            && (services.status.as_ref()).is_some_and(|status| status.healthy)
        {
            AppsLogin::Minted
        } else if services.login_url.is_some() {
            AppsLogin::Interactive
        } else {
            AppsLogin::Unlinked
        }
    }

    /// The apps node's readiness `apps`: off while private routes are,
    /// ready once it serves them, else waiting for its `login`, its approval
    /// or start.
    fn apps_capability(apps: &PrivateIngressStatus, login: AppsLogin) -> TailscaleCapability {
        let capability = |state, message: &str, next_step: Option<&str>| TailscaleCapability {
            id: TailscaleCapabilityId::AppsNode,
            state,
            message: message.to_owned(),
            next_step: next_step.map(str::to_owned),
        };
        let state = BackendState::from(apps.state.clone());
        if !apps.enabled {
            capability(
                CheckState::Disabled,
                "Private routes are off, so the apps node doesn't run",
                None,
            )
        } else if apps.healthy {
            let name = apps.dns_name.as_deref().unwrap_or("The apps node");
            capability(
                CheckState::Ready,
                &format!("{name} serves private routes"),
                None,
            )
        } else if state == BackendState::NeedsLogin {
            match login {
                AppsLogin::Minted => capability(
                    CheckState::Pending,
                    "piqueld logs the apps node in with a key the OAuth client mints",
                    None,
                ),
                AppsLogin::StaticKey => capability(
                    CheckState::Pending,
                    "piqueld logs the apps node in with the key in `[ingress.private] auth_key_file`",
                    None,
                ),
                AppsLogin::Unlinked => capability(CheckState::Pending, &apps.message, None),
                AppsLogin::Interactive => capability(
                    CheckState::Blocked,
                    "The apps node waits for a Tailscale login",
                    Some(
                        "Open its login link, or connect an OAuth client with a tag so piqueld logs it in.",
                    ),
                ),
            }
        } else if state == BackendState::NeedsMachineAuth {
            capability(
                CheckState::Blocked,
                "The apps node waits for approval",
                Some("Approve it on the Machines page of the Tailscale admin console."),
            )
        } else if apps.failed() {
            capability(
                CheckState::Blocked,
                &apps.message,
                Some(match login {
                    AppsLogin::StaticKey => {
                        "piqueld keeps retrying, and its logs say why it fails. If Tailscale refuses the key in `[ingress.private] auth_key_file`, replace it, or remove it so a tagged OAuth client logs the node in, then restart piqueld."
                    }
                    _ => "piqueld keeps retrying. Its logs say why it fails.",
                }),
            )
        } else {
            capability(CheckState::Pending, &apps.message, None)
        }
    }

    /// The OAuth client's readiness: unconfigured, checking, refused, or
    /// working, which without a tag leaves nodes to log in by hand.
    fn services_capability(services: &TailnetServicesIntegration) -> TailscaleCapability {
        let capability = |state, message: &str, next_step: Option<&str>| TailscaleCapability {
            id: TailscaleCapabilityId::Services,
            state,
            message: message.to_owned(),
            next_step: next_step.map(str::to_owned),
        };
        match &services.status {
            _ if !services.configured => capability(
                CheckState::Unconfigured,
                "No OAuth client: create Tailscale Services and log nodes in by hand",
                Some(
                    "Connect an OAuth client with a tag so piqueld manages Services and logs nodes in.",
                ),
            ),
            None => capability(CheckState::Pending, "Checking the OAuth client", None),
            Some(status) if !status.healthy => capability(
                CheckState::Blocked,
                &status.message,
                Some(
                    "Check the OAuth client's scopes (Services, Devices Core and Auth Keys write) and that it owns its tag.",
                ),
            ),
            Some(status) if services.tag.is_none() => capability(
                CheckState::Degraded,
                &status.message,
                Some("Add a tag the OAuth client owns, so piqueld can log nodes in."),
            ),
            Some(status) => capability(CheckState::Ready, &status.message, None),
        }
    }

    /// Whether the configuration file turns the node off.
    pub(super) fn tailnet_off(&self) -> bool {
        self.tailnet.as_ref().is_some_and(TailnetControl::is_off)
    }

    /// The node's latest status, and whether the configuration file pins it.
    #[must_use]
    pub fn tailnet_status(&self) -> TailnetStatus {
        self.tailnet.as_ref().map_or_default(TailnetControl::status)
    }

    /// Connects the node using `connection`, or changes it, and starts it in the
    /// background. Its status then reports the login URL while it waits for
    /// one, and its address once it runs. Connecting again retries a node
    /// that failed. A caller that may be dropped, such as a request handler,
    /// runs it in its own task so a stored change is always applied.
    ///
    /// # Errors
    /// A refusal while the configuration file sets the node or turns it off,
    /// [`ApplicationError::TailscaleMissing`] while a program the node runs
    /// isn't on the daemon's `PATH`, or the store's refusal.
    pub async fn connect_tailnet(
        &self,
        author: impl Into<Author<'_>>,
        connection: TailnetNodeRequest,
    ) -> Result<TailnetStatus, ApplicationError> {
        self.check_tailnet_connectable()?;
        let _applying = self.addresses_applying.lock().await;
        self.check_tailnet_change(Some(&connection)).await?;
        self.store.put_tailnet_node(author, &connection).await?;
        self.apply_tailnet_node().await;
        Ok(self.tailnet_status())
    }

    /// Disconnects the node and stops it, or forgets a saved one the
    /// configuration file turns off. Its login stays in the data
    /// directory, so connecting it again needs no new login. A caller that
    /// may be dropped runs it in its own task, as [`Self::connect_tailnet`]
    /// says.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while the configuration file
    /// runs its own node, or the store's refusal, or absence when it isn't
    /// connected.
    pub async fn disconnect_tailnet(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<TailnetStatus, ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        self.remove_tailnet_node(author).await?;
        Ok(self.tailnet_status())
    }

    /// Removes the stored node and applies the change, unless the
    /// configuration file runs its own or the dashboard is in use at the
    /// node's address. The caller holds `addresses_applying`.
    async fn remove_tailnet_node(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<(), ApplicationError> {
        if !self.tailnet_off() {
            let _ = self.connectable_tailnet()?;
        }
        self.check_tailnet_change(None).await?;
        self.store.delete_tailnet_node(author).await?;
        self.apply_tailnet_node().await;
        Ok(())
    }

    /// Rejects connecting a node while the configuration file sets it, or a
    /// program it runs isn't installed.
    fn check_tailnet_connectable(&self) -> Result<(), ApplicationError> {
        match self.connectable_tailnet()?.missing_program() {
            Some(program) => Err(ApplicationError::TailscaleMissing(MissingProgram(program))),
            None => Ok(()),
        }
    }

    /// The apps node's name in effect now, whether or not private traffic is
    /// on.
    pub(super) fn apps_hostname(&self) -> AppsHostname {
        self.store.settings().ingress.apps_hostname
    }

    /// Rejects naming the apps node `name` while a dashboard node, pinned or
    /// stored, has that name. A caller that then saves `name` holds
    /// `addresses_applying`.
    pub(super) async fn check_apps_hostname(
        &self,
        name: &AppsHostname,
    ) -> Result<(), ApplicationError> {
        let config = self.configuration.as_ref().map(|config| &config.daemon);
        if let Some(config) = config.filter(|config| config.tailscale.enabled == Some(true)) {
            name.check_dashboard_node(&config.tailscale.hostname)?;
        }
        if let Some(node) = self.store.tailnet_node().await? {
            node.check_name(name)?;
        }
        Ok(())
    }

    /// Rejects any change while a restart is pending; a name the apps node
    /// has, or would take once the configuration file no longer pins it; and
    /// removing or replacing the node while it serves the dashboard, or did
    /// before a pending dashboard move. Connecting the stored node again
    /// passes, even while it is offline, unless the apps node has its name.
    /// A node the configuration file turns off serves nothing. The caller
    /// holds `addresses_applying`.
    async fn check_tailnet_change(
        &self,
        next: Option<&TailnetNodeRequest>,
    ) -> Result<(), ApplicationError> {
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        if let Some(next) = next {
            next.check_name(&self.apps_hostname())?;
        }
        let stored = self.address_sources.public_url == SettingSource::Changed
            && self.store.addresses().await?.public_url.is_some();
        if next.is_some() && self.store.tailnet_node().await?.as_ref() == next {
            return Ok(());
        }
        if let Some(next) = next {
            next.check_name(&self.store.unpinned_settings().ingress.apps_hostname)?;
        }
        let serving =
            stored || self.tailnet_status().url.as_deref() == Some(self.public_url.as_str());
        if serving && !self.tailnet_off() {
            return Err(ApplicationError::DashboardInUse(
                "Move the dashboard to another address before changing or disconnecting its Tailscale node.",
            ));
        }
        if (self.rollback_address().await?).is_some_and(|previous| previous.public_url.is_some()) {
            return Err(ApplicationError::DashboardMovePending);
        }
        Ok(())
    }

    /// Hands the stored node, if any, to the running supervisor, or to the
    /// status alone while the configuration file turns it off. When it can't
    /// be read, it logs why and leaves the node as it is.
    pub async fn apply_tailnet_node(&self) {
        let Some(control) = &self.tailnet else {
            return;
        };
        let _applying = self.tailnet_applying.lock().await;
        if !control.is_pinned() {
            control.enroll_with(self.enrollment().await);
        }
        match self.store.tailnet_node().await {
            Ok(connection) => control.connect(connection),
            Err(error) => log_error!(ERROR, error, "could not read the stored tailnet node"),
        }
    }

    /// How a new dedicated node logs in without an interactive login: the
    /// OAuth client in use, pinned or stored, when it has a tag. `None`
    /// without one, or when it can't be read, which is logged.
    async fn enrollment(&self) -> Option<Enrollment> {
        let pinned = (self.tailnet_services.is_pinned())
            .then_some(self.configuration.as_ref())
            .flatten()
            .and_then(|config| config.daemon.ingress.private.services.api.clone());
        let api = match pinned {
            Some(api) => api,
            None => match self.store.tailnet_services_api_credentials().await {
                Ok(stored) => Self::services_api(stored?),
                Err(error) => {
                    log_error!(WARN, error, "could not read the Tailscale OAuth client");
                    return None;
                }
            },
        };
        Enrollment::new(&api).unwrap_or_else(|error| {
            log_error!(WARN, error, "could not build the Tailscale API client");
            None
        })
    }

    /// The API client configuration of `stored` credentials.
    fn services_api(stored: StoredTailnetServices) -> TailscaleApiConfig {
        TailscaleApiConfig {
            oauth_client_id: stored.oauth_client_id,
            oauth_client_secret: Credential::from(stored.oauth_client_secret.as_str()),
            tag: stored.tag,
        }
    }

    /// The node the API connects, refused while the configuration file sets
    /// `[tailscale] enabled`.
    fn connectable_tailnet(&self) -> Result<&TailnetControl, ApplicationError> {
        match &self.tailnet {
            Some(control) if control.is_off() => Err(ApplicationError::IntegrationOff {
                integration: "the tailnet node",
                setting: "tailscale.enabled",
            }),
            Some(control) if !control.is_pinned() => Ok(control),
            Some(_) | None => Err(ApplicationError::IntegrationPinned(
                "the tailnet node's settings",
            )),
        }
    }

    /// Reports the Tailscale Services API integration: whether it is
    /// configured, where it comes from, its client ID and tag, and its live
    /// health status.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn tailnet_services_integration(
        &self,
    ) -> Result<TailnetServicesIntegration, ApplicationError> {
        let stored = self.store.tailnet_services_api().await?;
        let source = self.tailnet_services.source(stored.is_some());
        let in_use = self.tailnet_services.pin().or(stored.as_ref());
        let ingress = self.ingress.as_ref();
        Ok(TailnetServicesIntegration {
            login_url: ingress.and_then(|ingress| ingress.apps_login_url()),
            configured: in_use.is_some(),
            source,
            stored: stored.is_some(),
            oauth_client_id: in_use.map(|api| api.oauth_client_id.clone()),
            tag: in_use.and_then(|api| api.tag.clone()),
            status: (in_use.and(ingress)).and_then(|ingress| ingress.tailnet_services_status()),
        })
    }

    /// Stores or updates the Tailscale Services OAuth credentials, checks
    /// them against Tailscale first, and applies them live without a restart.
    /// Concurrent calls run one at a time, holding `tailnet_services_changing`.
    /// A caller that may be dropped runs this in its own task so a stored
    /// change is always applied.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while the configuration file
    /// sets `[ingress.private.services]`,
    /// [`ApplicationError::TailnetServicesCheck`] when Tailscale refuses the
    /// credentials, or the store's refusal.
    pub async fn put_tailnet_services(
        &self,
        author: impl Into<Author<'_>>,
        request: TailnetServicesRequest,
    ) -> Result<TailnetServicesIntegration, ApplicationError> {
        self.tailnet_services.require_unpinned()?;
        let request = (request.trimmed())
            .ok_or_else(|| StoreError::from(TailnetServicesError::CredentialEmpty))?;
        let _changing = self.tailnet_services_changing.lock().await;
        let secret = if let Some(secret) = &request.oauth_client_secret {
            Credential::from(secret.as_str())
        } else {
            let existing = (self.store.tailnet_services_api_credentials().await?)
                .ok_or_else(|| StoreError::from(TailnetServicesError::SecretRequired))?;
            Credential::from(existing.oauth_client_secret.as_str())
        };
        if let Some(ingress) = &self.ingress {
            let candidate = TailscaleApiConfig {
                oauth_client_id: request.oauth_client_id.clone(),
                oauth_client_secret: secret,
                tag: request.tag.clone(),
            };
            ingress
                .check_tailnet_services(&candidate)
                .await
                .map_err(ApplicationError::TailnetServicesCheck)?;
        }
        self.store.put_tailnet_services_api(author, request).await?;
        self.apply_tailnet_services_inner(true).await;
        self.apply_tailnet_node().await;
        self.tailnet_services_integration().await
    }

    /// Removes the stored Tailscale Services OAuth credentials and applies
    /// the change live. Works while the configuration file pins
    /// `[ingress.private.services]`, to delete stored credentials left behind.
    ///
    /// # Errors
    /// Returns the store's refusal or absence.
    pub async fn delete_tailnet_services(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<TailnetServicesIntegration, ApplicationError> {
        self.store.delete_tailnet_services_api(author).await?;
        self.apply_tailnet_services_inner(false).await;
        self.apply_tailnet_node().await;
        self.tailnet_services_integration().await
    }

    /// Hands the stored Tailscale Services credentials to the running
    /// ingress, unless `[ingress.private.services]` pins them in the
    /// configuration file.
    pub(crate) async fn apply_tailnet_services(&self) {
        self.apply_tailnet_services_inner(false).await;
    }

    /// As [`Self::apply_tailnet_services`], telling the ingress the
    /// credentials are `verified` when a check just accepted them.
    async fn apply_tailnet_services_inner(&self, verified: bool) {
        let Some(ingress) = &self.ingress else {
            return;
        };
        let read = self.store.tailnet_services_api_credentials();
        (self.tailnet_services)
            .apply(read, async |stored| {
                ingress.replace_tailnet_services(stored.map(Self::services_api), verified);
            })
            .await;
    }
}

/// How piqueld logs a new apps node in.
#[derive(Clone, Copy)]
enum AppsLogin {
    /// With a key a healthy, tagged OAuth client mints.
    Minted,
    /// With the key `[ingress.private] auth_key_file` sets, which stops
    /// piqueld from minting one.
    StaticKey,
    /// Through its login link.
    Interactive,
    /// Through a login link Tailscale hasn't given yet.
    Unlinked,
}
