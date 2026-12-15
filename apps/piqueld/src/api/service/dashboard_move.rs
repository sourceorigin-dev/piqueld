//! Moving the dashboard to another address once accounts exist: checking
//! and starting a move, confirming it from the new address, rolling it back,
//! and moving back on its own when nobody confirms it in time.
use super::{ApplicationError, ApplicationService, Author, PublicHostname};
use crate::auth::{Auth, AuthError, Identity};
use piqueld_core::api::{
    DashboardAddress, DashboardMove, DashboardMoveDependency, DashboardMovePlan,
    DashboardMoveRollback, DashboardMoveStarted, DashboardMoveState, DashboardMoveStatus,
};
use piqueld_store::{AuditRequest, NewDashboardMove, StoreError, now_secs};
use tokio_util::sync::CancellationToken;

/// Seconds a dashboard move has to be confirmed from the new address in.
const CONFIRM_WITHIN: i64 = 3600;
/// Seconds the prior address stays restorable once a move is confirmed.
const ROLLBACK_WITHIN: i64 = 7 * 86_400;

impl ApplicationService {
    /// The dashboard's origin, whether the configuration file pins it, and
    /// the live move with each account's passkeys at the new address.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn dashboard_move_status(&self) -> Result<DashboardMoveStatus, ApplicationError> {
        let current = match self.store.dashboard_move().await? {
            Some(live) => Some(self.dashboard_move_view(live).await?),
            None => None,
        };
        Ok(DashboardMoveStatus {
            public_url: self.public_url.clone(),
            pinned: self.addresses().public_url_pinned(),
            current,
        })
    }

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
    /// there. The move stays pending until an account confirms it from the
    /// new address, and piqueld moves back on its own after
    /// [`CONFIRM_WITHIN`]. Needs `settings:manage` and a recent passkey
    /// sign-in on an unscoped account credential.
    ///
    /// # Errors
    /// Returns pinned, restarting, pending-move, address-not-ready or
    /// hostname conflicts, a reauthentication denial, or storage errors.
    pub async fn move_dashboard(
        &self,
        identity: &Identity,
        request: Option<&AuditRequest>,
        address: DashboardAddress,
    ) -> Result<DashboardMoveStarted, ApplicationError> {
        if identity.user().is_none() {
            return Err(ApplicationError::DashboardMove(
                "Move the dashboard signed in with an account, which gets a passkey at the new address; the host operator can only roll a move back.",
            ));
        }
        let caller = identity.caller()?;
        identity.require_fresh()?;
        let _applying = self.addresses_applying.lock().await;
        let (stored, plan) = self.plan_dashboard_move(address).await?;
        let (enrollment, enrollment_url) = Auth::enrollment_at(&plan.origin)?;
        let staged = NewDashboardMove {
            addresses: &stored,
            prior_origin: &plan.prior_origin,
            origin: &plan.origin,
            enrollment: &enrollment,
            confirm_within: CONFIRM_WITHIN,
            rollback_within: ROLLBACK_WITHIN,
        };
        let author = Author {
            actor: caller,
            request,
        };
        let confirm_by = self
            .store
            .stage_dashboard_move(author, staged)
            .await
            .map_err(Self::pending_move)?;
        self.request_restart();
        Ok(DashboardMoveStarted {
            plan,
            enrollment_url,
            confirm_by,
        })
    }

    /// Confirms the pending move from its new address. Needs
    /// `settings:manage` and a passkey sign-in on this account since piqueld
    /// started at the new address. The prior address stays restorable for
    /// [`ROLLBACK_WITHIN`].
    ///
    /// # Errors
    /// Returns a conflict without a pending move or while piqueld doesn't
    /// serve its new address yet, a reauthentication denial, or storage
    /// errors.
    pub async fn confirm_dashboard_move(
        &self,
        identity: &Identity,
        request: Option<&AuditRequest>,
    ) -> Result<DashboardMove, ApplicationError> {
        const NOT_PENDING: ApplicationError =
            ApplicationError::DashboardMove("No dashboard move is waiting for confirmation.");
        let caller = identity.caller()?;
        let _applying = self.addresses_applying.lock().await;
        let live = self.store.dashboard_move().await?;
        let live = live.filter(piqueld_store::DashboardMove::pending);
        if live.is_none_or(|live| live.origin != self.public_url) {
            return Err(NOT_PENDING);
        }
        let author = Author {
            actor: caller,
            request,
        };
        let confirmed = self
            .store
            .confirm_dashboard_move(author, self.started_at)
            .await
            .map_err(|error| match error {
                StoreError::NotFound => NOT_PENDING,
                error => error.into(),
            })?;
        self.dashboard_move_view(confirmed).await
    }

    /// Rolls the live move back to its prior address and restarts piqueld
    /// there, pending or confirmed. Needs `settings:manage`; the host
    /// operator can roll back over the Unix socket without signing in.
    ///
    /// # Errors
    /// Returns a conflict without a live move, while piqueld restarts, or
    /// when nothing serves the prior address any more, or storage errors.
    pub async fn roll_back_dashboard_move(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<DashboardMoveRollback, ApplicationError> {
        const NONE: ApplicationError =
            ApplicationError::DashboardMove("No dashboard move can be rolled back.");
        let _applying = self.addresses_applying.lock().await;
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        let live = self.store.dashboard_move().await?.ok_or(NONE)?;
        self.check_prior(&live).await?;
        let rolled_back = self
            .store
            .roll_back_dashboard_move(author)
            .await
            .map_err(|error| match error {
                StoreError::NotFound => NONE,
                error => error.into(),
            })?;
        self.request_restart();
        Ok(DashboardMoveRollback {
            origin: rolled_back.prior_origin,
        })
    }

    /// Waits for a pending move's deadline, then, unless it was confirmed,
    /// moves the dashboard back and restarts piqueld. Returns once nothing is
    /// pending, or when `cancellation` fires.
    pub(super) async fn watch_dashboard_move(&self, cancellation: CancellationToken) {
        let deadline = match self.store.dashboard_move().await {
            Ok(Some(live)) if live.pending() => live.confirm_by,
            Ok(_) => return,
            Err(error) => {
                log_error!(ERROR, error, "failed to read the dashboard move");
                return;
            }
        };
        let wait = u64::try_from(deadline - now_secs()).unwrap_or(0);
        tokio::select! {
            () = cancellation.cancelled() => return,
            () = piqueld_core::wait::pause(std::time::Duration::from_secs(wait)) => {}
        }
        let _applying = self.addresses_applying.lock().await;
        match self.store.expire_dashboard_move().await {
            Ok(Some(expired)) => {
                tracing::warn!(origin = %expired.origin, prior = %expired.prior_origin, "the dashboard move was not confirmed in time; moving back");
                self.request_restart();
            }
            Ok(None) => {}
            Err(error) => log_error!(ERROR, error, "failed to roll back the dashboard move"),
        }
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
        if self
            .store
            .dashboard_move()
            .await?
            .is_some_and(|live| live.pending())
        {
            return Err(Self::pending_move(StoreError::AlreadyExists));
        }
        let mut stored = self.store.addresses().await?;
        self.choose_dashboard(address, &mut stored).await?;
        let origin = stored.origin().unwrap_or_else(|| self.localhost_url());
        if origin == current.public_url {
            return Err(ApplicationError::DashboardMove(
                "The dashboard is already at this address.",
            ));
        }
        for hostname in [PublicHostname::Mcp, PublicHostname::Webhooks] {
            let (taken, _) = hostname.read(&current);
            self.check_hostname(&origin, hostname, taken.clone())?;
        }
        let mut dependencies = vec![DashboardMoveDependency::Sessions];
        if current.mcp_hostname.is_none() {
            dependencies.push(DashboardMoveDependency::McpAtDashboard);
        }
        if self.store.github_app().await?.is_some() {
            dependencies.push(DashboardMoveDependency::GithubApp);
        }
        let plan = DashboardMovePlan {
            prior_origin: current.public_url,
            origin,
            accounts: self.store.dashboard_move_accounts(None).await?,
            dependencies,
            confirm_within_secs: CONFIRM_WITHIN,
            rollback_within_secs: ROLLBACK_WITHIN,
        };
        Ok((stored, plan))
    }

    /// Checks that `live`'s prior address can serve the dashboard again, as
    /// moving there would.
    async fn check_prior(
        &self,
        live: &piqueld_store::DashboardMove,
    ) -> Result<(), ApplicationError> {
        let address = match (&live.prior.dashboard_hostname, &live.prior.public_url) {
            (Some(hostname), _) => DashboardAddress::Custom {
                hostname: hostname.clone(),
            },
            (None, Some(_)) => DashboardAddress::Tailnet,
            (None, None) => DashboardAddress::Localhost,
        };
        self.choose_dashboard(address, &mut live.prior.clone())
            .await
    }

    /// `live` as the API reports it, with each account's passkeys added since
    /// it started.
    async fn dashboard_move_view(
        &self,
        live: piqueld_store::DashboardMove,
    ) -> Result<DashboardMove, ApplicationError> {
        let accounts = self
            .store
            .dashboard_move_accounts(Some(live.staged_at))
            .await?;
        let initiator = live.initiator.as_deref().and_then(|id| {
            accounts
                .iter()
                .find(|account| account.id == id)
                .map(|account| account.username.clone())
        });
        let state = match live.confirmed_at {
            None => DashboardMoveState::Pending {
                confirm_by: live.confirm_by,
            },
            Some(confirmed_at) => DashboardMoveState::Confirmed {
                confirmed_at,
                rollback_until: live.rollback_until,
            },
        };
        Ok(DashboardMove {
            prior_origin: live.prior_origin,
            origin: live.origin,
            state,
            staged_at: live.staged_at,
            initiator,
            accounts,
        })
    }

    /// The conflict for another move pending, from the store's
    /// `AlreadyExists`; other errors as they are.
    fn pending_move(error: StoreError) -> ApplicationError {
        match error {
            StoreError::AlreadyExists => ApplicationError::DashboardMove(
                "A dashboard move is pending: confirm it from the new address or roll it back first.",
            ),
            error => error.into(),
        }
    }
}
