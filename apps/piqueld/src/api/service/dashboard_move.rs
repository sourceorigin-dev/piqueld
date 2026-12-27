//! Moving the dashboard to another address once accounts exist, and rolling
//! back a move no administrator finished.
use super::{
    AddressSources, ApplicationError, ApplicationService, Author, StartupError,
    checks::CheckSettings,
};
use crate::auth::{Auth, AuthError, Identity};
use piqueld_config::{AuthConfig, ConfigError, DaemonConfig};
use piqueld_core::{
    ErrorChain as _,
    api::{
        DashboardAddress, DashboardMoveDependency, DashboardMovePlan, DashboardMoveStarted,
        DashboardRollback, PendingDashboardMove,
    },
};
use piqueld_store::{AuditRequest, Store};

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
    /// Returns a conflict when no move is pending, or when the next start
    /// would refuse the previous address, unless the configuration file sets
    /// another and piqueld answers there. Otherwise returns the store's
    /// refusal, or storage errors.
    pub async fn roll_back_dashboard_move(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<DashboardRollback, ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        if let Some(previous) = self.rollback_address().await? {
            let config = &self.configuration()?.daemon;
            match AddressSources::check_rollback(&self.store, config, previous).await {
                Ok(()) => {}
                Err(StartupError::Store(error)) => return Err(error.into()),
                Err(
                    error @ (StartupError::DashboardNodeOff(_)
                    | StartupError::PublicUrl(_)
                    | StartupError::Addresses(ConfigError::Invalid(_))),
                ) if self.addresses().public_url_pinned() => {
                    let url =
                        AuthConfig::validate_origin(&self.public_url).map_err(AuthError::from)?;
                    if let Err(reason) = CheckSettings::request_liveness(url).await {
                        return Err(ApplicationError::PinnedRollback {
                            reason: reason.chain(),
                            source: Box::new(error),
                        });
                    }
                }
                Err(error) => return Err(ApplicationError::RollbackAddress(Box::new(error))),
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
