//! The authorization server's endpoints on every origin: the authorization
//! endpoint, which only sends the browser to the dashboard's consent page,
//! the token endpoint, and the dynamic client registration endpoint.
use super::{CONSENT_PATH, Issuer};
use crate::api::http::ApiState;
use crate::auth::{
    Auth,
    oauth::{AuthorizationRequest, ClientError, OAuthError, Registration, TokenForm, TokenRequest},
};
use axum::{
    Extension, Form, Json,
    extract::{ConnectInfo, Query, State, rejection::QueryRejection},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
};
use piqueld_core::auth::oauth::AuthorizationParams;
use serde_json::json;
use std::net::SocketAddr;

/// Validates an authorization request for the resource of the origin it
/// came through, then sends the browser to the dashboard's consent page
/// with it, with 303. A refused request gets a plain 400 page and stays: its
/// redirect URI isn't checked against the client's metadata yet.
pub(super) async fn authorize(
    issuer: Issuer,
    State(state): State<ApiState>,
    query: Result<Query<AuthorizationParams>, QueryRejection>,
) -> Response {
    let request = query
        .map_err(OAuthError::Query)
        .and_then(|Query(params)| AuthorizationRequest::parse(&params, &[issuer.resource()]));
    match request {
        Ok(request) => {
            let website = Issuer::website(&state);
            let consent = format!("{}?{}", website.url(CONSENT_PATH), request.query());
            Redirect::to(&consent).into_response()
        }
        Err(error) => (
            StatusCode::BAD_REQUEST,
            format!(
                "This sign-in request is invalid: {}. Start sign-in again from the MCP client.",
                error.guidance()
            ),
        )
            .into_response(),
    }
}

/// Exchanges an authorization code or a refresh token for `issuer`'s resource,
/// sent as a form, for a new access token and refresh token. Errors are RFC
/// 6749 JSON bodies: 400 with `invalid_request`, `invalid_grant` or
/// `unsupported_grant_type`, and 500 `server_error`. Each request counts
/// against its peer's OAuth token throttle, past which it gets 429 with
/// `Retry-After`.
pub(super) async fn token(
    issuer: Issuer,
    Extension(auth): Extension<Auth>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    form: Result<Form<TokenForm>, axum::extract::rejection::FormRejection>,
) -> Response {
    if let Some(response) = auth.throttle_oauth_token(peer.as_deref()).await {
        return response;
    }
    let request = form
        .map_err(OAuthError::Form)
        .and_then(|Form(form)| TokenRequest::try_from(form));
    let exchanged = match request {
        Ok(request) => auth.exchange(&issuer.resource(), request).await,
        Err(error) => Err(error),
    };
    match exchanged {
        Ok(tokens) => Json(tokens).into_response(),
        Err(error) => error.token_response(),
    }
}

/// Registers a client from its metadata, sent as JSON (RFC 7591), answering
/// 201 with its new client ID, which carries the registration, so nothing is
/// stored. A refused registration gets 400 with `invalid_redirect_uri` or
/// `invalid_client_metadata`, and its reason.
pub(super) async fn register(
    request: Result<Json<Registration>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let registered = request
        .map_err(ClientError::Registration)
        .and_then(|Json(registration)| registration.register(piqueld_store::now_secs()));
    match registered {
        Ok(registered) => (StatusCode::CREATED, Json(registered)).into_response(),
        Err(error) => {
            let body =
                json!({"error": error.registration_code(), "error_description": error.guidance()});
            (StatusCode::BAD_REQUEST, Json(body)).into_response()
        }
    }
}

impl ClientError {
    /// How to correct a refused client without returning the submitted values.
    fn guidance(&self) -> &'static str {
        match self {
            Self::InvalidId { .. } => {
                "Use the registered client_id or the exact HTTPS URL of the client metadata document"
            }
            Self::Mismatch(_) => {
                "The client_id in the metadata document must exactly match the document's HTTPS URL"
            }
            Self::InvalidRedirect { .. } => {
                "Use an HTTPS redirect_uri or HTTP on loopback, without credentials, a fragment or an iss parameter"
            }
            Self::UnlistedRedirect(_) => {
                "The redirect_uri must match a callback listed in the client metadata or registration. Check the callback in the MCP client"
            }
            Self::PrivateAddress { .. } => {
                "The client metadata hostname must resolve only to public addresses. Check its DNS records or use dynamic client registration"
            }
            Self::Fetch(error) if error.is_timeout() => {
                "The client metadata request timed out. Check that the HTTPS endpoint responds within five seconds"
            }
            Self::Resolve { .. } | Self::Fetch(_) => {
                "piqueld could not reach the client metadata document. Check DNS and HTTPS connectivity from the server"
            }
            Self::Status(_) => {
                "The client metadata endpoint returned an unsuccessful HTTP status. Check that the document is accessible without signing in or following redirects"
            }
            Self::Malformed(_) => {
                "Check that the client metadata document is valid JSON with the required client fields"
            }
            Self::TooLarge => "Reduce the client metadata document to at most 64 KiB",
            Self::NoPublicMethod => {
                "Include none in token_endpoint_auth_methods_supported in the client metadata document"
            }
            Self::AuthMethod(_) => {
                "This client must support token_endpoint_auth_method none. Choose public client registration without a client secret"
            }
            Self::Registration(_) => "Send client metadata as JSON with a redirect_uris array",
            Self::RedirectCount => "Register 1 to 8 redirect_uris",
            Self::RegistrationTooLarge => "Shorten the client name or register fewer redirect_uris",
        }
    }
}

impl OAuthError {
    /// An error message for the client or consent page that omits request
    /// values and internal causes.
    pub(super) fn guidance(&self) -> &'static str {
        match self {
            Self::Client(error) => error.guidance(),
            Self::InvalidRequest(reason) => reason,
            Self::Query(_) => "Missing or malformed sign-in parameters",
            Self::Form(_) => "Send the token request as a URL-encoded form",
            Self::UnsupportedGrantType(_) => "Use grant_type authorization_code or refresh_token",
            Self::InvalidGrant => {
                "The code or refresh token is no longer valid for this client and endpoint. Reconnect from the MCP client to get a new grant"
            }
            Self::Auth(_) => {
                "piqueld could not issue tokens. Ask the administrator to check the daemon logs before reconnecting"
            }
        }
    }

    /// The RFC 6749 error response of a refused token request: 500 for a
    /// failure to store the tokens, which is logged, else 400.
    fn token_response(&self) -> Response {
        let status = match self {
            Self::Auth(_) => {
                log_error!(ERROR, *self, "an OAuth token request failed");
                StatusCode::INTERNAL_SERVER_ERROR
            }
            Self::InvalidRequest(_)
            | Self::Query(_)
            | Self::Form(_)
            | Self::Client(_)
            | Self::InvalidGrant
            | Self::UnsupportedGrantType(_) => StatusCode::BAD_REQUEST,
        };
        let body = json!({"error": self.code(), "error_description": self.guidance()});
        (status, Json(body)).into_response()
    }
}
