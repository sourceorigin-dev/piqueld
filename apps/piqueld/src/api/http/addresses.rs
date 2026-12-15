//! The addresses piqueld serves itself at, and changing its public MCP and
//! webhook hostnames once set up.
use crate::api::{ApplicationError, HostnameChange, PublicHostname};
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{
    Addresses, AddressesChange, Envelope, McpHostnameRequest, WebhookHostnameRequest,
};

use super::access::Audited;
use super::{ApiError, ApiJson, ApiState, detached, ok, openapi::ApiErrors};

/// Reports the addresses piqueld serves itself at: the dashboard's origin,
/// the public MCP hostname and the webhook hostname, each with where it
/// comes from, and how public traffic reaches piqueld now. `configured`
/// means the configuration file sets it, so the API can't change it.
#[utoipa::path(get,path="/api/v1/system/addresses",operation_id="addresses",responses((status=200,body=Envelope<Addresses>),ApiErrors<403>))]
pub(super) async fn status(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.addresses()))
}

/// Serves the MCP endpoint at `https://<hostname>`, for agents on the
/// internet such as claude.ai, once piqueld restarts.
///
/// Saves the hostname and restarts piqueld when it changes. Fails with 409
/// `integration_pinned` while the configuration file sets
/// `ingress.mcp_hostname` to another hostname, and 409 `hostname_conflict` when it is another of
/// the installation's hostnames or an application route overlaps it.
#[utoipa::path(put,path="/api/v1/system/addresses/mcp",operation_id="setMcpHostname",request_body=McpHostnameRequest,responses((status=200,body=Envelope<AddressesChange>),ApiErrors<400, 409, 415, 503>))]
pub(super) async fn set_mcp(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(request): ApiJson<McpHostnameRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        let author = audited.author(&identity);
        state.set_mcp_hostname(author, Some(request.hostname)).await
    };
    Ok(ok(
        detached(change, ApplicationError::AddressesChange).await?
    ))
}

/// Stops serving the MCP endpoint on a public hostname once piqueld
/// restarts. Agents on the tailnet still reach it at the dashboard's
/// address.
///
/// Restarts piqueld when a hostname was set. Fails with 409
/// `integration_pinned` while the configuration file sets
/// `ingress.mcp_hostname`.
#[utoipa::path(delete,path="/api/v1/system/addresses/mcp",operation_id="removeMcpHostname",responses((status=200,body=Envelope<AddressesChange>),ApiErrors<409, 503>))]
pub(super) async fn remove_mcp(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        state
            .set_mcp_hostname(audited.author(&identity), None)
            .await
    };
    Ok(ok(
        detached(change, ApplicationError::AddressesChange).await?
    ))
}

/// Receives GitHub webhook deliveries at `https://<hostname>/hooks/github`
/// once piqueld restarts, and serves nothing else on it.
///
/// Saves the hostname and restarts piqueld when it changes. The gateway
/// forwards it while public traffic is on; otherwise only a reverse proxy of
/// your own does, and no listener is turned on. A connected GitHub App keeps
/// its webhook URL on GitHub: `github_app` says what to change there. Fails
/// with 409 `integration_pinned` while the configuration file sets
/// `ingress.webhook_hostname` to another hostname, and 409 `hostname_conflict` when it is
/// another of the installation's hostnames or an application route overlaps
/// it.
#[utoipa::path(put,path="/api/v1/system/addresses/webhook",operation_id="setWebhookHostname",request_body=WebhookHostnameRequest,responses((status=200,body=Envelope<AddressesChange>),ApiErrors<400, 409, 415, 503>))]
pub(super) async fn set_webhook(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(request): ApiJson<WebhookHostnameRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        let author = audited.author(&identity);
        state
            .change_hostname(
                author,
                PublicHostname::Webhooks,
                Some(request.hostname),
                HostnameChange::Save,
            )
            .await
    };
    Ok(ok(
        detached(change, ApplicationError::AddressesChange).await?
    ))
}

/// Checks a webhook hostname as setting it would, and returns the change it
/// would make, without saving it or restarting.
///
/// Fails like setting it: 409 `integration_pinned` while the configuration
/// file sets `ingress.webhook_hostname` to another hostname, and 409 `hostname_conflict` when it
/// is another of the installation's hostnames or an application route
/// overlaps it.
#[utoipa::path(post,path="/api/v1/system/addresses/webhook/check",operation_id="checkWebhookHostname",request_body=WebhookHostnameRequest,responses((status=200,body=Envelope<AddressesChange>),ApiErrors<400, 409, 415, 503>))]
pub(super) async fn check_webhook(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    ApiJson(request): ApiJson<WebhookHostnameRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state
        .change_hostname(
            identity.actor(),
            PublicHostname::Webhooks,
            Some(request.hostname),
            HostnameChange::Check,
        )
        .await?))
}

/// Stops receiving GitHub webhook deliveries on a public hostname once
/// piqueld restarts. Applications that deploy on push with the webhook stop
/// following pushes.
///
/// Restarts piqueld when a hostname was set. A connected GitHub App keeps
/// sending pushes: `github_app` says what to change on GitHub. Fails with
/// 409 `integration_pinned` while the configuration file sets
/// `ingress.webhook_hostname`.
#[utoipa::path(delete,path="/api/v1/system/addresses/webhook",operation_id="removeWebhookHostname",responses((status=200,body=Envelope<AddressesChange>),ApiErrors<409, 503>))]
pub(super) async fn remove_webhook(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        state
            .change_hostname(
                audited.author(&identity),
                PublicHostname::Webhooks,
                None,
                HostnameChange::Save,
            )
            .await
    };
    Ok(ok(
        detached(change, ApplicationError::AddressesChange).await?
    ))
}
