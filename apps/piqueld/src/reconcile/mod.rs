//! Docker-backed runtime preparation and durable reconciliation.

use crate::operations::OperationError;
use piqueld_core::{
    ApiErrorCode, Plan, PlanDiagnostic, PlanRequest,
    planner::ActionKind,
    resource::{APPLICATION_LABEL, Convergence},
};
use piqueld_docker::{DockerApi, DockerError};
use piqueld_store::{
    ApplicationState, Operation, OperationKind, OperationState, Store, StoreError,
    StoredEnvironment,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// [`RetryPolicy::default`]'s delay before the first retry.
const DEFAULT_INITIAL_DELAY: Duration = Duration::from_millis(100);
/// [`RetryPolicy::default`]'s longest delay between retries.
const DEFAULT_MAX_DELAY: Duration = Duration::from_secs(2);

/// Executes durable operations against `Docker` and `SQLite`.
pub struct Controller<D> {
    /// Docker client with concurrency limits shared by API observation and preview.
    docker: Arc<piqueld_docker::LimitedDocker<D>>,
    /// Serializes plan-action Docker mutations across applications (operation
    /// execution and active-target repair), so each journaled request is checked
    /// against the latest operation. Secret deletion takes it too, through
    /// `RuntimeBoundary::lock_mutations`.
    mutations: Arc<tokio::sync::Mutex<()>>,
    /// Deadline for resolving images, building sources, and fetching
    /// manifests, when fixed (see [`Self::with_prepare_timeout`]); otherwise
    /// `reconciliation.prepare_timeout_seconds` (see [`Self::prepare_timeout`]).
    prepare_timeout: Option<Duration>,
    /// Database holding intent, operations and the journal.
    store: Arc<Store>,
    /// The Git checkouts and local snapshots deployments build from.
    sources: Arc<crate::git::Sources>,
    /// Managed ingress; without it, routes are staged and acknowledged directly.
    ingress: Option<Arc<crate::ingress::Ingress>>,
    /// Delays between retries of failed operations.
    retry: RetryPolicy,
    /// Image cleanup, and the lock operations hold against it.
    images: images::ImageRetention,
    /// Asks the coordinator for a full scan now, so environments linked to
    /// one whose links changed replan within seconds rather than at the next
    /// scan interval, as do environments granted or revoked telemetry, and
    /// an environment whose port grants changed while it was scanned.
    relink: Arc<Notify>,
    /// Telemetry receivers' sockets; without them, none is mounted. Their
    /// directories are created and removed under `mutations`, so cleanup
    /// never removes one a service update is about to mount.
    sockets: Option<crate::telemetry::Sockets>,
}

impl<D> Controller<D> {
    /// Creates a controller with the default retry policy, running as many
    /// image builds at once as `build.parallel` says now;
    /// [`Self::run_build_limit`] follows its changes.
    #[must_use]
    pub fn new(docker: Arc<D>, store: Arc<Store>, sources: Arc<crate::git::Sources>) -> Self {
        Self {
            docker: Arc::new(piqueld_docker::LimitedDocker::new(
                docker,
                store.settings().build.parallel(),
            )),
            mutations: Arc::default(),
            prepare_timeout: None,
            store,
            sources,
            ingress: None,
            retry: RetryPolicy::default(),
            images: images::ImageRetention::default(),
            relink: Arc::new(Notify::new()),
            sockets: None,
        }
    }

    /// Mounts telemetry receivers' sockets from `sockets`.
    #[must_use]
    pub fn with_telemetry(mut self, sockets: Option<crate::telemetry::Sockets>) -> Self {
        self.sockets = sockets;
        self
    }

    /// Attaches installation-owned ingress without coupling its process lifetime.
    #[must_use]
    pub fn with_ingress(mut self, ingress: Arc<crate::ingress::Ingress>) -> Self {
        self.ingress = Some(ingress);
        self
    }

    /// Whether route intent should be projected onto runtime networks.
    fn ingress_enabled(&self) -> bool {
        self.ingress
            .as_ref()
            .is_some_and(|ingress| ingress.enabled())
    }

    /// `target` as reconciliation plans it against `observed`: with the
    /// ingress networks its routes and the `accepted` ones need, the links
    /// it takes part in, the host ports its environment is granted, its
    /// telemetry socket while its environment is granted telemetry, whose
    /// directory the service update creates, and no replicas while
    /// `stopped`. Prepared targets never carry any of them.
    async fn runtime_target(
        &self,
        target: &piqueld_core::ResolvedApplication,
        accepted: &[piqueld_core::manifest::ValidatedRoute],
        observed: &piqueld_core::ObservedApplication,
        stopped: bool,
    ) -> Result<piqueld_core::ResolvedApplication, StoreError> {
        let linked = self
            .store
            .with_links(
                target
                    .clone()
                    .with_ingress_routes(self.ingress_enabled(), accepted)
                    .with_stopped(stopped)
                    .with_published_ports(&self.store.granted_ports(&target.id).await?),
                observed,
            )
            .await?;
        let Some(sockets) = &self.sockets else {
            return Ok(linked);
        };
        let granted = self.store.telemetry_granted(&target.id).await?;
        Ok(sockets.project(linked, granted))
    }

    /// Runs as many image builds at once as `build.parallel` says, and
    /// follows each change until cancelled. Running builds are never
    /// interrupted: a lower limit applies as they finish.
    pub async fn run_build_limit(&self, cancellation: CancellationToken) {
        let mut settings = self.store.settings_changes();
        loop {
            let parallel = settings.borrow_and_update().effective().build.parallel();
            self.docker.set_builds(parallel);
            tokio::select! {
                () = cancellation.cancelled() => return,
                changed = settings.changed() => if changed.is_err() {
                    return;
                },
            }
        }
    }

    /// Fixes the complete image-preparation deadline, which otherwise
    /// follows `reconciliation.prepare_timeout_seconds`.
    #[must_use]
    pub fn with_prepare_timeout(mut self, timeout: Duration) -> Self {
        self.prepare_timeout = Some(timeout);
        self
    }

    /// The image-preparation deadline in effect now.
    fn prepare_timeout(&self) -> Duration {
        self.prepare_timeout
            .unwrap_or_else(|| self.store.settings().reconciliation.prepare_timeout())
    }

    /// How long an operation waits without a service converging, in effect
    /// now.
    fn convergence_timeout(&self) -> Duration {
        self.retry
            .convergence_timeout
            .unwrap_or_else(|| self.store.settings().reconciliation.convergence_timeout())
    }

    /// Replaces the retry policy used by this controller.
    ///
    /// # Panics
    /// Panics when the policy has no attempts or its initial delay exceeds its
    /// maximum delay.
    #[must_use]
    #[expect(
        clippy::panic,
        reason = "An invalid retry policy is a programming error, as the docs say."
    )]
    pub fn with_retry_policy(mut self, retry: RetryPolicy) -> Self {
        if let Err(error) = retry.validate() {
            panic!("invalid retry policy: {error}");
        }
        self.retry = retry;
        self
    }

    /// The request removing every resource of environment `id`.
    fn delete_request(&self, id: &piqueld_core::EnvironmentId) -> PlanRequest {
        PlanRequest::Delete {
            environment_id: id.clone(),
            instance_id: self.store.instance_id().clone(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
/// Retry and convergence timing for operation execution.
pub struct RetryPolicy {
    /// Maximum number of attempts for a retryable action.
    pub attempts: u32,
    /// Delay before the first retry.
    pub initial_delay: Duration,
    /// Upper bound for exponential retry delay.
    pub max_delay: Duration,
    /// Maximum time an operation waits without a service converging, when
    /// fixed; `None` follows `reconciliation.convergence_timeout_seconds`.
    pub convergence_timeout: Option<Duration>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
/// Invalid retry-policy configuration.
pub enum RetryPolicyError {
    /// At least one operation attempt is required.
    #[error("retry policy attempts must be greater than zero")]
    ZeroAttempts,
    /// The first retry delay cannot exceed the configured maximum delay.
    #[error("retry policy initial_delay must not exceed max_delay")]
    InitialDelayExceedsMax,
}

impl RetryPolicy {
    /// Validates the policy before it is installed on a reconciler.
    ///
    /// # Errors
    /// Returns an error when no attempts are configured or the initial delay
    /// exceeds the maximum delay.
    pub fn validate(self) -> Result<(), RetryPolicyError> {
        if self.attempts == 0 {
            return Err(RetryPolicyError::ZeroAttempts);
        }
        if self.initial_delay > self.max_delay {
            return Err(RetryPolicyError::InitialDelayExceedsMax);
        }
        Ok(())
    }
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            attempts: 4,
            initial_delay: DEFAULT_INITIAL_DELAY,
            max_delay: DEFAULT_MAX_DELAY,
            convergence_timeout: None,
        }
    }
}

impl<D: DockerApi> Controller<D> {
    /// Shares the controller's I/O limits with API observation and preview.
    #[must_use]
    pub fn runtime(&self, wake: Arc<Notify>) -> Arc<dyn crate::application::RuntimeBoundary> {
        Arc::new(
            self.application_runtime(wake)
                .with_rescan(Arc::clone(&self.relink)),
        )
    }

    /// A runtime boundary sharing the controller's Docker client, sources,
    /// limits and locks, which notifies `wake` to ask the reconciler for a
    /// scan.
    fn application_runtime(
        &self,
        wake: Arc<Notify>,
    ) -> crate::application::ApplicationRuntime<piqueld_docker::LimitedDocker<D>> {
        crate::application::ApplicationRuntime::new(
            Arc::clone(&self.docker),
            &self.store,
            &self.sources,
            wake,
            self.prepare_timeout,
            self.images_lock(),
            Arc::clone(&self.mutations),
        )
    }
}

/// Why a plan is blocked: its first recognized blocking diagnostic, in
/// priority order. A failed service update keeps its diagnostic, whose
/// message says which service failed and why.
#[derive(Clone, Copy)]
enum BlockedPlan<'a> {
    /// A service name collides with one this installation does not own.
    OwnershipConflict,
    /// A service's configuration changed in a way Docker cannot update in place.
    ImmutableConfiguration,
    /// A service update failed; the diagnostic says which and why.
    ServiceUpdateFailed(&'a PlanDiagnostic),
    /// A blocking diagnostic with no recognized code.
    Unclassified,
}

impl<'a> BlockedPlan<'a> {
    /// Classifies a blocked `plan`: ownership first, then immutable
    /// configuration, then a failed service update.
    fn of(plan: &'a Plan) -> Self {
        let find = |code: ApiErrorCode| {
            plan.diagnostics
                .iter()
                .find(|diagnostic| diagnostic.code == code)
        };
        if find(ApiErrorCode::UnownedNameCollision).is_some() {
            Self::OwnershipConflict
        } else if find(ApiErrorCode::ImmutableConfigurationDrift).is_some() {
            Self::ImmutableConfiguration
        } else if let Some(diagnostic) = find(ApiErrorCode::ServiceUpdateFailed) {
            Self::ServiceUpdateFailed(diagnostic)
        } else {
            Self::Unclassified
        }
    }

    /// The error failing an operation whose plan is blocked, whose message is
    /// also the environment's status message while the plan stays blocked.
    fn error(self) -> OperationError {
        match self {
            Self::OwnershipConflict => OperationError::OwnershipConflict,
            Self::ImmutableConfiguration => OperationError::DockerConfigurationConflict,
            Self::ServiceUpdateFailed(diagnostic) => {
                OperationError::ServiceUpdateFailed(diagnostic.message.clone())
            }
            Self::Unclassified => {
                OperationError::PlanBlocked("an unclassified blocking diagnostic")
            }
        }
    }
}

mod actions;
mod controller;
mod coordinator;
mod deployment;
mod images;
pub use images::ImagesInUse;
mod jobs;
mod links;
mod rollback;
pub(crate) use rollback::RollbackError;
mod volumes;
