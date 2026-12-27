//! The addresses piqueld serves itself at, changing its public MCP and
//! webhook hostnames once set up, and moving the dashboard.
use crate::api::{ApplicationError, HostnameChange, PublicHostname};
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{
    Addresses, AddressesChange, DashboardMovePlan, DashboardMoveRequest, DashboardMoveStarted,
    DashboardRollback, Envelope, McpHostnameRequest, WebhookHostnameRequest,
};

use super::access::Audited;
use super::auth::OperatorPeer;
use super::{ApiError, ApiJson, ApiState, detached, ok, openapi::ApiErrors};

/// Reports the addresses piqueld serves itself at: the dashboard's origin,
/// the public MCP hostname and the webhook hostname, each with where it
/// comes from, and how public traffic reaches piqueld now. `configured`
/// means the configuration file sets it, so the API can't change it.
/// `dashboard_move` is a move no administrator has finished yet by signing in
/// at the new address.
#[utoipa::path(get,path="/api/v1/system/addresses",operation_id="addresses",responses((status=200,body=Envelope<Addresses>),ApiErrors<403>))]
pub(super) async fn status(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.addresses_status().await?))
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

/// Checks moving the dashboard to another address, as moving it would, and
/// says what the move involves: the accounts that need a passkey at the new
/// address and what else follows the dashboard's address. Saves nothing.
///
/// Fails like moving it: 409 `integration_pinned` while the configuration
/// file sets the dashboard's address, `setup_pending` before the first
/// account exists, `dashboard_move_unavailable` when the dashboard is
/// already there or another move is pending, `setup_address_not_ready`
/// when nothing serves the address yet, and `hostname_conflict`.
#[utoipa::path(post,path="/api/v1/system/addresses/dashboard/check",operation_id="checkDashboardMove",request_body=DashboardMoveRequest,responses((status=200,body=Envelope<DashboardMovePlan>),ApiErrors<400, 409, 415, 503>))]
pub(super) async fn check_dashboard_move(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    ApiJson(request): ApiJson<DashboardMoveRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state
        .check_dashboard_move(identity.actor(), request.address)
        .await?))
}

/// Moves the dashboard to another address on this host, the tailnet or the
/// private gateway, never a public one, and restarts piqueld there.
///
/// The move stays pending until an administrator signs in with a passkey at
/// the new address. Until then `rollBackDashboardMove` undoes it, and piqueld
/// does so itself when it can't start there or its configuration file sets
/// another address.
///
/// Returns a one-time enrollment link that adds a passkey to the caller's
/// account at the new address. Needs an account with a passkey sign-in
/// within 2 minutes; the host operator can't move the dashboard. Fails like
/// `checkDashboardMove`.
#[utoipa::path(put,path="/api/v1/system/addresses/dashboard",operation_id="moveDashboard",request_body=DashboardMoveRequest,
    responses((status=200,body=Envelope<DashboardMoveStarted>),(status=403,response=inline(super::openapi::ReauthenticationResponse)),ApiErrors<400, 409, 415, 503>))]
pub(super) async fn move_dashboard(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(request): ApiJson<DashboardMoveRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        state
            .move_dashboard(&identity, audited.request(), request.address)
            .await
    };
    Ok(ok(
        detached(change, ApplicationError::AddressesChange).await?
    ))
}

/// Rolls back the pending dashboard move: restores the address the dashboard
/// had, and restarts piqueld there.
///
/// Public, but only over the Unix socket and only to the host operator
/// sending no credential, like `authRecoverAdmin`; anyone else gets 404. It
/// revokes the move's enrollment link and leaves the other addresses alone.
/// While the configuration file sets the dashboard's address, it only restores
/// the saved one. Fails with 409 `dashboard_move_unavailable` when no move is
/// pending, such as once an administrator signed in at the new address, or
/// when the configuration file no longer allows the previous address, unless
/// it sets another where piqueld answers a request from its own host.
#[utoipa::path(post,path="/api/v1/system/addresses/dashboard/rollback",operation_id="rollBackDashboardMove",responses((status=200,body=Envelope<DashboardRollback>),ApiErrors<404, 409, 503>))]
pub(super) async fn roll_back_dashboard_move(
    State(state): State<ApiState>,
    _: OperatorPeer,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        state
            .roll_back_dashboard_move(audited.author(&identity))
            .await
    };
    Ok(ok(
        detached(change, ApplicationError::AddressesChange).await?
    ))
}
