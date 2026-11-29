//! Error log events: an error's chain, and the free text it holds apart.

use crate::{
    api::{ApplicationError, WebhookError},
    application::BoundaryError,
};
use piqueld_core::{ValidationError, ValidationErrors};
use piqueld_docker::{
    BuildError, RegisterError,
    command::{CommandError, Streams},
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
/// "message")`.
/// The event records the error's [`chain_line`](piqueld_core::ErrorChain::chain_line)
/// as `error`, and its [`FreeText`] as `output` and `validation_errors`.
macro_rules! log_error {
    ($level:ident, $error:expr, $($event:tt)+) => {{
        use $crate::error_log::LoggedError as _;
        let error = &$error;
        let free_text = (*error).free_text();
        ::tracing::event!(
            ::tracing::Level::$level,
            error = %piqueld_core::ErrorChain::chain_line(error),
            output = free_text.output,
            validation_errors = free_text.validation_errors,
            $($event)+
        )
    }};
}

/// The free-text values an error's chain joins in its text, apart: a failed
/// command's two output streams, and validation errors' records. Logged
/// beside the chain, crafted text in one value can't read as another. A value
/// the chain doesn't hold is `None`, which records no field.
pub(crate) struct FreeText<'a> {
    /// The output streams of the chain's failed command.
    pub(crate) output: Option<DebugValue<Streams<'a>>>,
    /// The records of the chain's validation errors.
    pub(crate) validation_errors: Option<DebugValue<&'a [ValidationError]>>,
}

impl<'a> FreeText<'a> {
    /// Each type that holds free text, found in a chain link.
    const CARRIERS: [Find; 8] = [
        CommandError::found_in,
        BuildError::found_in,
        RegisterError::found_in,
        ValidationErrors::found_in,
        StoreError::found_in,
        BoundaryError::found_in,
        ApplicationError::found_in,
        WebhookError::found_in,
    ];

    /// The free text of `error` and its causes: the first of each value.
    fn of(error: &'a Link) -> Self {
        let carriers = || {
            std::iter::successors(Some(error), |link| (*link).source())
                .flat_map(|link| Self::CARRIERS.iter().filter_map(move |found| found(link)))
        };
        Self {
            output: carriers()
                .find_map(Carrier::output)
                .map(tracing::field::debug),
            validation_errors: carriers()
                .find_map(Carrier::validation_errors)
                .map(tracing::field::debug),
        }
    }
}

/// An error a [`log_error!`] event logs.
pub(crate) trait LoggedError: Error + Sized + 'static {
    /// The free text of this error and its causes.
    fn free_text(&self) -> FreeText<'_> {
        FreeText::of(self)
    }
}

impl<E: Error + 'static> LoggedError for E {}

/// A type that holds free text in a chain link: its own, or that of an error
/// it forwards with `#[error(transparent)]`, which the chain doesn't list.
trait Carrier: Error + 'static {
    /// The output streams of the failed command it holds.
    fn output(&self) -> Option<Streams<'_>> {
        None
    }

    /// The validation errors it holds.
    fn validation_errors(&self) -> Option<&[ValidationError]> {
        None
    }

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
    fn output(&self) -> Option<Streams<'_>> {
        self.failure()
            .map(piqueld_docker::command::CommandFailure::streams)
    }
}

impl Carrier for BuildError {
    fn output(&self) -> Option<Streams<'_>> {
        if let Self::Command(command) = self {
            return command.output();
        }
        None
    }
}

impl Carrier for RegisterError {
    fn output(&self) -> Option<Streams<'_>> {
        if let Self::Buildx(command) = self {
            return command.output();
        }
        None
    }
}

impl Carrier for ValidationErrors {
    fn validation_errors(&self) -> Option<&[ValidationError]> {
        Some(&self.0)
    }
}

impl Carrier for StoreError {
    fn validation_errors(&self) -> Option<&[ValidationError]> {
        if let Self::Validation(errors) = self {
            return errors.validation_errors();
        }
        None
    }
}

impl Carrier for BoundaryError {
    fn validation_errors(&self) -> Option<&[ValidationError]> {
        if let Self::Store(store) = self {
            return store.validation_errors();
        }
        None
    }
}

impl Carrier for ApplicationError {
    fn validation_errors(&self) -> Option<&[ValidationError]> {
        if let Self::Store(store) = self {
            return store.validation_errors();
        }
        if let Self::Runtime(boundary) = self {
            return boundary.validation_errors();
        }
        None
    }
}

impl Carrier for WebhookError {
    fn validation_errors(&self) -> Option<&[ValidationError]> {
        if let Self::Unavailable(application) = self {
            return application.validation_errors();
        }
        None
    }
}

#[cfg(test)]
mod tests;
