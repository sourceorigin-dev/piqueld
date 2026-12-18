//! Moving the dashboard to another address once accounts exist.
use super::{ApplicationError, ApplicationService, Author, PublicHostname};
use crate::auth::{Auth, AuthError, Identity};
use piqueld_core::api::{
    DashboardAddress, DashboardMoveDependency, DashboardMovePlan, DashboardMoveStarted,
};
use piqueld_store::AuditRequest;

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
    /// there. Needs `settings:manage` and a recent passkey sign-in on an
    /// unscoped account credential.
    ///
    /// # Errors
    /// Returns pinned, restarting, address-not-ready, same-address or
    /// hostname conflicts, a reauthentication denial, or storage errors.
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
            .move_dashboard(author, &stored, &enrollment)
            .await?;
        self.request_restart();
        Ok(DashboardMoveStarted {
            plan,
            enrollment_url,
        })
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
        let mut stored = self.store.addresses().await?;
        self.choose_dashboard(address, &mut stored).await?;
        let to = stored.origin().unwrap_or_else(|| self.localhost_url());
        if to == current.public_url {
            return Err(ApplicationError::DashboardMove(
                "The dashboard is already at this address.",
            ));
        }
        for hostname in [PublicHostname::Mcp, PublicHostname::Webhooks] {
            let (taken, _) = hostname.read(&current);
            self.check_hostname(&to, hostname, taken.clone())?;
        }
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
