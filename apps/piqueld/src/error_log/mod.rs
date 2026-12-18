//! Error log events: an error's chain, and the free text it holds apart.
//!
//! The daemon logs an error with `log_error!`, never with its fields alone,
//! so the free text its chain joins in its text, such as a failed command's
//! output, is also recorded apart. An error type that holds free text, or
//! forwards an error that does with `#[error(transparent)]`, implements
//! [`Carrier`] and is listed in [`FreeText::CARRIERS`].

use crate::{
    api::{ApplicationError, WebhookError},
    application::BoundaryError,
    reconcile::RollbackError,
    tailnet::{self, TailnetError},
};
use piqueld_core::{ValidationError, ValidationErrors};
use piqueld_docker::{
    BuildError, RegisterError,
    command::{CommandError, CommandFailure, Streams},
};
use piqueld_store::StoreError;
use std::error::Error;
use tracing::field::DebugValue;

/// A link of an error chain.
type Link = dyn Error + 'static;

/// Finds a [`Carrier`] in a link: [`Carrier::found_in`].
type Find = fn(&Link) -> Option<&dyn Carrier>;

/// Logs `error` at a [`tracing::Level`] (`WARN`, `ERROR`, …), then the event's
/// own fields and message: `log_error!(WARN, error, certificate = %name,
/// "message")`. `error` is the error itself, so a reference to one is passed
/// as `*error`.
/// The event records the error's [`chain_line`](piqueld_core::ErrorChain::chain_line)
/// as `error`, and its [`FreeText`] as `output`, `stderr` and
/// `validation_errors`.
macro_rules! log_error {
    ($level:ident, $error:expr, $($event:tt)+) => {{
        let error = &$error;
        let free_text = $crate::error_log::FreeText::of(error);
        ::tracing::event!(
            ::tracing::Level::$level,
            error = %piqueld_core::ErrorChain::chain_line(&error),
            output = free_text.output,
            stderr = free_text.stderr,
            validation_errors = free_text.validation_errors,
            $($event)+
        )
    }};
}

/// The free-text values an error's chain joins in its text, apart: a failed
/// command's two output streams, or its standard error alone, and validation
/// errors' records. Logged beside the chain, crafted text in one value can't
/// read as another. A value the chain doesn't hold is `None`, which records
/// no field.
pub(crate) struct FreeText<'a> {
    /// The output streams of the chain's failed command.
    pub(crate) output: Option<DebugValue<Streams<'a>>>,
    /// The standard error of the chain's failed command that keeps no stdout.
    pub(crate) stderr: Option<&'a str>,
    /// The records of the chain's validation errors.
    pub(crate) validation_errors: Option<DebugValue<&'a [ValidationError]>>,
}

impl<'a> FreeText<'a> {
    /// No free text.
    const NONE: Self = Self {
        output: None,
        stderr: None,
        validation_errors: None,
    };

    /// Each type that holds free text, found in a chain link.
    const CARRIERS: [Find; 11] = [
        CommandError::found_in,
        BuildError::found_in,
        RegisterError::found_in,
        ValidationErrors::found_in,
        StoreError::found_in,
        BoundaryError::found_in,
        ApplicationError::found_in,
        WebhookError::found_in,
        RollbackError::found_in,
        tailnet::CommandError::found_in,
        TailnetError::found_in,
    ];

    /// The free text of `error` and its causes: the first of each value.
    pub(crate) fn of(error: &'a Link) -> Self {
        std::iter::successors(Some(error), |link| (*link).source())
            .filter_map(|link| Self::CARRIERS.iter().find_map(|found| found(link)))
            .map(Carrier::free_text)
            .fold(Self::NONE, Self::or)
    }

    /// Each value of `self`, or else of `other`.
    fn or(self, other: Self) -> Self {
        Self {
            output: self.output.or(other.output),
            stderr: self.stderr.or(other.stderr),
            validation_errors: self.validation_errors.or(other.validation_errors),
        }
    }
}

/// A type that holds free text in a chain link: its own, or that of an error
/// it forwards with `#[error(transparent)]`, which the chain doesn't list.
/// An enum matches each of its variants, so a new variant says what it
/// forwards; a new type that forwards a carrier joins [`FreeText::CARRIERS`].
trait Carrier: Error + 'static {
    /// The free text it holds or forwards.
    fn free_text(&self) -> FreeText<'_>;

    /// `link` as this type, if it is one, or a `Box` of one, as a boxed
    /// `#[source]` is.
    fn found_in(link: &Link) -> Option<&dyn Carrier>
    where
        Self: Sized,
    {
        link.downcast_ref::<Self>()
            .or_else(|| link.downcast_ref::<Box<Self>>().map(|carrier| &**carrier))
            .map(|carrier| carrier as &dyn Carrier)
    }
}

impl Carrier for CommandError {
    fn free_text(&self) -> FreeText<'_> {
        FreeText {
            output: self
                .failure()
                .map(CommandFailure::streams)
                .map(tracing::field::debug),
            ..FreeText::NONE
        }
    }
}

impl Carrier for ValidationErrors {
    fn free_text(&self) -> FreeText<'_> {
        FreeText {
            validation_errors: Some(tracing::field::debug(&self.0)),
            ..FreeText::NONE
        }
    }
}

impl Carrier for BuildError {
    fn free_text(&self) -> FreeText<'_> {
        match self {
            Self::Command(command) => command.free_text(),
            Self::Inputs
            | Self::Directory(_)
            | Self::Builder(_)
            | Self::Platform(_)
            | Self::ReadMetadata(_)
            | Self::DecodeMetadata(_)
            | Self::Digest(_)
            | Self::Tag(_)
            | Self::Pull(_)
            | Self::Log(_) => FreeText::NONE,
        }
    }
}

impl Carrier for RegisterError {
    fn free_text(&self) -> FreeText<'_> {
        match self {
            Self::Buildx(command) => command.free_text(),
            Self::Registry(_) | Self::CertificateAuthorities | Self::Remove(_) => FreeText::NONE,
        }
    }
}

impl Carrier for StoreError {
    fn free_text(&self) -> FreeText<'_> {
        match self {
            Self::Validation(errors) => errors.free_text(),
            Self::Edit(_)
            | Self::Secret(_)
            | Self::Hostname(_)
            | Self::Environment(_)
            | Self::Database
            | Self::DatabaseSource(_)
            | Self::SchemaMismatch
            | Self::SchemaMismatchSource(_)
            | Self::PathSource(_)
            | Self::NotFound
            | Self::GenerationConflict { .. }
            | Self::IdentityConflict
            | Self::ReplayConflict
            | Self::Busy
            | Self::RepositoryManaged
            | Self::Promotion(_)
            | Self::Destination(_)
            | Self::DnsProvider(_)
            | Self::TailnetServices(_)
            | Self::Setting(_)
            | Self::Retry(_)
            | Self::Restore(_)
            | Self::Volume(_)
            | Self::AlreadyExists
            | Self::GithubAppConnected
            | Self::Lockout(_)
            | Self::Denied(_)
            | Self::CredentialRevoked
            | Self::Corrupt
            | Self::CorruptSource(_)
            | Self::IllegalTransition
            | Self::InvalidInput
            | Self::HistoryExpired
            | Self::InvalidInputSource(_) => FreeText::NONE,
        }
    }
}

impl Carrier for BoundaryError {
    fn free_text(&self) -> FreeText<'_> {
        match self {
            Self::Store(store) => store.free_text(),
            Self::Runtime(_)
            | Self::GitBuild(_)
            | Self::Compilation(_)
            | Self::ImageUnavailable(_) => FreeText::NONE,
        }
    }
}

impl Carrier for ApplicationError {
    fn free_text(&self) -> FreeText<'_> {
        match self {
            Self::Store(store) | Self::DnsProviderApply(store) => store.free_text(),
            Self::Runtime(boundary) => boundary.free_text(),
            Self::PreconditionRequired
            | Self::InvalidPagination
            | Self::InvalidLogQuery
            | Self::InvalidTrafficQuery
            | Self::EmptyTailscaleRequest
            | Self::ServiceNotRunning
            | Self::AppsNodeName(_)
            | Self::ConfigurationUnavailable
            | Self::ManifestSerialization(_)
            | Self::PlanBlocked(_)
            | Self::RepositoryUnavailable { .. }
            | Self::Snapshot(_)
            | Self::Busy(_)
            | Self::UpdateUnavailable(_)
            | Self::UpdateRunning
            | Self::IntegrationPinned(_)
            | Self::DnsProviderCheck(_)
            | Self::DnsProviderChange(_)
            | Self::TunnelConflict(_)
            | Self::Tunnel(_)
            | Self::TunnelChange(_)
            | Self::TailnetChange(_)
            | Self::TailscaleMissing(_)
            | Self::TailnetServicesCheck(_)
            | Self::TelemetryExportInvalid(_)
            | Self::TelemetryExportCheck(_)
            | Self::TelemetryExportChange(_)
            | Self::AddressesChange(_)
            | Self::GithubChange(_)
            | Self::PublicAddressLocal(_)
            | Self::AcmeSettings(_)
            | Self::AcmeCheck(_)
            | Self::AcmeChange(_)
            | Self::DashboardZone(_)
            | Self::DashboardInUse(_)
            | Self::DashboardMove(_)
            | Self::SetupAddressNotReady(_)
            | Self::SetupRestarting
            | Self::WebhookHostnameMissing
            | Self::HostnameConflict(_)
            | Self::SetupChange(_)
            | Self::Auth(_)
            | Self::UpdateFile { .. }
            | Self::Github(_) => FreeText::NONE,
        }
    }
}

impl Carrier for WebhookError {
    fn free_text(&self) -> FreeText<'_> {
        match self {
            Self::Unavailable(application) => application.free_text(),
            Self::Unauthorized => FreeText::NONE,
        }
    }
}

impl Carrier for RollbackError {
    fn free_text(&self) -> FreeText<'_> {
        match self {
            Self::Store(store) => store.free_text(),
            Self::NothingToRestore | Self::Images(_) => FreeText::NONE,
        }
    }
}

impl Carrier for tailnet::CommandError {
    fn free_text(&self) -> FreeText<'_> {
        match self {
            Self::Failed { stderr, .. } => FreeText {
                stderr: Some(stderr),
                ..FreeText::NONE
            },
            Self::TimedOut { .. }
            | Self::Spawn(_)
            | Self::CaptureStdout
            | Self::CaptureStderr
            | Self::ReadOutput { .. }
            | Self::Wait(_) => FreeText::NONE,
        }
    }
}

impl Carrier for TailnetError {
    fn free_text(&self) -> FreeText<'_> {
        match self {
            Self::Command(command) => command.free_text(),
            Self::MissingProgram(_)
            | Self::LocalApi(_)
            | Self::AppsNodeName(_)
            | Self::NoLoginPending(_)
            | Self::SharedSocket { .. }
            | Self::SharedUser
            | Self::NotRunning { .. }
            | Self::NoDnsName
            | Self::Certificate(_)
            | Self::InvalidCertificate(_)
            | Self::BindForwarder(_)
            | Self::ForwarderAddress(_)
            | Self::ForwardAccepting { .. }
            | Self::ForwardUnreachable { .. }
            | Self::ForwardTimedOut { .. }
            | Self::PortServed { .. }
            | Self::Forward(_)
            | Self::PortTakenOver { .. }
            | Self::PrepareState { .. }
            | Self::Login(_)
            | Self::ExitedDuringLogin(_)
            | Self::RemoveStaleSocket(_)
            | Self::Start(_)
            | Self::CaptureLogs
            | Self::ExitedDuringStartup(_)
            | Self::StartupTimedOut { .. }
            | Self::Process(_)
            | Self::Exited(_)
            | Self::Supervisor(_) => FreeText::NONE,
        }
    }
}

#[cfg(test)]
mod tests;
