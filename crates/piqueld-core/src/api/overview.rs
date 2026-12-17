//! The instance inventory and changes in progress.

use crate::{ApplicationId, EnvironmentId, OperationKind, OperationState};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// One snapshot of the applications the caller may read.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct Overview {
    /// Snapshot time in Unix milliseconds.
    pub as_of_ms: i64,
    /// Applications, including those without environments.
    pub applications: i64,
    /// Regular environments, excluding previews.
    pub environments: i64,
    /// Preview environments.
    pub previews: i64,
    /// Healthy replicas across fresh observations, absent when there are none.
    pub healthy_replicas: Option<i64>,
    /// Desired replicas in the same observations.
    pub desired_replicas: Option<i64>,
    /// Environments and previews without a replica observation.
    pub missing_observations: i64,
    /// Observations too old to include in replica totals.
    pub stale_observations: i64,
    /// Observations before this Unix millisecond are stale.
    pub fresh_since_ms: i64,
    /// Oldest available replica observation in Unix milliseconds, including stale ones.
    pub oldest_observation_ms: Option<i64>,
    /// Newest available replica observation in Unix milliseconds.
    pub newest_observation_ms: Option<i64>,
    /// All requested and running operations.
    pub active_count: i64,
    /// Up to 50 active changes, newest first.
    pub active: Vec<ActiveChange>,
    /// Unresolved findings across all readable environments and previews.
    pub problem_count: i64,
    /// Up to 50 findings, deployment failures first, then newest observations.
    pub problems: Vec<Problem>,
}

/// A change in progress and the revisions known at the time of the snapshot.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct ActiveChange {
    /// Application to inspect.
    pub application_id: ApplicationId,
    /// Application name.
    pub application: String,
    /// Environment or preview to inspect.
    pub environment_id: EnvironmentId,
    /// Environment name or preview slug.
    pub environment: String,
    /// Whether this change affects a preview.
    pub preview: bool,
    /// Operation to follow.
    pub operation_id: String,
    /// Requested change.
    pub kind: OperationKind,
    /// Whether the change is waiting or running.
    pub state: OperationState,
    /// Attempt number, zero before the first attempt.
    pub attempt: u64,
    /// Last operation update in Unix milliseconds.
    pub updated_at_ms: i64,
    /// Currently published deployment, even while it is converging.
    pub current_deployment_id: Option<String>,
    /// Application revision of the published deployment.
    pub current_generation: Option<u64>,
    /// Application revision the operation targets.
    pub target_generation: u64,
    /// Manifest commit of the published deployment, when recorded.
    pub current_git_sha: Option<String>,
    /// Manifest commit of the requested deployment, when recorded.
    pub target_git_sha: Option<String>,
}

crate::names::string_enum! {
    #[serde]
    /// What needs attention, independently for each environment.
    pub enum ProblemKind {
        /// The last completed deployment outcome was a failure.
        DeploymentFailed => "deployment_failed",
        /// Reconciliation is degraded or failed, or a deletion is retrying after an error.
        EnvironmentFailed => "environment_failed",
        /// A fresh scan found degraded or missing services.
        Unhealthy => "unhealthy",
        /// The last replica observation is too old to assess health.
        Stale => "stale",
        /// A requested or running change has taken at least five minutes.
        LongRunning => "long_running",
    }
}

impl ProblemKind {
    /// Short label for a finding in the overview.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::DeploymentFailed => "Deploy failed",
            Self::EnvironmentFailed => "Environment issue",
            Self::Unhealthy => "Unhealthy",
            Self::Stale => "Stale",
            Self::LongRunning => "In progress",
        }
    }
}

/// Evidence for one unresolved finding in the snapshot.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct Problem {
    /// Application to inspect.
    pub application_id: ApplicationId,
    /// Application name.
    pub application: String,
    /// Affected environment or preview.
    pub environment_id: EnvironmentId,
    /// Environment name or preview slug.
    pub environment: String,
    /// Whether this is a preview.
    pub preview: bool,
    /// Which condition the evidence describes.
    pub kind: ProblemKind,
    /// Last observation, in Unix milliseconds.
    pub observed_at_ms: i64,
    /// What the daemon observed.
    pub reason: String,
    /// Operation to inspect for a deployment, failed deletion or long-running change.
    pub operation_id: Option<String>,
    /// Attempt to inspect, when one started.
    pub attempt: Option<u64>,
}
