//! The authorization server's endpoints on every origin: the authorization
//! endpoint, which only sends the browser to the dashboard's consent page,
//! the token endpoint, and the dynamic client registration endpoint.
use super::{CONSENT_PATH, Issuer};
use crate::api::http::ApiState;
use crate::auth::{
    Auth,
    oauth::{AuthorizationRequest, OAuthError, Registration, TokenForm, TokenRequest},
};
use axum::{
    Extension, Form, Json,
    extract::{ConnectInfo, Query, State},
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
    Query(params): Query<AuthorizationParams>,
) -> Response {
    match AuthorizationRequest::parse(&params, &[issuer.resource()]) {
        Ok(request) => {
            let website = Issuer::website(&state);
            let consent = format!("{}?{}", website.url(CONSENT_PATH), request.query());
            Redirect::to(&consent).into_response()
        }
        Err(error) => (
            StatusCode::BAD_REQUEST,
            format!("This sign-in request is invalid: {error}"),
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
        .map_err(|rejection| ("invalid_client_metadata", rejection.body_text()))
        .and_then(|Json(registration)| {
            (registration.register(piqueld_store::now_secs()))
                .map_err(|error| (error.registration_code(), error.to_string()))
        });
    match registered {
        Ok(registered) => (StatusCode::CREATED, Json(registered)).into_response(),
        Err((code, description)) => {
            let body = json!({"error": code, "error_description": description});
            (StatusCode::BAD_REQUEST, Json(body)).into_response()
        }
    }
}

impl OAuthError {
    /// The RFC 6749 error response of a refused token request: 500 for a
    /// failure to store the tokens, which is logged, else 400.
    fn token_response(&self) -> Response {
        let status = match self {
            Self::Auth(_) => {
                log_error!(ERROR, *self, "an OAuth token request failed");
                StatusCode::INTERNAL_SERVER_ERROR
            }
            Self::InvalidRequest(_)
            | Self::Form(_)
            | Self::Client(_)
            | Self::InvalidGrant
            | Self::UnsupportedGrantType(_) => StatusCode::BAD_REQUEST,
        };
        let body = json!({"error": self.code(), "error_description": self.to_string()});
        (status, Json(body)).into_response()
    }
}
