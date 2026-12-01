//! Pure, deterministic contracts shared by every piqueld interface.
//!
//! This crate deliberately has no transport, persistence, container-runtime, or
//! user-interface dependencies.

pub mod access;
pub mod api;
pub mod audit;
pub mod auth;
pub mod build_machine;
mod changes;
mod docker_names;
pub mod edit;
mod environment;
mod error_chain;
pub mod event;
pub mod exec;
mod identity;
mod images;
pub mod json_schema;
pub mod links;
pub mod manifest;
pub mod names;
pub mod observability;
pub mod operation;
pub mod planner;
pub mod registry;
mod release;
pub mod resource;
mod retention;
pub mod settings;
pub mod sync;
pub mod tailnet;
pub mod timeline;
mod toml_diagnostic;
mod urls;
#[cfg(not(target_arch = "wasm32"))]
pub mod wait;

pub use api::ApiErrorCode;
pub use docker_names::{
    DockerConfigName, DockerConfigNameError, DockerNetworkName, DockerNetworkNameError,
    DockerServiceName, DockerServiceNameError, DockerVolumeName, DockerVolumeNameError,
};
pub use environment::{EnvironmentKind, EnvironmentSource, Preview, PromotedFrom, TrackedBranch};
pub use error_chain::ErrorChain;
pub use event::{Event, EventActor, EventDetail, EventKind};
pub use identity::{
    ApplicationId, ApplicationIdError, EnvironmentId, EnvironmentIdError, ReleaseId,
    ReleaseIdError, ResourceKind, VolumeId, VolumeIdError, docker_resource_name,
    docker_resource_readable_prefix,
};
pub use images::{
    BuiltImage, ImageReference, ImageReferenceError, ImmutableImage, ImmutableImageError,
    RepositoryDigest, RepositoryDigestError,
};
pub use manifest::{
    NormalizedApplication, Service, Source, ValidatedApplication, ValidationError,
    ValidationErrors, Volume, parse_json, parse_toml,
};
pub use names::{
    ApplicationName, EnvironmentName, EnvironmentNameError, GitBranch, GitBranchError, GitCommit,
    GitCommitError, JobName, PreviewSlot, PreviewSlotError, PreviewSlug, RouteName, ServiceName,
    VolumeName, VolumeNameError, is_request_id,
};
pub use operation::{
    ApplicationState, Operation, OperationKind, OperationState, Phase, RuntimeHealth,
};
pub(crate) use planner::ActionReason;
pub use planner::{
    ActionKind, DiagnosticSeverity, Plan, PlanAction, PlanDiagnostic, PlanRequest, PlanSummary,
};
pub use registry::{RegistryHost, RegistryLogin, RegistryUsername};
pub use release::{BuildFingerprint, BuildInputs, Release};
pub use resource::{
    CompileError, Convergence, DesiredFile, DesiredJob, DesiredJobRun, DesiredMount,
    DesiredNetwork, DesiredService, DesiredVolume, GitSource, InstanceId, NotGitSource,
    ObservedApplication, ObservedService, Ownership, OwnershipState, ResolutionRequirement,
    ResolutionSet, ResolvedApplication, ResolvedSource, RuntimeMessage, Sha256Digest,
    Sha256DigestError, TaskState, compile_application, compile_release, image_repository,
    preview_resolution, valid_logical_name,
};
pub use retention::{LocalImages, ReleaseAvailability, RetentionRoot, ServiceImage};
pub use settings::{
    AuthSettings, BuildHistoryConfig, ImagesConfig, ReconciliationConfig, RetentionConfig,
    Settings, SnapshotsConfig,
};
pub use toml_diagnostic::{TomlDiagnostic, TomlLocation};
