//! The failures behind [`StoreError`](crate::StoreError)'s source variants.

/// What a stored value failed to decode into.
#[derive(Debug, thiserror::Error)]
pub enum CorruptCause {
    /// A value that failed a check, described in words.
    #[error("{0}")]
    Described(String),
    /// The value failed as a `Error`.
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    /// The value failed as a `TryFromIntError`.
    #[error("{0}")]
    Int(#[from] std::num::TryFromIntError),
    /// The value failed as a `FromUtf8Error`.
    #[error("{0}")]
    Utf8(#[from] std::string::FromUtf8Error),
    /// The value failed as a `Error`.
    #[error("{0}")]
    Serde(#[from] serde::de::value::Error),
    /// The value failed as a `EnvironmentIdError`.
    #[error("{0}")]
    EnvironmentIdError(#[from] piqueld_core::EnvironmentIdError),
    /// The value failed as a `ApplicationIdError`.
    #[error("{0}")]
    ApplicationIdError(#[from] piqueld_core::ApplicationIdError),
    /// The value failed as a `RouteHostnameError`.
    #[error("{0}")]
    RouteHostnameError(#[from] piqueld_core::manifest::RouteHostnameError),
    /// The value failed as a `ReleaseIdError`.
    #[error("{0}")]
    ReleaseIdError(#[from] piqueld_core::ReleaseIdError),
    /// The value failed as a `EnvironmentNameError`.
    #[error("{0}")]
    EnvironmentNameError(#[from] piqueld_core::EnvironmentNameError),
    /// The value failed as a `PreviewSlugError`.
    #[error("{0}")]
    PreviewSlugError(#[from] piqueld_core::names::PreviewSlugError),
    /// The value failed as a `PreviewSlotError`.
    #[error("{0}")]
    PreviewSlotError(#[from] piqueld_core::PreviewSlotError),
    /// The value failed as a `InstanceIdError`.
    #[error("{0}")]
    InstanceIdError(#[from] piqueld_core::resource::InstanceIdError),
    /// The value failed as a `HostnameError`.
    #[error("{0}")]
    HostnameError(#[from] piqueld_core::manifest::HostnameError),
    /// The value failed as a `GitBranchError`.
    #[error("{0}")]
    GitBranchError(#[from] piqueld_core::GitBranchError),
    /// The value failed as a `ApplicationNameError`.
    #[error("{0}")]
    ApplicationNameError(#[from] piqueld_core::names::ApplicationNameError),
    /// The value failed as a `ValidationErrors`.
    #[error("{0}")]
    Validation(#[from] piqueld_core::ValidationErrors),
    /// The value failed as a `Sha256DigestError`.
    #[error("{0}")]
    Sha256DigestError(#[from] piqueld_core::Sha256DigestError),
    /// The value failed as a `ServiceNameError`.
    #[error("{0}")]
    ServiceNameError(#[from] piqueld_core::names::ServiceNameError),
    /// The value failed as a `NotificationMessageError`.
    #[error("{0}")]
    NotificationMessageError(#[from] piqueld_core::observability::NotificationMessageError),
    /// The value failed as a `ImmutableImageError`.
    #[error("{0}")]
    ImmutableImageError(#[from] piqueld_core::ImmutableImageError),
    /// The value failed as a `GrantError`.
    #[error("{0}")]
    GrantError(#[from] piqueld_core::access::GrantError),
    /// The value failed as a `DestinationNameError`.
    #[error("{0}")]
    DestinationNameError(#[from] piqueld_core::names::DestinationNameError),
    /// The value failed as a `InvalidBuilderEndpoint`.
    #[error("{0}")]
    InvalidBuilderEndpoint(#[from] piqueld_core::build_machine::InvalidBuilderEndpoint),
    /// The value failed as a `VolumeIdError`.
    #[error("{0}")]
    VolumeIdError(#[from] piqueld_core::VolumeIdError),
    /// The value failed as a `VolumeNameError`.
    #[error("{0}")]
    VolumeNameError(#[from] piqueld_core::VolumeNameError),
    /// The value failed as a `DockerVolumeNameError`.
    #[error("{0}")]
    DockerVolumeNameError(#[from] piqueld_core::DockerVolumeNameError),
}

/// What schema metadata failed to read or convert into.
#[derive(Debug, thiserror::Error)]
pub enum SchemaCause {
    /// The value failed as a `TryFromIntError`.
    #[error("{0}")]
    Int(#[from] std::num::TryFromIntError),
}

/// What a caller-supplied value failed to convert or parse into.
#[derive(Debug, thiserror::Error)]
pub enum InputCause {
    /// The value failed as a `TryFromIntError`.
    #[error("{0}")]
    Int(#[from] std::num::TryFromIntError),
    /// The value failed as a `ParseIntError`.
    #[error("{0}")]
    ParseInt(#[from] std::num::ParseIntError),
    /// The value failed as a `Error`.
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    /// The value failed as a `ApplicationIdError`.
    #[error("{0}")]
    ApplicationIdError(#[from] piqueld_core::ApplicationIdError),
    /// The value failed as a `ReleaseIdError`.
    #[error("{0}")]
    ReleaseIdError(#[from] piqueld_core::ReleaseIdError),
    /// The value failed as a `EnvironmentIdError`.
    #[error("{0}")]
    EnvironmentIdError(#[from] piqueld_core::EnvironmentIdError),
    /// The value failed as a `ApplicationNameError`.
    #[error("{0}")]
    ApplicationNameError(#[from] piqueld_core::names::ApplicationNameError),
}

impl From<std::convert::Infallible> for InputCause {
    /// Never runs: a type that parses from any string, such as `String`, has
    /// no parse failure.
    fn from(never: std::convert::Infallible) -> Self {
        match never {}
    }
}
