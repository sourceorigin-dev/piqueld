//! Who a request comes from, and how the relay refuses one.

use crate::{
    Relay,
    limits::RetryAfter,
    storage::{StorageError, digest},
};
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::{StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use piqueld_core::ErrorChain as _;
use piqueld_core::push::{Credential, InstallationId, RelayError, RelayErrorCode};
use serde::de::DeserializeOwned;

/// An authenticated installation, admitted by its request limit.
pub(crate) struct Caller {
    /// The installation.
    pub(crate) installation: InstallationId,
    /// The digest of the secret the request used.
    pub(crate) used: Vec<u8>,
}

/// A [`Caller`] asking for its removal. The request doesn't count as a use, so
/// an installation the relay fails to remove still expires on time.
pub(crate) struct Leaving(pub(crate) Caller);

/// A refused request, answered with a [`RelayError`].
#[derive(Debug)]
pub(crate) struct Refusal {
    /// Why.
    code: RelayErrorCode,
    /// The reason in words.
    message: String,
    /// When to retry, for [`RelayErrorCode::RateLimited`].
    retry_after: Option<RetryAfter>,
}

impl Refusal {
    /// A refusal for `code`, saying `message`.
    pub(crate) fn new(code: RelayErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retry_after: None,
        }
    }

    /// The answer to a request without a known credential.
    pub(crate) fn unauthorized() -> Self {
        Self::new(
            RelayErrorCode::Unauthorized,
            "authenticate with an enrolled installation's credential",
        )
    }

    /// The answer to a request about a subscription the caller lacks.
    pub(crate) fn not_found() -> Self {
        Self::new(
            RelayErrorCode::NotFound,
            "the installation has no such subscription",
        )
    }

    /// The answer to a request over its limit.
    pub(crate) fn rate_limited(retry_after: RetryAfter) -> Self {
        Self {
            retry_after: Some(retry_after),
            ..Self::new(RelayErrorCode::RateLimited, "too many requests")
        }
    }

    /// The status `code` answers with.
    const fn status(code: RelayErrorCode) -> StatusCode {
        match code {
            RelayErrorCode::Unauthorized => StatusCode::UNAUTHORIZED,
            RelayErrorCode::NotFound => StatusCode::NOT_FOUND,
            RelayErrorCode::InvalidRequest => StatusCode::BAD_REQUEST,
            RelayErrorCode::SubscriptionLimit => StatusCode::CONFLICT,
            RelayErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            RelayErrorCode::Unregistered => StatusCode::GONE,
            RelayErrorCode::ProviderUnavailable => StatusCode::SERVICE_UNAVAILABLE,
            RelayErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl From<StorageError> for Refusal {
    fn from(error: StorageError) -> Self {
        tracing::error!(error = %error.chain(), "the relay's database failed");
        Self::new(RelayErrorCode::Internal, "the relay failed")
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let body = axum::Json(RelayError {
            code: self.code,
            message: self.message,
        });
        let status = Self::status(self.code);
        match self.retry_after {
            Some(RetryAfter(wait)) => (
                status,
                [(
                    header::RETRY_AFTER,
                    wait.as_millis().div_ceil(1000).max(1).to_string(),
                )],
                body,
            )
                .into_response(),
            None => (status, body).into_response(),
        }
    }
}

impl Caller {
    /// The installation `parts` authenticate, once its limit admits them.
    ///
    /// # Errors
    /// Refuses a missing or unknown credential, and requests over the limit.
    async fn authenticate(parts: &Parts, relay: &Relay) -> Result<Self, Refusal> {
        let credential = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(Credential::from_authorization)
            .ok_or_else(Refusal::unauthorized)?;
        let used = digest(&credential.secret);
        if !relay.accepts(&credential.installation, &used).await? {
            return Err(Refusal::unauthorized());
        }
        relay
            .installations
            .admit(credential.installation.clone())
            .map_err(Refusal::rate_limited)?;
        Ok(Self {
            installation: credential.installation,
            used,
        })
    }
}

impl FromRequestParts<Relay> for Caller {
    type Rejection = Refusal;

    async fn from_request_parts(parts: &mut Parts, relay: &Relay) -> Result<Self, Refusal> {
        let caller = Self::authenticate(parts, relay).await?;
        if relay.record_use(&caller.installation, &caller.used).await? {
            Ok(caller)
        } else {
            Err(Refusal::unauthorized())
        }
    }
}

impl FromRequestParts<Relay> for Leaving {
    type Rejection = Refusal;

    async fn from_request_parts(parts: &mut Parts, relay: &Relay) -> Result<Self, Refusal> {
        Caller::authenticate(parts, relay).await.map(Self)
    }
}

/// A JSON body of type `T`, refused with [`RelayErrorCode::InvalidRequest`]
/// when it isn't one.
pub(crate) struct Body<T>(pub(crate) T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Body<T> {
    type Rejection = Refusal;

    async fn from_request(request: Request, state: &S) -> Result<Self, Refusal> {
        axum::Json::<T>::from_request(request, state)
            .await
            .map(|axum::Json(body)| Self(body))
            .map_err(|rejection| {
                Refusal::new(RelayErrorCode::InvalidRequest, rejection.body_text())
            })
    }
}
