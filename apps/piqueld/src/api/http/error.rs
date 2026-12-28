//! The API's structured error: every failure a handler or middleware
//! reports becomes an [`ApiError`], rendered as a JSON `ErrorBody` with a
//! stable `code`.
use super::JSON;
use crate::api::ApplicationError;
use crate::application::BoundaryError;
use axum::{
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use piqueld_core::api::{ApiErrorCode, AppsNodeNameConflict, ErrorBody};
use piqueld_core::{
    ApplicationIdError, EnvironmentIdError, EnvironmentNameError, GitBranchError, PreviewSlotError,
    VolumeIdError, VolumeNameError,
};
use piqueld_store::{
    EnvironmentError, HostnameConflict, PromotionError, RestoreError, RouteHolder, SecretFailure,
    StoreError, VolumeError,
};
use serde_json::{Value, json};

/// Handler failure rendered as a structured JSON `ErrorBody` response.
///
/// Every domain error converts into this type, so handlers can use `?` and
/// still produce a stable machine-readable `code` plus a sanitized message.
#[derive(Debug)]
pub(super) struct ApiError {
    /// HTTP status of the response.
    pub(super) status: StatusCode,
    /// Stable machine-readable error code.
    code: ApiErrorCode,
    /// Sanitized, user-facing explanation.
    message: String,
    /// Extra structured context; `null` when there is none.
    details: Value,
    /// `Allow` header value, only set for 405 responses.
    pub(super) allow: Option<String>,
    /// Diagnostic attached as a response extension so `bind_error_request_id`
    /// can record it instead of synthesizing a generic one.
    pub(super) diagnostic: Option<Box<piqueld_core::observability::Diagnostic>>,
    /// Authorization refusal attached as a response extension, so the audit
    /// trail records it even when it reads as a plain 404.
    pub(super) denied: Option<piqueld_core::access::Denied>,
}

impl ApiError {
    /// Creates an error without details, `Allow` header, or diagnostic.
    pub(super) fn new(status: StatusCode, code: ApiErrorCode, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            details: Value::Null,
            allow: None,
            diagnostic: None,
            denied: None,
        }
    }
    /// The 404 for an API path no route matches.
    pub(super) fn endpoint_not_found() -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            ApiErrorCode::EndpointNotFound,
            "API endpoint was not found",
        )
    }

    /// The 404 for a resource that doesn't exist, or the caller may not see.
    pub(super) fn not_found() -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            ApiErrorCode::NotFound,
            "resource was not found",
        )
    }

    /// Attaches structured `details` to the error body.
    pub(super) fn details(mut self, details: Value) -> Self {
        self.details = details;
        self
    }

    /// Logs an unexpected failure and returns a 500 error with `code` and
    /// `message`.
    fn internal(
        error: &(impl std::error::Error + 'static),
        log_message: &str,
        code: ApiErrorCode,
        message: impl Into<String>,
    ) -> Self {
        log_error!(ERROR, *error, "{log_message}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, code, message)
    }

    /// Logs storage failures that indicate a server-side fault. Expected client
    /// errors (conflicts, not found, validation) are deliberately not logged.
    fn log_storage_error(error: &StoreError) {
        if matches!(
            error,
            StoreError::Secret(SecretFailure::Source(_))
                | StoreError::Database
                | StoreError::DatabaseSource(_)
                | StoreError::SchemaMismatch
                | StoreError::SchemaMismatchSource(_)
                | StoreError::PathSource(_)
                | StoreError::Corrupt
                | StoreError::CorruptSource(_)
        ) {
            log_error!(ERROR, *error, "storage request failed");
        }
    }
}

impl ApiError {
    /// Maps secret lifecycle failures.
    fn from_secret_error(error: SecretFailure) -> Self {
        match error {
            SecretFailure::VersionConflict { expected, actual } => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::SecretGenerationConflict,
                "Secret changed since inspection; read its metadata and retry",
            )
            .details(json!({"expected_generation": expected, "actual_generation": actual})),
            SecretFailure::Unavailable { names } => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::SecretUnavailable,
                "Supply replacement secret values and start a new deployment",
            )
            .details(json!({"names": names})),
            ref error @ SecretFailure::Missing { ref names } => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::SecretMissing,
                error.to_string(),
            )
            .details(json!({"names": names})),
            SecretFailure::KeyUsable => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::SecretKeyUsable,
                "The secret master key still works; recovery would discard values needlessly",
            ),
            error @ SecretFailure::Source(_) => {
                let diagnostic =
                    crate::operations::OperationError::from(StoreError::from(error)).diagnostic();
                let mut error = Self::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    ApiErrorCode::SecretStorageUnavailable,
                    "Secret storage is unavailable",
                );
                error.diagnostic = Some(Box::new(diagnostic));
                error
            }
            SecretFailure::Deleting => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::SecretDeleting,
                "Secret deletion is in progress; retry deletion to finish cleanup",
            ),
            SecretFailure::AccessConflict => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::SecretAccessConflict,
                "The secret's access changed since you read it; read it again and retry",
            ),
            SecretFailure::Quota => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::SecretQuotaExceeded,
                "Secret storage quota exceeded (100 secrets, 1000 versions or 100 MiB per environment or application store); delete unused secrets to free space",
            ),
            SecretFailure::Referenced => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::SecretReferenced,
                "Secret is still referenced by application configuration or a deployment",
            ),
            ref error @ SecretFailure::AccessDenied {
                ref environment,
                ref secret,
            } => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::SecretAccessDenied,
                error.to_string(),
            )
            .details(json!({"environment": environment, "secret": secret})),
        }
    }

    /// Maps environment selection and rename failures, naming the
    /// environments in `details`, previews of applications without a
    /// manifest repository, and previews over a `previews` limit, listing
    /// the previews it counts in `details`.
    fn from_environment_error(error: EnvironmentError) -> Self {
        match error {
            EnvironmentError::Required { environments } => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::EnvironmentRequired,
                "The application does not have exactly one environment; name the environment explicitly",
            )
            .details(json!({"environments": environments})),
            EnvironmentError::ConfirmationRequired { environments } => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::EnvironmentConfirmationRequired,
                "Deleting this application also deletes all its environments; confirm by naming every one",
            )
            .details(json!({"environments": environments})),
            ref error @ EnvironmentError::Declared { ref environment } => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::EnvironmentDeclared,
                error.to_string(),
            )
            .details(json!({"environment": environment})),
            ref error @ EnvironmentError::DeclaredInRepository {
                ref environment,
                ref name,
            } => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::EnvironmentDeclared,
                error.to_string(),
            )
            .details(json!({"environment": environment, "name": name})),
            ref error @ EnvironmentError::Deleting { ref environment } => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::ApplicationNameCollision,
                error.to_string(),
            )
            .details(json!({"environment": environment})),
            ref error @ EnvironmentError::Unknown { ref environment } => Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                ApiErrorCode::EnvironmentUnknown,
                error.to_string(),
            )
            .details(json!({"environment": environment})),
            ref error @ EnvironmentError::NotRemoved { ref environment } => Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                ApiErrorCode::EnvironmentUnknown,
                error.to_string(),
            )
            .details(json!({"environment": environment})),
            ref error @ EnvironmentError::PreviewRequiresRepository => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::PreviewRequiresRepository,
                error.to_string(),
            ),
            ref error @ EnvironmentError::PreviewLimitReached(ref reached) => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::PreviewLimitReached,
                error.to_string(),
            )
            .details(json!(reached)),
        }
    }

    /// Maps refused promotions and promotion sources, with what they name in
    /// `details`. Changes the source made since it was inspected are
    /// conflicts; impossible sources are invalid input.
    fn from_promotion_error(error: &PromotionError) -> Self {
        let (status, code, details) = match error {
            PromotionError::Promoted { environment } => (
                StatusCode::CONFLICT,
                ApiErrorCode::EnvironmentPromoted,
                json!({"environment": environment}),
            ),
            PromotionError::NotPromoted { environment } => (
                StatusCode::CONFLICT,
                ApiErrorCode::EnvironmentNotPromoted,
                json!({"environment": environment}),
            ),
            PromotionError::Cycle { environments } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                ApiErrorCode::PromotionCycle,
                json!({"environments": environments}),
            ),
            PromotionError::SourceInvalid { environment, .. } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                ApiErrorCode::PromotionSourceInvalid,
                json!({"environment": environment}),
            ),
            PromotionError::InUse { environments } => (
                StatusCode::CONFLICT,
                ApiErrorCode::PromotionSourceInUse,
                json!({"environments": environments}),
            ),
            PromotionError::SourceNotReady { environment, .. } => (
                StatusCode::CONFLICT,
                ApiErrorCode::PromotionSourceNotReady,
                json!({"environment": environment}),
            ),
            PromotionError::SourceChanged {
                environment,
                deployment,
            } => (
                StatusCode::CONFLICT,
                ApiErrorCode::PromotionSourceChanged,
                json!({"environment": environment, "deployment": deployment}),
            ),
            PromotionError::Secrets {
                environment,
                secrets,
            } => (
                StatusCode::CONFLICT,
                ApiErrorCode::SecretsUnavailable,
                json!({"environment": environment, "secrets": secrets}),
            ),
        };
        Self::new(status, code, error.to_string()).details(details)
    }

    /// Maps refused restores, with the deployment and what it lacks in
    /// `details`. Both are conflicts: the deployment exists, but can't run
    /// again as it did.
    fn from_restore_error(error: &RestoreError) -> Self {
        let (code, details) = match error {
            RestoreError::NotRestorable { deployment, .. } => (
                ApiErrorCode::DeploymentNotRestorable,
                json!({"deployment": deployment}),
            ),
            RestoreError::SecretsGone {
                deployment,
                secrets,
            } => (
                ApiErrorCode::RestoreSecretsUnavailable,
                json!({"deployment": deployment, "secrets": secrets}),
            ),
        };
        Self::new(StatusCode::CONFLICT, code, error.to_string()).details(details)
    }

    /// Maps refused volume changes: conflicts with what the volume or the
    /// environment's bindings are now.
    fn from_volume_error(error: &VolumeError) -> Self {
        let (code, details) = match error {
            VolumeError::NameBound { environment, name } => (
                ApiErrorCode::VolumeNameBound,
                json!({"environment": environment, "name": name}),
            ),
            VolumeError::Attached { volume } => {
                (ApiErrorCode::VolumeAttached, json!({"volume": volume}))
            }
            VolumeError::Preview => (ApiErrorCode::VolumePreview, Value::Null),
            VolumeError::NameUndeclared { environment, name } => (
                ApiErrorCode::VolumeNameUndeclared,
                json!({"environment": environment, "name": name}),
            ),
        };
        Self::new(StatusCode::CONFLICT, code, error.to_string()).details(details)
    }

    /// Maps hostname reservation conflicts, naming the hostname, the sibling
    /// environment reserving it if any, and the route an installation
    /// hostname would take over when the caller can read it.
    fn from_hostname_conflict(error: HostnameConflict) -> Self {
        match error {
            HostnameConflict::Reserved { hostname } => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::HostnameConflict,
                "Hostname is reserved by another environment, another application's wildcard, or this installation",
            )
            .details(json!({"hostname": hostname})),
            ref error @ (HostnameConflict::Sibling {
                ref hostname,
                ref environment,
            }
            | HostnameConflict::UndeclaredSibling {
                ref hostname,
                ref environment,
            }) => Self::new(StatusCode::CONFLICT, ApiErrorCode::HostnameConflict, error.to_string())
                .details(json!({"hostname": hostname, "environment": environment})),
            ref error @ HostnameConflict::AppsNode { ref hostname } => {
                Self::new(StatusCode::CONFLICT, ApiErrorCode::HostnameConflict, error.to_string())
                    .details(json!({"hostname": hostname}))
            }
            ref error @ HostnameConflict::Routed {
                ref hostname,
                ref route,
            } => {
                let details = match &**route {
                    RouteHolder::Visible {
                        route,
                        application,
                        environment,
                    } => json!({
                        "hostname": hostname,
                        "route": route,
                        "application": application,
                        "environment": environment,
                    }),
                    RouteHolder::Hidden => json!({"hostname": hostname}),
                };
                Self::new(StatusCode::CONFLICT, ApiErrorCode::HostnameConflict, error.to_string())
                    .details(details)
            }
        }
    }
}

impl From<AppsNodeNameConflict> for ApiError {
    /// Reports a name the apps node can't have, or can't share, as invalid.
    fn from(error: AppsNodeNameConflict) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            ApiErrorCode::NameInvalid,
            error.to_string(),
        )
    }
}

impl From<StoreError> for ApiError {
    /// Classifies storage failures into HTTP status codes and stable error
    /// codes, logging server-side faults first.
    fn from(value: StoreError) -> Self {
        Self::log_storage_error(&value);
        match value {
            StoreError::Validation(errors) => errors.into(),
            StoreError::Edit(error) => error.into(),
            StoreError::Secret(error) => Self::from_secret_error(error),
            StoreError::Hostname(error) => Self::from_hostname_conflict(error),
            StoreError::AppsNodeName(error) => error.into(),
            StoreError::Environment(error) => Self::from_environment_error(error),
            StoreError::Promotion(error) => Self::from_promotion_error(&error),
            StoreError::Restore(error) => Self::from_restore_error(&error),
            StoreError::Volume(error) => Self::from_volume_error(&error),
            StoreError::GenerationConflict { expected, actual } => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::GenerationConflict,
                "Application changed since inspection; run the command again",
            )
            .details(json!({"expected_generation": expected, "actual_generation": actual})),
            StoreError::IdentityConflict => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::IdentityConflict,
                "Application changed since inspection; run the command again",
            ),
            StoreError::ReplayConflict => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::RequestIdConflict,
                "request ID was already used for different input",
            ),
            StoreError::RepositoryManaged => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::RepositoryManaged,
                "Rename a repository-backed application while it is disconnected, then rename it in its repository manifest",
            ),
            StoreError::Busy => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::ApplicationBusy,
                "application is busy; wait for its current operation to finish",
            ),
            StoreError::HistoryExpired => Self::new(
                StatusCode::GONE,
                ApiErrorCode::HistoryExpired,
                "Requested event history was pruned; reload history before resuming",
            ),
            StoreError::NotFound => Self::not_found(),
            StoreError::Lockout(lockout) => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::AccountLockout,
                lockout.message(),
            ),
            StoreError::Destination(error) => error.into(),
            StoreError::DnsProvider(error) => error.into(),
            StoreError::TailnetServices(error) => error.into(),
            StoreError::TelemetryHeadersChanged => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::TelemetryExportInvalid,
                value.to_string(),
            ),
            StoreError::SshHostKeysMissing => Self::new(
                StatusCode::BAD_REQUEST,
                ApiErrorCode::SshHostInvalid,
                value.to_string(),
            ),
            StoreError::GithubAppConnected => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::GithubAppConnected,
                "A GitHub App is already connected; disconnect it first",
            ),
            StoreError::Setting(error) => error.into(),
            StoreError::Repository(error) => error.into(),
            StoreError::Retry(error) => error.into(),
            StoreError::Denied(denied) => denied.into(),
            StoreError::CredentialRevoked => crate::auth::AuthError::Unauthorized.into(),
            StoreError::AlreadyExists => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::ApplicationNameCollision,
                "application, environment, or preview identity or name already exists",
            ),
            StoreError::IllegalTransition => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::ApplicationStateConflict,
                "the requested application transition is not allowed",
            ),
            StoreError::InvalidInput | StoreError::InvalidInputSource(_) => Self::new(
                StatusCode::BAD_REQUEST,
                ApiErrorCode::InvalidRequest,
                "the request is invalid",
            ),
            StoreError::SchemaMismatch | StoreError::SchemaMismatchSource(_) => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                ApiErrorCode::SchemaMismatch,
                "database schema is incompatible",
            ),
            StoreError::Corrupt | StoreError::CorruptSource(_) => Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                ApiErrorCode::StoredStateCorrupt,
                "stored application state is corrupt",
            ),
            StoreError::Database | StoreError::DatabaseSource(_) | StoreError::PathSource(_) => {
                Self::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    ApiErrorCode::StorageUnavailable,
                    "control-plane storage is unavailable",
                )
            }
        }
    }
}

impl From<piqueld_store::DestinationError> for ApiError {
    /// Rejects a pinned destination change with 409 or an invalid request with 400.
    fn from(error: piqueld_store::DestinationError) -> Self {
        use piqueld_store::DestinationError;
        let code = match error {
            DestinationError::Pinned => {
                return ApplicationError::IntegrationPinned("notifications.destinations").into();
            }
            DestinationError::UrlRequired => ApiErrorCode::DestinationUrlRequired,
            DestinationError::UrlInvalid => ApiErrorCode::DestinationUrlInvalid,
            DestinationError::UnknownApplication(_) => ApiErrorCode::DestinationApplicationUnknown,
        };
        Self::new(StatusCode::BAD_REQUEST, code, error.to_string())
    }
}

impl From<piqueld_store::dns::DnsProviderError> for ApiError {
    /// Rejects an invalid DNS provider account change with 400.
    fn from(error: piqueld_store::dns::DnsProviderError) -> Self {
        use piqueld_store::dns::DnsProviderError;
        let code = match error {
            DnsProviderError::CredentialsRequired => ApiErrorCode::DnsProviderCredentialsRequired,
            DnsProviderError::CredentialEmpty => ApiErrorCode::DnsProviderCredentialEmpty,
        };
        Self::new(StatusCode::BAD_REQUEST, code, error.to_string())
    }
}

impl From<crate::tailnet::MissingProgram> for ApiError {
    /// A Tailscale program the tailnet node needs is missing: 409
    /// `tailscale_missing`, naming it and how to install it.
    fn from(error: crate::tailnet::MissingProgram) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            ApiErrorCode::TailscaleMissing,
            error.to_string(),
        )
    }
}

impl From<piqueld_store::TailnetServicesError> for ApiError {
    /// Rejects an invalid Tailscale Services credential change with 400.
    fn from(error: piqueld_store::TailnetServicesError) -> Self {
        use piqueld_store::TailnetServicesError;
        let code = match error {
            TailnetServicesError::SecretRequired => {
                ApiErrorCode::TailnetServicesCredentialsRequired
            }
            TailnetServicesError::CredentialEmpty => ApiErrorCode::TailnetServicesCredentialEmpty,
        };
        Self::new(StatusCode::BAD_REQUEST, code, error.to_string())
    }
}

impl From<piqueld_core::settings::SettingError> for ApiError {
    /// Refuses a setting change: 404 for an unknown setting, 409 for one
    /// the configuration file sets or this installation lacks what it needs
    /// for, 422 for a value it doesn't take.
    fn from(error: piqueld_core::settings::SettingError) -> Self {
        use piqueld_core::settings::SettingError;
        let (status, code) = match error {
            SettingError::Unknown(_) | SettingError::UnknownSection(_) => {
                (StatusCode::NOT_FOUND, ApiErrorCode::SettingUnknown)
            }
            SettingError::Unavailable { .. } => {
                (StatusCode::CONFLICT, ApiErrorCode::SettingUnavailable)
            }
            SettingError::Configured(_) | SettingError::PinnedTwice { .. } => {
                (StatusCode::CONFLICT, ApiErrorCode::SettingConfigured)
            }
            SettingError::Invalid { .. } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                ApiErrorCode::SettingInvalid,
            ),
        };
        Self::new(status, code, error.to_string())
    }
}

impl From<piqueld_store::RepositoryError> for ApiError {
    /// Refuses a backup repository whose name or location is taken with 409.
    fn from(error: piqueld_store::RepositoryError) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            ApiErrorCode::BackupRepositoryExists,
            error.to_string(),
        )
    }
}

impl From<crate::backup::EngineError> for ApiError {
    /// Refuses a directory holding files with 409; a repository piqueld
    /// can't create, such as in a directory it can't write, is 503.
    fn from(error: crate::backup::EngineError) -> Self {
        use crate::backup::EngineError;
        if let EngineError::NotEmpty(_) = error {
            return Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::BackupRepositoryNotEmpty,
                error.to_string(),
            );
        }
        log_error!(WARN, error, "backup repository unavailable");
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            ApiErrorCode::BackupRepositoryUnavailable,
            "the backup repository could not be created; the daemon's log says why",
        )
    }
}

impl From<piqueld_store::RetryError> for ApiError {
    /// Refuses a delivery that cannot be retried with 409, saying why.
    fn from(error: piqueld_store::RetryError) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            ApiErrorCode::DeliveryNotRetryable,
            error.to_string(),
        )
    }
}

impl From<piqueld_core::edit::EditError> for ApiError {
    /// Maps field-edit failures, exposing the edit reason in `details.reason`.
    fn from(error: piqueld_core::edit::EditError) -> Self {
        use piqueld_core::edit::EditError;
        let (status, code) = match &error {
            EditError::NotFound { .. } => {
                (StatusCode::NOT_FOUND, ApiErrorCode::FieldResourceNotFound)
            }
            EditError::AlreadyExists { .. } => {
                (StatusCode::CONFLICT, ApiErrorCode::FieldResourceExists)
            }
            EditError::Incompatible(_) => (StatusCode::CONFLICT, ApiErrorCode::FieldIncompatible),
        };
        Self::new(status, code, "The field edit could not be applied")
            .details(json!({"reason": error.to_string()}))
    }
}

impl From<BoundaryError> for ApiError {
    /// Maps runtime, build, and compilation failures, always attaching the
    /// boundary diagnostic so it is recorded with the request.
    fn from(value: BoundaryError) -> Self {
        let diagnostic = value.diagnostic();
        if !matches!(&value, BoundaryError::Store(_)) {
            let compile_errors = if let BoundaryError::Compilation(errors) = &value {
                Some(errors)
            } else {
                None
            };
            log_error!(
                ERROR,
                value,
                compile_errors = compile_errors.map(tracing::field::debug),
                "runtime boundary request failed",
            );
        }
        let mut error = match value {
            BoundaryError::Store(error) => error.into(),
            BoundaryError::Runtime(
                piqueld_docker::DockerError::Unavailable(_)
                | piqueld_docker::DockerError::UnavailableSource { .. },
            ) => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                ApiErrorCode::DockerUnavailable,
                "Docker Engine is unavailable",
            ),
            BoundaryError::Runtime(_) => Self::new(
                StatusCode::BAD_GATEWAY,
                ApiErrorCode::RuntimeRequestFailed,
                "runtime request failed",
            ),
            BoundaryError::GitBuild(_) => Self::new(
                StatusCode::BAD_GATEWAY,
                ApiErrorCode::GitBuildFailed,
                "Git source build failed",
            ),
            BoundaryError::Compilation(_) => Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                ApiErrorCode::ApplicationCompilationFailed,
                "application compilation failed",
            ),
            BoundaryError::ImageUnavailable(error) => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::ImageUnavailable,
                error.to_string(),
            ),
        };
        error.diagnostic = Some(Box::new(diagnostic));
        error
    }
}

/// Implements `From` for errors rejecting a malformed identifier or name in
/// a request, answering 400 with `$code` and the message `$message` builds
/// from the error.
macro_rules! invalid_input {
    ($($error:ty => $code:path, |$value:pat_param| $message:expr;)+) => {$(
        impl From<$error> for ApiError {
            fn from(error: $error) -> Self {
                let $value = error;
                Self::new(StatusCode::BAD_REQUEST, $code, $message)
            }
        }
    )+};
}

invalid_input! {
    ApplicationIdError => ApiErrorCode::ApplicationIdInvalid, |_| "application ID is invalid";
    EnvironmentIdError => ApiErrorCode::EnvironmentIdInvalid, |_| "environment ID is invalid";
    EnvironmentNameError => ApiErrorCode::EnvironmentNameInvalid, |_| "environment names must be 1-63 lowercase letters, digits, or hyphens, start with a letter, and end with a letter or digit";
    GitBranchError => ApiErrorCode::GitBranchInvalid, |error| error.to_string();
    PreviewSlotError => ApiErrorCode::PreviewSlotInvalid, |error| error.to_string();
    VolumeIdError => ApiErrorCode::VolumeIdInvalid, |_| "volume ID is invalid";
    VolumeNameError => ApiErrorCode::NameInvalid, |error| error.to_string();
    piqueld_core::observability::DestinationNameError => ApiErrorCode::DestinationNameInvalid, |error| error.to_string();
    piqueld_core::api::DnsProviderNameError => ApiErrorCode::NameInvalid, |error| error.to_string();
    piqueld_core::api::SshRepositoryError => ApiErrorCode::SshHostInvalid, |error| error.to_string();
    piqueld_core::api::SshHostError => ApiErrorCode::SshHostInvalid, |error| error.to_string();
    piqueld_core::backup::BackupRepositoryNameError => ApiErrorCode::BackupRepositoryNameInvalid, |error| error.to_string();
}

impl From<piqueld_core::ValidationErrors> for ApiError {
    /// Reports pure decode failures as `toml_malformed` (400) and semantic
    /// validation failures as `manifest_validation_failed` (422). Both list
    /// the individual errors in `details.errors`.
    fn from(piqueld_core::ValidationErrors(errors): piqueld_core::ValidationErrors) -> Self {
        let error = if errors
            .iter()
            .all(|error| error.code == ApiErrorCode::ManifestDecodeFailed)
        {
            Self::new(
                StatusCode::BAD_REQUEST,
                ApiErrorCode::TomlMalformed,
                "request TOML is malformed or does not match the application schema",
            )
        } else {
            Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                ApiErrorCode::ManifestValidationFailed,
                "application manifest failed validation",
            )
        };
        error.details(json!({"errors": errors}))
    }
}

impl ApiError {
    /// Builds the public JSON error body. Its placeholder `request_id` is
    /// replaced with the real one by `bind_error_request_id`, or by the exec
    /// stream before it writes a terminal failure frame.
    pub(super) fn body(&self) -> ErrorBody {
        ErrorBody {
            code: self.code.into(),
            message: self.message.clone(),
            details: self.details.clone(),
            request_id: uuid::Uuid::now_v7().simple().to_string(),
        }
    }
}

impl IntoResponse for ApiError {
    /// Renders the JSON error body with the error's status, diagnostic
    /// extension, and optional `Allow` header.
    fn into_response(self) -> Response {
        let mut response = (
            self.status,
            [(header::CONTENT_TYPE, JSON)],
            axum::Json(self.body()),
        )
            .into_response();
        if let Some(diagnostic) = self.diagnostic {
            response.extensions_mut().insert(*diagnostic);
        }
        if let Some(denied) = self.denied {
            response.extensions_mut().insert(denied);
        }
        if let Some(allow) = self.allow
            && let Ok(value) = header::HeaderValue::from_str(&allow)
        {
            response.headers_mut().insert(header::ALLOW, value);
        }
        response
    }
}

impl From<ApplicationError> for ApiError {
    /// Maps application service failures, delegating storage and runtime
    /// errors to their dedicated conversions.
    fn from(error: ApplicationError) -> Self {
        use ApplicationError as E;
        let bad = |code, message: &str| Self::new(StatusCode::BAD_REQUEST, code, message);
        let conflict = |code, message: String| Self::new(StatusCode::CONFLICT, code, message);
        let unavailable =
            |code, message: &str| Self::new(StatusCode::SERVICE_UNAVAILABLE, code, message);
        match error {
            E::PreconditionRequired => bad(
                ApiErrorCode::PreconditionRequired,
                "Supply the inspected revision and application identity, or explicitly set force=true",
            ),
            E::AppsNodeName(error) => error.into(),
            E::InvalidPagination => bad(
                ApiErrorCode::PaginationInvalid,
                "pagination parameters are invalid",
            ),
            E::InvalidLogQuery => bad(
                ApiErrorCode::LogsQueryInvalid,
                "Tail must be 1–1000 and time window 1–86400 seconds",
            ),
            E::InvalidTrafficQuery => bad(
                ApiErrorCode::TrafficQueryInvalid,
                "The window must start at or after Unix ms 0, end after it starts, and span at most 400 days",
            ),
            E::EmptyTailscaleRequest => bad(
                ApiErrorCode::InvalidRequest,
                "Name a dashboard node, an OAuth client, or both",
            ),
            E::ServiceNotRunning => conflict(
                ApiErrorCode::ServiceNotRunning,
                "Service has no running task; deploy it or check its health".into(),
            ),
            E::ConfigurationUnavailable => unavailable(
                ApiErrorCode::ConfigurationUnavailable,
                "Effective host configuration is unavailable",
            ),
            E::Busy(_) => unavailable(
                ApiErrorCode::ServerBusy,
                "Too many requests like this one are running; try again shortly",
            ),
            E::Store(error) => error.into(),
            E::DnsProviderApply(source) => {
                let mut error = Self::from(source);
                error.message.insert_str(0, "The DNS provider change was saved, but the previous providers are still active. Fix storage and restart piqueld. ");
                error
            }
            E::Github(error) => error.into(),
            E::Runtime(error) => error.into(),
            E::Auth(error) => error.into(),
            E::Snapshot(error) => error.into(),
            E::Backup(error) => error.into(),
            E::PlanBlocked(diagnostics) => conflict(
                ApiErrorCode::PlanBlocked,
                "runtime plan contains blocking conflicts".into(),
            )
            .details(json!({"diagnostics":diagnostics})),
            E::RepositoryUnavailable { reason } => Self::new(
                StatusCode::BAD_GATEWAY,
                ApiErrorCode::RepositoryUnavailable,
                format!(
                    "The manifest repository could not be read ({reason}); no preview was deleted"
                ),
            ),
            E::UpdateUnavailable(why) => conflict(ApiErrorCode::UpdateUnavailable, why),
            error @ (E::SetupAddressNotReady(_) | E::DashboardZone(_)) => {
                conflict(ApiErrorCode::SetupAddressNotReady, error.to_string())
            }
            E::DashboardMove(why) => conflict(ApiErrorCode::DashboardMoveUnavailable, why.into()),
            ref error @ E::RollbackAddress(ref source) => conflict(
                ApiErrorCode::DashboardMoveUnavailable,
                format!("{error}: {source}"),
            ),
            error @ E::DashboardMovePending => {
                conflict(ApiErrorCode::SettingUnavailable, error.to_string())
            }
            E::DashboardInUse(why) | E::TunnelConflict(why) => {
                conflict(ApiErrorCode::SettingUnavailable, why.into())
            }
            error @ (E::IntegrationPinned(_) | E::IntegrationOff { .. }) => {
                conflict(ApiErrorCode::IntegrationPinned, error.to_string())
            }
            E::HostnameConflict(error) => {
                conflict(ApiErrorCode::HostnameConflict, error.to_string())
            }
            error @ E::SetupRestarting => {
                conflict(ApiErrorCode::SetupRestarting, error.to_string())
            }
            error @ E::WebhookHostnameMissing => conflict(
                ApiErrorCode::GithubWebhookHostnameMissing,
                error.to_string(),
            ),
            E::UpdateRunning => conflict(
                ApiErrorCode::UpdateRunning,
                "an update or rollback is running; wait for it to finish".into(),
            ),
            E::TailscaleMissing(error) => error.into(),
            E::Tunnel(error) => Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                ApiErrorCode::TunnelChangeFailed,
                error.to_string(),
            ),
            error @ E::TunnelChange(_) => Self::internal_kind(&error, InternalKind::Tunnel),
            E::DnsProviderCheck(error) => Self::provider_check(
                ApiErrorCode::DnsProviderCheckFailed,
                "the DNS provider could not list the account's zones",
                &error,
            ),
            E::BuildMachineCheck(error) => {
                log_error!(WARN, error, "build machine check failed");
                Self::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    ApiErrorCode::BuildMachineCheckFailed,
                    error.to_string(),
                )
            }
            error @ E::BuildMachineChange(_) => {
                Self::internal_kind(&error, InternalKind::BuildMachine)
            }
            E::TailnetServicesCheck(error) => Self::provider_check(
                ApiErrorCode::TailnetServicesCheckFailed,
                "Tailscale refused the OAuth credentials",
                &error,
            ),
            E::SshHostInvalid(error) => bad(ApiErrorCode::SshHostInvalid, &error),
            E::SshHostKey(error) => Self::provider_check(
                ApiErrorCode::SshHostCheckFailed,
                "the SSH host could not be checked",
                &error,
            ),
            E::SshHostCheck(crate::git::GitError::SshKey(error)) => (*error).into(),
            E::SshHostCheck(error) => Self::provider_check(
                ApiErrorCode::SshHostCheckFailed,
                "Git could not list the repository",
                &error,
            ),
            E::TelemetryExportInvalid(error) => bad(ApiErrorCode::TelemetryExportInvalid, &error),
            E::TelemetryExportCheck(error) => Self::provider_check(
                ApiErrorCode::TelemetryExportCheckFailed,
                "the telemetry collector could not be checked",
                &error,
            ),
            error @ E::TelemetryExportChange(_) => {
                Self::internal_kind(&error, InternalKind::Telemetry)
            }
            error @ E::SecretKeyRecovery(_) => {
                Self::internal_kind(&error, InternalKind::SecretKeyRecovery)
            }
            E::ManifestSerialization(error) => Self::internal_kind(&error, InternalKind::Manifest),
            error @ E::DnsProviderChange(_) => Self::internal_kind(&error, InternalKind::Dns),
            error @ E::TailnetChange(_) => Self::internal_kind(&error, InternalKind::Tailnet),
            error @ E::AddressesChange(_) => Self::internal_kind(&error, InternalKind::Addresses),
            error @ E::GithubChange(_) => Self::internal_kind(&error, InternalKind::Github),
            error @ E::PublicAddressLocal(_) => {
                bad(ApiErrorCode::PublicAddressInvalid, &error.to_string())
            }
            E::AcmeSettings(error) => bad(ApiErrorCode::AcmeSettingsInvalid, &error.to_string()),
            E::AcmeCheck(error) => Self::provider_check(
                ApiErrorCode::AcmeCheckFailed,
                "the certificate authority could not open the ACME account",
                &error,
            ),
            error @ E::AcmeChange(_) => Self::internal_kind(&error, InternalKind::Acme),
            error @ E::SetupChange(_) => Self::internal_kind(&error, InternalKind::Setup),
            error @ E::UpdateFile { .. } => Self::internal_kind(&error, InternalKind::Update),
        }
    }
}

/// Which sanitized 500 response an internal [`ApplicationError`] produces.
#[derive(Clone, Copy)]
enum InternalKind {
    /// Failed to serialize a saved manifest.
    Manifest,
    /// Detached DNS provider change stopped before finishing.
    Dns,
    /// Detached tunnel change stopped before finishing.
    Tunnel,
    /// Detached tailnet change stopped before finishing.
    Tailnet,
    /// Detached address change stopped before finishing.
    Addresses,
    /// Detached build machine change stopped before finishing.
    BuildMachine,
    /// Detached GitHub App webhook change stopped before finishing.
    Github,
    /// Detached ACME account change stopped before finishing.
    Acme,
    /// Detached onboarding change stopped before finishing.
    Setup,
    /// Detached telemetry collector change stopped before finishing.
    Telemetry,
    /// Detached secret key recovery stopped before finishing.
    SecretKeyRecovery,
    /// Could not write the updater request file.
    Update,
}

impl ApiError {
    /// Reports why a provider refused the supplied credentials.
    fn provider_check(
        code: ApiErrorCode,
        message: &str,
        error: &(impl std::error::Error + 'static),
    ) -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            code,
            format!("{message}: {}", piqueld_core::ErrorChain::chain(error)),
        )
    }

    /// Logs `error` and builds the sanitized 500 response for `kind`.
    fn internal_kind(error: &(impl std::error::Error + 'static), kind: InternalKind) -> Self {
        let (log, code, message) = match kind {
            InternalKind::Manifest => (
                "serialize saved manifest",
                ApiErrorCode::ManifestSerializationFailed,
                "Could not render saved configuration",
            ),
            InternalKind::Dns => (
                "DNS provider change failed",
                ApiErrorCode::DnsProviderChangeFailed,
                "the DNS provider change stopped before it finished; see the daemon's log",
            ),
            InternalKind::Tunnel => (
                "tunnel change failed",
                ApiErrorCode::TunnelChangeFailed,
                "The tunnel change stopped before it finished. Check the daemon log.",
            ),
            InternalKind::Tailnet => (
                "tailnet change failed",
                ApiErrorCode::TailnetChangeFailed,
                "the tailnet change stopped before it finished; see the daemon's log",
            ),
            InternalKind::BuildMachine => (
                "build machine change failed",
                ApiErrorCode::BuildMachineChangeFailed,
                "the build machine change stopped before it finished; see the daemon's log",
            ),
            InternalKind::Addresses => (
                "address change failed",
                ApiErrorCode::AddressesChangeFailed,
                "the address change stopped before it finished; see the daemon's log",
            ),
            InternalKind::Github => (
                "GitHub App change failed",
                ApiErrorCode::GithubChangeFailed,
                "the GitHub App change stopped before it finished; see the daemon's log",
            ),
            InternalKind::Acme => (
                "ACME account change failed",
                ApiErrorCode::AcmeChangeFailed,
                "the ACME account change stopped before it finished; see the daemon's log",
            ),
            InternalKind::Setup => (
                "setup change failed",
                ApiErrorCode::SetupChangeFailed,
                "the setup change stopped before it finished; see the daemon's log",
            ),
            InternalKind::Telemetry => (
                "telemetry collector change failed",
                ApiErrorCode::TelemetryExportChangeFailed,
                "the telemetry collector change stopped before it finished; see the daemon's log",
            ),
            InternalKind::SecretKeyRecovery => (
                "secret key recovery failed",
                ApiErrorCode::SecretKeyRecoveryFailed,
                "secret key recovery stopped before it finished; see the daemon's log",
            ),
            InternalKind::Update => (
                "couldn't ask the updater",
                ApiErrorCode::UpdateRequestFailed,
                "couldn't ask the updater; see the daemon's log",
            ),
        };
        Self::internal(error, log, code, message)
    }
}

impl From<crate::github::GithubError> for ApiError {
    /// Maps a failure to connect the GitHub App: a flow to start again, a
    /// storage failure, or GitHub's failure.
    fn from(error: crate::github::GithubError) -> Self {
        use crate::github::GithubError;
        match error {
            GithubError::UnknownFlow | GithubError::InvalidCode => Self::new(
                StatusCode::BAD_REQUEST,
                ApiErrorCode::GithubFlowUnknown,
                format!("{error}; connect the GitHub App again"),
            ),
            GithubError::Random(_) => {
                log_error!(ERROR, error, "start connecting the GitHub App");
                Self::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ApiErrorCode::GithubStartFailed,
                    "Couldn't start connecting the GitHub App; see the daemon's log",
                )
            }
            GithubError::Unreachable(_)
            | GithubError::Refused { .. }
            | GithubError::Sign(_)
            | GithubError::MissingOwner
            | GithubError::AppMismatch(_) => {
                log_error!(WARN, error, "GitHub request failed");
                Self::new(
                    StatusCode::BAD_GATEWAY,
                    if error.refused() {
                        ApiErrorCode::GithubRefused
                    } else {
                        ApiErrorCode::GithubUnavailable
                    },
                    piqueld_core::ErrorChain::chain(&error),
                )
            }
        }
    }
}

impl From<crate::git::snapshot::SnapshotError> for ApiError {
    /// Maps refused snapshot uploads; Git's output stays in the logs.
    fn from(error: crate::git::snapshot::SnapshotError) -> Self {
        use crate::git::snapshot::SnapshotError;
        let message = error.to_string();
        match error {
            SnapshotError::TooLarge { limit } => Self::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                ApiErrorCode::SnapshotTooLarge,
                format!("{message}; raise the snapshots.max_upload_bytes setting, or upload against a base the repository has"),
            )
            .details(json!({ "limit": limit })),
            SnapshotError::TreeTooLarge { limit } => Self::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                ApiErrorCode::SnapshotTooLarge,
                format!("{message}; raise the checkouts.max_bytes setting, or ignore the files the preview doesn't need"),
            )
            .details(json!({ "limit": limit })),
            SnapshotError::Invalid(_) => Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                ApiErrorCode::SnapshotInvalid,
                message,
            ),
            SnapshotError::BaseUnavailable { prerequisites } => Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                ApiErrorCode::SnapshotBaseUnavailable,
                format!("{message}; push the base, or upload a complete bundle"),
            )
            .details(json!({ "prerequisites": prerequisites })),
            SnapshotError::TimedOut => Self::new(
                StatusCode::REQUEST_TIMEOUT,
                ApiErrorCode::SnapshotTimedOut,
                message,
            ),
            SnapshotError::Internal(error) => {
                log_error!(ERROR, error, "snapshot upload failed");
                Self::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ApiErrorCode::SnapshotUnavailable,
                    message,
                )
            }
        }
    }
}
