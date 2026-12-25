//! The failures behind [`StoreError`](crate::StoreError)'s source variants.

/// Declares a cause enum: its own variants, then one variant per listed
/// error type, which converts into it with `?` and displays as the error.
///
/// ```text
/// causes! {
///     /// What a value failed to parse into.
///     pub enum ParseCause {}
///     from { ParseInt(std::num::ParseIntError) }
/// }
/// ```
macro_rules! causes {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident { $($own:tt)* }
        from { $($variant:ident($source:ty)),* $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Debug, thiserror::Error)]
        $vis enum $name {
            $($own)*
            $(
                #[doc = concat!("The value failed as a [`", stringify!($source), "`].")]
                #[error("{0}")]
                $variant(#[from] $source),
            )*
        }
    };
}

causes! {
    /// What a stored value failed to decode into.
    pub enum CorruptCause {
        /// A value that failed a check, described in words.
        #[error("{0}")]
        Described(String),
    }
    from {
        Uuid(uuid::Error),
        Json(serde_json::Error),
        Int(std::num::TryFromIntError),
        Utf8(std::string::FromUtf8Error),
        Serde(serde::de::value::Error),
        EnvironmentIdError(piqueld_core::EnvironmentIdError),
        ApplicationIdError(piqueld_core::ApplicationIdError),
        RouteHostnameError(piqueld_core::manifest::RouteHostnameError),
        ReleaseIdError(piqueld_core::ReleaseIdError),
        EnvironmentNameError(piqueld_core::EnvironmentNameError),
        PreviewSlugError(piqueld_core::names::PreviewSlugError),
        PreviewSlotError(piqueld_core::PreviewSlotError),
        InstanceIdError(piqueld_core::resource::InstanceIdError),
        HostnameError(piqueld_core::manifest::HostnameError),
        GitBranchError(piqueld_core::GitBranchError),
        ApplicationNameError(piqueld_core::names::ApplicationNameError),
        Validation(piqueld_core::ValidationErrors),
        Sha256DigestError(piqueld_core::Sha256DigestError),
        ServiceNameError(piqueld_core::names::ServiceNameError),
        NotificationMessageError(piqueld_core::observability::NotificationMessageError),
        ImmutableImageError(piqueld_core::ImmutableImageError),
        GrantError(piqueld_core::access::GrantError),
        DestinationNameError(piqueld_core::names::DestinationNameError),
        DnsProviderNameError(piqueld_core::names::DnsProviderNameError),
        TailnetHostnameError(piqueld_core::names::TailnetHostnameError),
        SshRepositoryError(piqueld_core::names::SshRepositoryError),
        SshHostKeyError(piqueld_core::names::SshHostKeyError),
        RegistryHostError(piqueld_core::registry::RegistryHostError),
        RegistryUsernameError(piqueld_core::registry::RegistryUsernameError),
        RegistryPasswordError(piqueld_core::registry::RegistryPasswordError),
        TailnetTagError(piqueld_core::names::TailnetTagError),
        InvalidBuilderEndpoint(piqueld_core::build_machine::InvalidBuilderEndpoint),
        UnencryptedBuilder(piqueld_core::build_machine::UnencryptedBuilder),
        VolumeIdError(piqueld_core::VolumeIdError),
        VolumeNameError(piqueld_core::VolumeNameError),
        DockerVolumeNameError(piqueld_core::DockerVolumeNameError),
        GithubLoginError(piqueld_core::github::GithubLoginError),
    }
}

causes! {
    /// What schema metadata failed to read or convert into.
    pub enum SchemaCause {}
    from {
        Int(std::num::TryFromIntError),
    }
}

causes! {
    /// What a caller-supplied value failed to convert or parse into.
    pub enum InputCause {}
    from {
        Int(std::num::TryFromIntError),
        ParseInt(std::num::ParseIntError),
        Json(serde_json::Error),
        ApplicationIdError(piqueld_core::ApplicationIdError),
        ReleaseIdError(piqueld_core::ReleaseIdError),
        EnvironmentIdError(piqueld_core::EnvironmentIdError),
        ApplicationNameError(piqueld_core::names::ApplicationNameError),
    }
}

impl From<std::convert::Infallible> for InputCause {
    /// Never runs: a type that parses from any string, such as `String`, has
    /// no parse failure.
    fn from(never: std::convert::Infallible) -> Self {
        match never {}
    }
}
