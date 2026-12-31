//! Push providers, such as APNs, which deliver an alert to a phone.

use piqueld_core::push::{DeviceAlert, Platform, ProviderToken};

/// What a provider did with an alert.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Delivered {
    /// It accepted the alert for delivery.
    Accepted,
    /// It no longer knows the token, as when the app was removed: the relay
    /// removes the subscription.
    Unregistered,
}

/// Why a provider couldn't take an alert.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    /// The relay has no credentials for the platform.
    #[error("the relay has no credentials for {0}")]
    Unconfigured(Platform),
    /// The provider couldn't be reached. The error leaves out the URL, which
    /// may hold the token.
    #[error("couldn't reach {0}")]
    Unreachable(Platform, #[source] reqwest::Error),
    /// The provider refused the alert for a reason other than its token.
    #[error("{platform} refused with {status}: {reason}")]
    Refused {
        /// The provider's platform.
        platform: Platform,
        /// Its answer's status.
        status: reqwest::StatusCode,
        /// Its name for the reason.
        reason: String,
    },
    /// The request couldn't be signed.
    #[error("couldn't sign the provider's token")]
    Sign(#[from] openssl::error::ErrorStack),
}

/// Delivers alerts to phones.
#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    /// Hands `alert` to the provider of `platform`, for the phone `token`
    /// names.
    ///
    /// # Errors
    /// The provider can't take it now.
    async fn deliver(
        &self,
        platform: Platform,
        token: &ProviderToken,
        alert: &DeviceAlert,
    ) -> Result<Delivered, ProviderError>;
}

/// A provider without credentials, which refuses every alert with
/// [`ProviderError::Unconfigured`].
pub struct Unconfigured;

#[async_trait::async_trait]
impl Provider for Unconfigured {
    async fn deliver(
        &self,
        platform: Platform,
        _token: &ProviderToken,
        _alert: &DeviceAlert,
    ) -> Result<Delivered, ProviderError> {
        Err(ProviderError::Unconfigured(platform))
    }
}
