//! The API of the dashboard's consent page, where a signed-in account
//! reviews an MCP client's authorization request and approves it.
use super::Issuer;
use crate::api::http::{
    ApiError, ApiJson, ApiState,
    access::{AuditDetail, Audited},
    openapi::{ApiErrors, ReauthenticationResponse},
};
use crate::auth::{
    Auth, Identity,
    oauth::{AuthorizationRequest, ClientId, OAuthError},
};
use axum::{
    Extension, Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use piqueld_core::{
    ApiErrorCode,
    auth::oauth::{
        AuthorizationParams, ClientRegistration, OAuthApproval, OAuthApproved, OAuthClientView,
    },
};

impl From<OAuthError> for ApiError {
    /// Invalid requests and refused clients are 400 `oauth_request_invalid`,
    /// with guidance for the client. Failures to create the agent keep
    /// their own status.
    fn from(error: OAuthError) -> Self {
        match error {
            OAuthError::Auth(error) => error.into(),
            OAuthError::InvalidRequest(_)
            | OAuthError::Query(_)
            | OAuthError::Form(_)
            | OAuthError::Client(_)
            | OAuthError::InvalidGrant
            | OAuthError::UnsupportedGrantType(_) => Self::new(
                StatusCode::BAD_REQUEST,
                ApiErrorCode::OAuthRequestInvalid,
                error.guidance(),
            ),
        }
    }
}

/// Reviews an MCP client's OAuth authorization request.
///
/// Validates the request's parameters, as the authorization endpoint passed
/// them to the consent page, and fetches the client's metadata document,
/// or reads its registration from its ID, which must list the redirect URI.
/// Returns the client's name, whether it registered itself, where it
/// sends the browser back, and the longest lifetime an agent may have. 400
/// `oauth_request_invalid` names what was refused. Only an account signed
/// in with its full access, which alone can approve, may ask: others get
/// 403 `credential_scoped`.
#[utoipa::path(
    post,
    path = "/api/v1/auth/oauth/client",
    operation_id = "authOauthClient",
    request_body = AuthorizationParams,
    responses((status = 200, body = OAuthClientView), ApiErrors<400, 403>)
)]
pub(super) async fn client(
    State(state): State<ApiState>,
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    ApiJson(params): ApiJson<AuthorizationParams>,
) -> Result<Json<OAuthClientView>, ApiError> {
    let request = AuthorizationRequest::parse(&params, &Issuer::resources(&state))?;
    let client = auth.oauth_client(&identity, &request).await?;
    Ok(Json(OAuthClientView {
        client_id: client.id.as_str().to_owned(),
        client_name: client.name.clone(),
        registered: matches!(client.id, ClientId::Registered(..)),
        redirect_uri: request.redirect_uri.as_str().to_owned(),
        redirect_host: request.redirect_uri.host().to_owned(),
        deny_url: request.redirect(&[("error", "access_denied")]),
        resource: request.resource,
        max_days: auth.max_agent_days(),
    }))
}

/// Approves an MCP client's OAuth authorization request.
///
/// Creates an agent for the signed-in account with the given name, grants
/// and lifetime, recorded with the client it was issued to, and a
/// single-use authorization code that expires within a minute. Returns the
/// client's redirect URI with the code, for the browser to follow. Like
/// creating any agent, it needs a passkey sign-in within the last 2 minutes,
/// grants agents may hold within the account's own, and a lifetime within
/// `auth.max_agent_days`.
#[utoipa::path(
    post,
    path = "/api/v1/auth/oauth/approve",
    operation_id = "authOauthApprove",
    request_body = OAuthApproval,
    responses(
        (status = 200, body = OAuthApproved),
        (status = 403, response = inline(ReauthenticationResponse)),
        ApiErrors<400>,
    )
)]
pub(super) async fn approve(
    State(state): State<ApiState>,
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(approval): ApiJson<OAuthApproval>,
) -> Response {
    let detail = AuditDetail(format!(
        "approve_oauth agent {:?} for {:?}",
        approval.name,
        ClientRegistration::describe(&approval.request.client_id)
    ));
    let approved = async {
        let request = AuthorizationRequest::parse(&approval.request, &Issuer::resources(&state))?;
        auth.approve_oauth(&identity, audited.request(), &request, &approval)
            .await
    };
    let mut response = match approved.await {
        Ok(redirect_url) => Json(OAuthApproved { redirect_url }).into_response(),
        Err(error) => ApiError::from(error).into_response(),
    };
    response.extensions_mut().insert(detail);
    response
}
