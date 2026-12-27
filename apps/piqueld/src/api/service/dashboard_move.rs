//! Moving the dashboard to another address once accounts exist, and rolling
//! back a move no administrator finished.
use super::{
    AddressSources, ApplicationError, ApplicationService, Author, StartupError,
    checks::CHECK_TIMEOUT,
};
use crate::auth::{Auth, AuthError, Identity};
use piqueld_config::{AuthConfig, DaemonConfig};
use piqueld_core::{
    ErrorChain as _,
    api::{
        DashboardAddress, DashboardMoveDependency, DashboardMovePlan, DashboardMoveStarted,
        DashboardRollback, PendingDashboardMove,
    },
    manifest::Hostname,
};
use piqueld_store::{AuditRequest, Store};
use std::net::IpAddr;
use thiserror::Error;

/// Why piqueld can't confirm that it serves the dashboard at the address the
/// configuration file sets.
#[derive(Debug, Error)]
pub enum UnconfirmedDashboard {
    /// The next start would refuse the address.
    #[error("{0}")]
    Start(#[source] Box<StartupError>),
    /// What serves the address isn't ready.
    #[error("{0}")]
    NotReady(#[source] Box<ApplicationError>),
    /// Nothing piqueld runs has the address, such as when a reverse proxy
    /// does, or the tailnet node that has it is off.
    #[error(
        "nothing piqueld runs serves it. Turn on the localhost listener, tailnet node or private gateway that has this address. piqueld can't check anything else, such as your own reverse proxy"
    )]
    Elsewhere,
    /// The private gateway holds no certificate for the address that is
    /// still valid.
    #[error("the private gateway has no valid certificate for it, and `piquelctl status` says why")]
    Certificate,
    /// The address's DNS records couldn't be looked up.
    #[error("its DNS records couldn't be looked up from this host")]
    Lookup(#[source] std::io::Error),
    /// The address's DNS records don't point at the apps node.
    #[error("its DNS records don't point at the apps node's tailnet addresses")]
    Records,
}

impl ApplicationService {
    /// Checks moving the dashboard to `address` as `actor`, as
    /// [`Self::move_dashboard`] would, and says what it involves, writing
    /// nothing.
    ///
    /// # Errors
    /// As [`Self::move_dashboard`].
    pub async fn check_dashboard_move(
        &self,
        actor: piqueld_store::Actor<'_>,
        address: DashboardAddress,
    ) -> Result<DashboardMovePlan, ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        let (stored, plan) = self.plan_dashboard_move(address).await?;
        self.store.check_addresses(actor, &stored).await?;
        Ok(plan)
    }

    /// Moves the dashboard to `address`: saves it, issues `identity`'s
    /// account an enrollment link at the new address, and restarts piqueld
    /// there. The move stays pending until an administrator proves a passkey
    /// there, or [`Self::roll_back_dashboard_move`]. Needs `settings:manage`
    /// and a recent passkey sign-in on an unscoped account credential.
    ///
    /// # Errors
    /// Returns pinned, restarting, address-not-ready, same-address,
    /// move-pending or hostname conflicts, a reauthentication denial, or
    /// storage errors.
    pub async fn move_dashboard(
        &self,
        identity: &Identity,
        request: Option<&AuditRequest>,
        address: DashboardAddress,
    ) -> Result<DashboardMoveStarted, ApplicationError> {
        if identity.user().is_none() {
            return Err(ApplicationError::DashboardMove(
                "Move the dashboard signed in with an account, which gets a passkey at the new address.",
            ));
        }
        let caller = identity.caller()?;
        identity.require_fresh()?;
        let _applying = self.addresses_applying.lock().await;
        let (stored, plan) = self.plan_dashboard_move(address).await?;
        let (enrollment, enrollment_url) = Auth::enrollment_at(&plan.to)?;
        let author = Author {
            actor: caller,
            request,
        };
        self.store
            .move_dashboard(author, &stored, &plan.to, &enrollment)
            .await?;
        self.request_restart();
        Ok(DashboardMoveStarted {
            plan,
            enrollment_url,
        })
    }

    /// The dashboard move waiting for an administrator to sign in at the new
    /// address, if any.
    pub(super) async fn pending_dashboard_move(
        &self,
    ) -> Result<Option<PendingDashboardMove>, ApplicationError> {
        let moved = self.store.dashboard_move().await?;
        Ok(moved.map(|moved| PendingDashboardMove {
            from: self.origin_of(&moved.previous),
            to: moved.destination,
            started_at_ms: moved.started_at_ms,
        }))
    }

    /// Restores the dashboard address the pending move replaced, revoking its
    /// enrollment link, and restarts piqueld there unless the configuration
    /// file sets the address.
    ///
    /// # Errors
    /// Returns a conflict when no move is pending; when the next start would
    /// refuse the previous address; or, while the configuration file sets the
    /// address, when [`Self::check_pinned_dashboard`] can't confirm that one.
    /// Otherwise returns the store's refusal, or storage errors.
    pub async fn roll_back_dashboard_move(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<DashboardRollback, ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        if let Some(previous) = self.rollback_address().await? {
            let config = &self.configuration()?.daemon;
            if self.addresses().public_url_pinned() {
                self.check_pinned_dashboard(config).await?;
            } else {
                AddressSources::check_rollback(&self.store, config, previous)
                    .await
                    .map_err(|error| match error {
                        StartupError::Store(error) => error.into(),
                        error => ApplicationError::RollbackAddress(Box::new(error)),
                    })?;
            }
        }
        let moved = self
            .store
            .roll_back_dashboard_move(author, "requested by the host operator")
            .await?
            .ok_or(ApplicationError::DashboardMove(
                "No dashboard move is pending: none was made, or an administrator already signed in at the new address.",
            ))?;
        let restart = !self.addresses().public_url_pinned();
        if restart {
            self.request_restart();
        }
        Ok(DashboardRollback {
            to: self.origin_of(&moved.previous),
            from: moved.destination,
            restart,
        })
    }

    /// Checks that the next start would serve the dashboard at the address
    /// `config`'s file sets, and that piqueld serves it there now: on its
    /// localhost listener, its running tailnet node, or its private gateway,
    /// with a valid certificate and DNS records pointing at the apps node.
    ///
    /// # Errors
    /// Returns [`ApplicationError::PinnedRollback`] for an address it can't
    /// confirm, or storage errors.
    async fn check_pinned_dashboard(&self, config: &DaemonConfig) -> Result<(), ApplicationError> {
        let refuse = |source| ApplicationError::PinnedRollback {
            address: config.public_url().into_owned(),
            source,
        };
        let origin = AddressSources::check_dashboard(&self.store, config)
            .await
            .map_err(|error| match error {
                StartupError::Store(error) => error.into(),
                error => refuse(UnconfirmedDashboard::Start(Box::new(error))),
            })?;
        let gateway = (config.ingress.private.dashboard_hostname.as_ref())
            .filter(|hostname| origin == format!("https://{hostname}"));
        let localhost = AuthConfig::canonical_origin(&self.localhost_url());
        let address = if let Some(hostname) = gateway {
            DashboardAddress::Custom {
                hostname: hostname.clone(),
            }
        } else if localhost.is_ok_and(|localhost| localhost == origin) {
            DashboardAddress::Localhost
        } else if self.tailnet_status().url.as_ref() == Some(&origin) {
            DashboardAddress::Tailnet
        } else {
            return Err(refuse(UnconfirmedDashboard::Elsewhere));
        };
        self.choose_dashboard(address, &mut piqueld_store::Addresses::default())
            .await
            .map_err(|error| match error {
                error @ ApplicationError::Store(_) => error,
                error => refuse(UnconfirmedDashboard::NotReady(Box::new(error))),
            })?;
        if let Some(hostname) = gateway {
            self.check_gateway_hostname(hostname)
                .await
                .map_err(refuse)?;
        }
        Ok(())
    }

    /// Checks that the private gateway has a valid certificate for
    /// `hostname`, and that its DNS records, as this host resolves them,
    /// point at the apps node.
    async fn check_gateway_hostname(
        &self,
        hostname: &Hostname,
    ) -> Result<(), UnconfirmedDashboard> {
        let certificates = match &self.ingress {
            Some(ingress) => ingress.dns_status().await.certificates,
            None => Vec::new(),
        };
        let now = piqueld_store::now_ms();
        if !certificates.iter().any(|certificate| {
            certificate.expires_at_ms.is_some_and(|expiry| expiry > now)
                && (certificate.hostnames.iter()).any(|name| name == hostname.as_str())
        }) {
            return Err(UnconfirmedDashboard::Certificate);
        }
        let resolved: Vec<IpAddr> = tokio::time::timeout(
            CHECK_TIMEOUT,
            tokio::net::lookup_host((hostname.as_str(), 443)),
        )
        .await
        .map_err(std::io::Error::from)
        .flatten()
        .map_err(UnconfirmedDashboard::Lookup)?
        .map(|address| address.ip())
        .collect();
        let node = self.ingress_status().await.private.addresses;
        let at_node = |ip: &IpAddr| node.iter().any(|address| address.parse() == Ok(*ip));
        if resolved.is_empty() || !resolved.iter().all(at_node) {
            return Err(UnconfirmedDashboard::Records);
        }
        Ok(())
    }

    /// Rolls back the pending dashboard move, if any, in `config`'s database
    /// after a start failed for `reason`, which the security event gives. The
    /// next start serves the previous address, unless the configuration file
    /// sets one. The move stays pending when that start would fail anyway.
    /// `config` is the one [`Self::start`] was given, before it applied the
    /// stored addresses.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn abandon_dashboard_move(
        config: &DaemonConfig,
        reason: &str,
    ) -> Result<(), piqueld_store::StoreError> {
        let store = Store::open(config.server.database_path()).await?;
        store.configure_settings(config.settings.clone(), config.requirements());
        if let Some(moved) = store.dashboard_move().await?
            && let Err(error) =
                AddressSources::serve_dashboard(&store, config, moved.previous).await
        {
            tracing::error!(error = %error.chain_line(), destination = %moved.destination, "keeping the pending dashboard move: piqueld wouldn't start after rolling it back either");
            return Ok(());
        }
        let reason = format!("piqueld failed to start there: {reason}");
        if let Some(moved) = store
            .roll_back_dashboard_move(piqueld_store::Actor::Daemon, &reason)
            .await?
        {
            tracing::error!(destination = %moved.destination, "rolled back the pending dashboard move; the next start serves the previous address");
        }
        Ok(())
    }

    /// The dashboard address a rollback of the pending move would restore, or
    /// `None` when no move is pending.
    pub(super) async fn rollback_address(
        &self,
    ) -> Result<Option<piqueld_store::Addresses>, ApplicationError> {
        let moved = self.store.dashboard_move().await?;
        Ok(moved.map(|moved| moved.previous))
    }

    /// The dashboard origin `stored` chooses, or localhost's when it chooses
    /// none.
    fn origin_of(&self, stored: &piqueld_store::Addresses) -> String {
        stored.origin().unwrap_or_else(|| self.localhost_url())
    }

    /// Checks that the dashboard can move to `address` now, and returns the
    /// stored addresses with it and what the move involves.
    async fn plan_dashboard_move(
        &self,
        address: DashboardAddress,
    ) -> Result<(piqueld_store::Addresses, DashboardMovePlan), ApplicationError> {
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        if !self.store.auth_initialized().await? {
            return Err(AuthError::SetupPending.into());
        }
        let current = self.addresses();
        if current.public_url_pinned() {
            return Err(ApplicationError::IntegrationPinned("auth.public_url"));
        }
        if self.store.dashboard_move().await?.is_some() {
            return Err(ApplicationError::DashboardMove(
                "A dashboard move is already pending. Sign in at its new address as an administrator to finish it, or roll it back on the host with `piquelctl addresses rollback`.",
            ));
        }
        let mut stored = self.store.addresses().await?;
        self.choose_dashboard(address, &mut stored).await?;
        let origin = |url: &str| AuthConfig::canonical_origin(url).map_err(AuthError::from);
        let to = origin(&self.origin_of(&stored))?;
        if to == origin(&current.public_url)? {
            return Err(ApplicationError::DashboardMove(
                "The dashboard is already at this address.",
            ));
        }
        self.check_dashboard_origin(&to)?;
        let mut dependencies = vec![DashboardMoveDependency::Sessions];
        if current.mcp_hostname.is_none() {
            dependencies.push(DashboardMoveDependency::McpAtDashboard);
        }
        if self.github_app.is_pinned() || self.store.github_app().await?.is_some() {
            dependencies.push(DashboardMoveDependency::GithubApp);
        }
        let plan = DashboardMovePlan {
            from: current.public_url,
            to,
            accounts: self.store.usernames().await?,
            dependencies,
        };
        Ok((stored, plan))
    }
}
