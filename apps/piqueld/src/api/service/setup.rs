//! First-run onboarding service logic: inspecting onboarding state and
//! choosing the dashboard's and the MCP endpoint's addresses (saving them and
//! restarting when they change).
use super::{ApplicationError, ApplicationService, Author};
use crate::auth::{Auth, AuthError, RotatedSetupLink};
use piqueld_core::api::{
    BackendState, DashboardAddress, PublicTraffic, SettingSource, SetupAddress, SetupAddressResult,
    SetupRouteChange, SetupRouteSwitch, SetupRoutes, SetupStatus,
};
use piqueld_core::auth::SetupLinkAccess;
use piqueld_core::manifest::Hostname;

/// Public traffic switch shared with Settings.
pub(super) const PUBLIC: &str = "ingress.public";
/// Private traffic switch shared with Settings.
pub(super) const PRIVATE: &str = "ingress.private";

impl ApplicationService {
    /// Whether the first account exists, latched in memory once `true` so
    /// steady-state `/health` and dashboard asset requests touch no database.
    ///
    /// # Errors
    /// Returns storage errors while setup is still open.
    pub async fn auth_initialized(&self) -> Result<bool, piqueld_store::StoreError> {
        if self
            .auth_initialized
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(true);
        }
        let initialized = self.store.auth_initialized().await?;
        if initialized {
            self.auth_initialized
                .store(true, std::sync::atomic::Ordering::Release);
        }
        Ok(initialized)
    }

    /// Current onboarding state: the addresses and where each comes from,
    /// unredacted tailnet status, and DNS providers.
    ///
    /// # Errors
    /// Returns storage errors when listing stored DNS providers fails.
    pub async fn setup_status(&self) -> Result<SetupStatus, ApplicationError> {
        Ok(SetupStatus {
            addresses: self.addresses(),
            localhost: self.listener().map(|_| self.localhost_url()),
            tailnet: self.tailnet_status(),
            dns_providers: self.dns_providers().await?,
            routes: self.setup_routes().await?,
        })
    }

    /// The loopback HTTP listener's port, or `None` while it is off or no
    /// configuration is attached.
    pub(super) fn listener(&self) -> Option<u16> {
        self.configuration
            .as_ref()
            .and_then(|config| config.daemon.server.listener_port())
    }

    /// The loopback HTTP listener's origin, the dashboard's address when
    /// nothing else sets one.
    pub(super) fn localhost_url(&self) -> String {
        self.configuration.as_ref().map_or_else(
            || piqueld_config::ServerConfig::default().localhost_url(),
            |config| config.daemon.server.localhost_url(),
        )
    }

    /// How a browser reaches the dashboard's origin: `Localhost` when the
    /// loopback listener serves it, `ListenerOff` when the origin is on
    /// localhost and the listener doesn't serve it, unless the configuration
    /// file sets the origin, `Pending` when an address chosen during setup has
    /// no running tailnet node or private gateway serving it, and `Origin`
    /// otherwise.
    ///
    /// # Errors
    /// Returns storage errors while checking the private gateway.
    pub async fn dashboard_access(&self) -> Result<SetupLinkAccess, ApplicationError> {
        let local = self.local_origin();
        let listener = self.listener();
        let source = self.address_sources.public_url;
        let served = local.is_some()
            || source != SettingSource::Changed
            || self.serves_chosen_address().await?;
        Ok(match (local, listener, source) {
            (Some(origin), Some(port), _) if origin.port_or_known_default() == Some(port) => {
                SetupLinkAccess::Localhost { port }
            }
            (Some(_), _, source) if source != SettingSource::Configured => {
                SetupLinkAccess::ListenerOff
            }
            _ if !served => SetupLinkAccess::Pending { listener },
            _ => SetupLinkAccess::Origin,
        })
    }

    /// The dashboard's origin when it is an HTTP origin on localhost.
    pub(super) fn local_origin(&self) -> Option<url::Url> {
        url::Url::parse(&self.public_url).ok().filter(|origin| {
            origin.scheme() == "http"
                && origin
                    .host_str()
                    .is_some_and(piqueld_core::auth::is_localhost)
        })
    }

    /// Whether piqueld's running tailnet node, its private gateway with a
    /// dashboard hostname or, while the configuration file turns the node off,
    /// the reverse proxy startup requires serves the dashboard's address.
    async fn serves_chosen_address(&self) -> Result<bool, ApplicationError> {
        let tailnet = self.tailnet_status();
        if tailnet.enabled
            && tailnet.healthy
            && tailnet.state == BackendState::Running
            && tailnet.url.as_deref() == Some(self.public_url.as_str())
        {
            return Ok(true);
        }
        let dashboard = self
            .configuration
            .as_ref()
            .is_some_and(|config| config.daemon.ingress.private.dashboard_hostname.is_some());
        if !dashboard {
            return Ok(self.tailnet_off());
        }
        Ok(self.setup_routes().await?.private_ready)
    }

    /// Effective switches and the apps node's progress joining the tailnet.
    pub(super) async fn setup_routes(&self) -> Result<SetupRoutes, ApplicationError> {
        let config = self.configuration.as_ref().map(|config| &config.daemon);
        let switches = self.store.settings().ingress;
        let ingress = self.ingress_status().await;
        let cloudflare = self.tunnel_status(switches.public, &ingress.public).await?;
        let private = ingress.private;
        let switch = |key, enabled| SetupRouteSwitch {
            enabled,
            pinned: config.is_some_and(|config| config.settings.pins(key)),
        };
        Ok(SetupRoutes {
            public: switch(PUBLIC, switches.public),
            mode: PublicTraffic::of(
                switches.public,
                cloudflare.as_ref().is_some_and(|tunnel| tunnel.selected),
            ),
            private: switch(PRIVATE, switches.private),
            private_message: (private.enabled && !private.healthy && !private.message.is_empty())
                .then_some(private.message),
            cloudflare,
            private_addresses: private.addresses,
            private_ready: switches.private && private.enabled && private.healthy,
            login_url: self
                .ingress
                .as_ref()
                .and_then(|ingress| ingress.apps_login_url()),
        })
    }

    /// Applies one route switch and returns the new setup state.
    ///
    /// # Errors
    /// Returns configuration conflicts or the store's refusal.
    pub async fn set_setup_routes(
        &self,
        author: Author<'_>,
        change: SetupRouteChange,
    ) -> Result<SetupRoutes, ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        let (key, enabled) = match change {
            SetupRouteChange::Off => (PUBLIC, false),
            SetupRouteChange::Tunnel if self.tunnel_off() => {
                return Err(Self::TUNNEL_OFF);
            }
            SetupRouteChange::Ports | SetupRouteChange::Tunnel => {
                let tunnel = self.setup_routes().await?.cloudflare;
                if tunnel.is_some_and(|tunnel| tunnel.selected)
                    != (change == SetupRouteChange::Tunnel)
                {
                    return Err(ApplicationError::SetupAddressNotReady(
                        "Select the public route mode before turning public traffic on.",
                    ));
                }
                (PUBLIC, true)
            }
            SetupRouteChange::Private { enabled } => (PRIVATE, enabled),
        };
        self.apply_setting_locked(author, key, Some(enabled.into()))
            .await?;
        self.setup_routes().await
    }

    /// Applies the chosen onboarding `address` and `mcp_hostname`. When
    /// either differs from what piqueld serves, stores them, rotates the
    /// setup secret and `setup-link`, clears setup sessions, and requests a
    /// graceful restart. Refuses a hostname an application route uses,
    /// changing nothing.
    ///
    /// # Errors
    /// Returns setup-completed, restarting, pinned, hostname-conflict or
    /// address-not-ready conflicts, or storage and setup-link I/O errors.
    pub async fn apply_setup_address(
        &self,
        author: impl Into<Author<'_>>,
        auth: &Auth,
        address: SetupAddress,
        mcp_hostname: Option<Hostname>,
    ) -> Result<SetupAddressResult, ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        if self.store.auth_initialized().await? {
            return Err(AuthError::SetupCompleted.into());
        }
        let current = self.addresses();
        let mut stored = self.store.addresses().await?;
        if address != SetupAddress::Current && current.public_url_pinned() {
            return Err(ApplicationError::IntegrationPinned("auth.public_url"));
        }
        let chosen = match address {
            SetupAddress::Current => None,
            SetupAddress::Localhost => Some(DashboardAddress::Localhost),
            SetupAddress::Tailnet => Some(DashboardAddress::Tailnet),
            SetupAddress::Custom { hostname } => Some(DashboardAddress::Custom { hostname }),
        };
        if let Some(chosen) = chosen {
            self.choose_dashboard(chosen, &mut stored).await?;
        }
        if mcp_hostname != current.mcp_hostname {
            if current.mcp_hostname_pinned() {
                return Err(ApplicationError::IntegrationPinned("ingress.mcp_hostname"));
            }
            stored.mcp_hostname = mcp_hostname.clone();
        }
        let url = if current.public_url_pinned() {
            current.public_url.clone()
        } else {
            stored.origin().unwrap_or_else(|| self.localhost_url())
        };
        if url == current.public_url && mcp_hostname == current.mcp_hostname {
            return Ok(SetupAddressResult {
                url,
                restart: false,
                onboarding_url: None,
                setup_id: None,
            });
        }
        self.check_mcp_hostname(&url, mcp_hostname.clone())?;
        if mcp_hostname.is_some()
            && mcp_hostname != current.mcp_hostname
            && !self.store.settings().ingress.public
        {
            return Err(ApplicationError::SetupAddressNotReady(
                "Turn public traffic on in Routes before setting a public MCP hostname.",
            ));
        }
        let author = author.into();
        self.store.check_addresses(author.actor, &stored).await?;
        self.switch_addresses(author, auth, &stored, url).await
    }

    /// Checks that `address` can serve the dashboard now, and sets it as the
    /// dashboard's address in `stored`.
    ///
    /// # Errors
    /// Returns address-not-ready, hostname-conflict or DNS zone conflicts.
    pub(super) async fn choose_dashboard(
        &self,
        address: DashboardAddress,
        stored: &mut piqueld_store::Addresses,
    ) -> Result<(), ApplicationError> {
        (stored.dashboard_hostname, stored.public_url) = match address {
            DashboardAddress::Custom { hostname } => {
                self.check_custom_domain(&hostname).await?;
                (Some(hostname), None)
            }
            DashboardAddress::Localhost if self.listener().is_none() => {
                return Err(ApplicationError::SetupAddressNotReady(
                    "server.listen_mode is off, so nothing serves localhost. Set it to \"localhost\" in the configuration file and restart piqueld first.",
                ));
            }
            DashboardAddress::Localhost => (None, None),
            DashboardAddress::Tailnet => (None, Some(self.tailnet_origin()?)),
        };
        Ok(())
    }

    /// Checks the private listener and DNS zone before moving the dashboard.
    async fn check_custom_domain(&self, hostname: &Hostname) -> Result<(), ApplicationError> {
        let routes = self.setup_routes().await?;
        if !routes.private_ready {
            return Err(ApplicationError::SetupAddressNotReady(
                "Enable private routes and sign in the apps node before using a custom domain.",
            ));
        }
        let mut candidate = self.configuration()?.daemon.ingress.clone();
        candidate.private.dashboard_hostname = Some(hostname.clone());
        candidate
            .check_dashboard(routes.private.enabled)
            .map_err(ApplicationError::HostnameConflict)?;
        let ingress = self
            .ingress
            .as_ref()
            .ok_or(ApplicationError::ConfigurationUnavailable)?;
        ingress
            .check_dashboard_zone(hostname)
            .await
            .map_err(ApplicationError::DashboardZone)
    }

    /// The running tailnet node's HTTPS origin.
    fn tailnet_origin(&self) -> Result<String, ApplicationError> {
        let tailnet = self.tailnet_status();
        let Some(url) = tailnet.url.filter(|_| {
            tailnet.enabled && tailnet.healthy && tailnet.state == BackendState::Running
        }) else {
            return Err(ApplicationError::SetupAddressNotReady(
                "the tailnet node must be running with HTTPS before using its address",
            ));
        };
        Ok(piqueld_config::AuthConfig::canonical_origin(&url).map_err(AuthError::from)?)
    }

    /// Stages the rotated `setup-link` file for the dashboard at `url` before
    /// committing the stored `addresses`, rolling back the file if the
    /// database rejects the write, then clears setup sessions and requests a
    /// restart.
    async fn switch_addresses(
        &self,
        author: Author<'_>,
        auth: &Auth,
        addresses: &piqueld_store::Addresses,
        url: String,
    ) -> Result<SetupAddressResult, ApplicationError> {
        let rotated = RotatedSetupLink::generate(&url)?;
        let staged = auth.stage_setup_link(rotated.url.clone()).await?;
        let committed = self
            .store
            .set_addresses(author, addresses, Some(&rotated.secret_hash))
            .await;
        match committed {
            Ok(true) => {
                staged.commit().await;
                auth.clear_setup_sessions();
                self.request_restart();
                Ok(SetupAddressResult {
                    url,
                    restart: true,
                    onboarding_url: Some(rotated.url),
                    setup_id: Some(rotated.setup_id),
                })
            }
            Ok(false) => {
                staged.rollback().await;
                Err(AuthError::SetupCompleted.into())
            }
            Err(error) => {
                staged.rollback().await;
                Err(error.into())
            }
        }
    }
}
