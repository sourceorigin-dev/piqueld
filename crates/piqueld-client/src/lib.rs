//! Typed asynchronous client for the versioned piqueld API.
//!
//! Shared API contracts are reexported from `piqueld-core`. The client runs one
//! shared request pipeline on every target, with platform differences
//! confined inside `client`: TCP and Unix-domain sockets natively,
//! and same-origin browser fetch under WASM.
//!
//! On the daemon's host, connect to its Unix socket, as `piquelctl` does. The
//! host operator needs no credentials there; elsewhere, connect with
//! [`Client::tcp`] and sign in with an API token through
//! [`Client::with_bearer`].
//!
//! ```no_run
//! # async fn example() -> Result<(), piqueld_client::ClientError> {
//! let client = piqueld_client::Client::unix("/run/piqueld/piqueld.sock")?;
//! let status = client.system_status().await?;
//! println!("piqueld {}", status.daemon_version);
//! for application in client.applications().await?.items {
//!     println!("{}", application.name);
//! }
//! # Ok(())
//! # }
//! ```

#[cfg(target_os = "windows")]
compile_error!("Windows is not supported by piqueld-client");

/// Application desired-state and planning contracts.
pub mod applications;
/// Passkey login and account management.
pub mod auth;
/// Environment lifecycle, deployment, and observation contracts.
pub mod environments;
/// One-off commands in running service tasks.
pub mod exec;
/// The GitHub App piqueld reads repositories and receives pushes through.
pub mod github;
/// Durable history and observability controls.
pub mod observability;
/// Generated OpenAPI document retrieval.
pub mod openapi;
/// Operation inspection contracts, and their timelines of steps.
pub mod operations;
/// Each operation's path, for what the client does not send itself: the
/// dashboard's links and event streams, and the client's hand-written
/// requests. Functions are named after the API's operation IDs, as the
/// generated client's methods are, and percent-encode path parameters as
/// those methods do.
pub mod paths;
/// Preview lifecycle and branch state contracts.
pub mod previews;
/// First-run onboarding session and address selection contracts.
pub mod setup;
/// Deploying on push: environment opt-out and GitHub webhooks.
pub mod sync;
/// Control-plane status contracts.
pub mod system;
/// Volumes the daemon tracks, and environments' bindings to them.
pub mod volumes;

mod builds;
mod client;
mod editing;
/// The endpoint bindings Progenitor generates from the daemon's API description.
#[expect(
    unreachable_pub,
    reason = "Progenitor writes the generated client with `pub` items"
)]
mod generated;
mod secrets;
mod sse;

/// Permissions and grants.
pub use piqueld_core::access;
/// Audit trail contracts.
pub use piqueld_core::audit;
/// Typed saved-configuration editing contracts.
pub use piqueld_core::edit;
/// Private links between applications.
pub use piqueld_core::links;
/// Tailnet identities and the token bindings they satisfy.
pub use piqueld_core::tailnet;
/// Operation timelines: each operation's steps, done and left.
pub use piqueld_core::timeline;
/// piqueld versions and the channels they're published on.
pub use piqueld_core::version;

pub use applications::{
    AcceptedOperation, ApplicationSummary, ApplicationView, ApplyApplicationRequest, ApplyOptions,
    DeletedApplication, DeploymentView, DiagnosticView, ListApplicationsOptions,
    ObservedApplicationView, ObservedServiceView, PlanView, ReleaseView, RuntimeCoverage,
    SavedApplication,
};
pub use client::Client;
pub use environments::{
    AcceptedPromotion, CreateEnvironmentRequest, DeploymentListView, DeploymentOrigin,
    DeploymentPage, DeploymentSummary, EnvironmentBranchRequest, EnvironmentDetailView,
    EnvironmentName, EnvironmentPortsRequest, EnvironmentRequest, EnvironmentSource,
    EnvironmentSourceRequest, EnvironmentStatusView, EnvironmentTelemetryRequest, EnvironmentView,
    HostEnvironmentPorts, HostPorts, PortBinding, PortState, PortsReport, PromoteRequest,
    PromotedFrom, ReleasePlan, ReleasePromotion, RestoreRequest, RouteUrl, RunState, SecretProblem,
    TelemetryReport, TrackedBranch, UrlCondition, UrlState,
};
/// The names of the messages a live event stream sends.
pub use piqueld_core::api::StreamMessage;
/// Request size and page size limits the daemon enforces.
pub use piqueld_core::api::{
    ApiErrorCode, DEFAULT_PAGE_SIZE, MAX_PAGE_SIZE, MAX_REQUEST_BODY_BYTES, MAX_SECRET_VALUE_BYTES,
};
pub use piqueld_core::manifest::{
    ApplicationManifest, ApplicationSpec, ApplicationTemplate, Build, ContainerUser,
    DeclaredSource, EnvironmentChange, EnvironmentConfig, Export, FileMode, FileSource,
    GitRepository, HealthCheck, Hostname, Import, Job, JobRun, JobVolumeAccess, ManifestRepository,
    ManifestRevision, Metadata, Mount, PublishedPort, REPLICAS, Redirect, RedirectStatus,
    Reference, RepositoryManifest, ResourceLimits, Rollback, Rollout, RolloutOrder,
    RolloutOrderSource, Route, RouteHostname, RouteTarget, SecretDeclaration, SecretEncoding,
    SecretGenerator, SecretMount, SecretSource, Segment, Service, ServiceFile, ServiceSecurity,
    Source, SourceRepository, SystemVariable, TcpEndpoint, Template, Typed, ValidatedBuild,
    ValidatedRollout, ValidatedSource, Variable, VariableValue, Visibility, Volume,
};
pub use piqueld_core::planner::{ActionReason, ActionRisk};
pub use piqueld_core::{
    ApplicationId, ApplicationName, BuildFingerprint, BuildInputs, EnvironmentId, Release,
    ReleaseAvailability, ReleaseId, ResolvedSource, RouteName, ServiceImage, ServiceName,
    TomlDiagnostic, ValidatedApplication, ValidationError, ValidationErrors, is_request_id,
};
pub use piqueld_core::{
    ApplicationState, Convergence, Event, EventActor, EventDetail, EventKind, Operation,
    OperationKind, OperationState, Phase, RuntimeHealth, TaskState,
};
pub use previews::{
    ApplicationPreviews, BranchState, CountedPreview, CreatePreviewRequest, CreatedPreview,
    DeletedPreview, EnvironmentKind, LastDeployment, LocalSnapshot, Preview, PreviewLimit,
    PreviewLimitReached, PreviewLimits, PreviewSlot, PreviewSlug, PreviewUsage, PreviewView,
    PrunePreviewsRequest,
};
pub use sse::LiveStream;
pub use system::{
    CertificateStatus, DnsProviderStatus, DnsStatus, ImageStatus, Overview, Problem, ProblemKind,
    RegistryImageStatus, SnapshotLimits, SystemStatus, TailnetStatus, TelemetryDestinationStatus,
    TelemetryReceiver, TelemetryStatus,
};

pub use piqueld_core::api::{
    ApplicationLogs, BuildLogChunk, BuildLogPage, BuildProvenance, BuildRecord, BuildState,
    Envelope, EnvironmentAccess, ErrorBody, LogRecord, LogSource, LogStream, LogTime,
    ManifestChange, MountedSecret, Page, SecretAccess, SecretAccessChange, SecretKeyRecovery,
    SecretMetadata, StoredSecret,
};

use http::StatusCode;
use thiserror::Error;

/// Validates a TOML application manifest and returns its editable name.
///
/// The daemon repeats this validation. The helper lets local CLI workflows
/// display the application name without importing the core crate directly.
///
/// # Errors
/// Returns field-level validation errors when the manifest is malformed or
/// outside the supported application schema.
pub fn application_name_from_toml(input: &str) -> Result<String, ValidationErrors> {
    piqueld_core::manifest::parse_template_toml(input)
        .map(|application| application.name().to_string())
}

/// The observed transport failure, without inferring daemon state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportFailure {
    /// Opening the socket failed with this operating-system error kind.
    Connect(std::io::ErrorKind),
    /// The request exceeded its deadline.
    Timeout,
    /// Sending the request or receiving its response failed.
    Exchange,
}

/// Errors produced while making an API request.
#[derive(Debug, Error)]
pub enum ClientError {
    /// The HTTP client could not initialize its transport or TLS backend.
    #[error("could not initialize the HTTP client: {source}")]
    Configuration {
        /// Underlying initialization failure, including its source chain.
        #[source]
        source: reqwest::Error,
    },
    /// The endpoint URL or request could not be constructed.
    #[error("invalid request: {message}")]
    Endpoint {
        /// Detail describing which part of the construction was rejected.
        message: String,
    },
    /// The connection, protocol, or request timeout failed.
    #[error("API transport failed: {message}")]
    Transport {
        /// Safe transport failure detail suitable for operator diagnostics.
        message: String,
        /// Structured failure category retained for actionable diagnostics.
        kind: TransportFailure,
    },
    /// The server returned a non-success response.
    #[error("API returned {status}: {} ({})", error.code, error.message)]
    Api {
        /// HTTP response status.
        status: StatusCode,
        /// Structured server error.
        error: ErrorBody,
    },
    /// The server response could not be decoded.
    #[error("API returned an invalid response: {source}")]
    Decode {
        /// Decoder failure with line and column context.
        #[source]
        source: serde_json::Error,
    },
    /// A text response was not valid UTF-8.
    #[error("API returned invalid UTF-8: {source}")]
    TextDecode {
        /// UTF-8 decoder failure.
        #[source]
        source: std::string::FromUtf8Error,
    },
}
