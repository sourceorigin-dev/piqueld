//! piqueld's tailnet node endpoints: its status, and connecting and
//! disconnecting it.
use crate::api::ApplicationError;
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{Envelope, TailnetNodeRequest, TailnetStatus};

use super::access::Audited;
use super::{ApiError, ApiJson, ApiState, ok, openapi::ApiErrors};

/// Reports piqueld's tailnet node: whether it is connected, the URL that
/// logs it in while it waits for one (`settings:manage` only), and its
/// address once it runs.
///
/// Needs `system:read` or `settings:manage`. `source` is `configured` while
/// the configuration file's `[tailscale]` sets the node, which then can't be
/// connected or disconnected here.
#[utoipa::path(get,path="/api/v1/system/tailnet",operation_id="tailnet",responses((status=200,body=Envelope<TailnetStatus>),ApiErrors<403, 503>))]
pub(super) async fn status(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    let mut status = state.tailnet_status();
    identity.redact_tailnet(&mut status);
    Ok(ok(status))
}

/// Connects piqueld's tailnet node as `hostname`, or renames it.
///
/// The node starts in the background: poll `GET /api/v1/system/tailnet`
/// for the URL that logs it in, then for its address. Connecting again
/// retries a node that failed. Fails with 409 `integration_pinned` while
/// the configuration file sets `[tailscale]`, or 409 `tailscale_missing`
/// if piqueld can't run `tailscaled` or `tailscale` from its `PATH`.
#[utoipa::path(put,path="/api/v1/system/tailnet",operation_id="connectTailnet",request_body=TailnetNodeRequest,responses((status=200,body=Envelope<TailnetStatus>),ApiErrors<400, 409, 415, 503>))]
pub(super) async fn connect(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(request): ApiJson<TailnetNodeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let change =
        async move { (state.connect_tailnet(audited.author(&identity), request.hostname)).await };
    Ok(ok(detached(change).await?))
}

/// Disconnects piqueld's tailnet node and stops it.
///
/// Its login stays in the data directory, so connecting it again needs no
/// new login. Fails with 404 when it isn't connected, and 409
/// `integration_pinned` while the configuration file sets `[tailscale]`.
#[utoipa::path(delete,path="/api/v1/system/tailnet",operation_id="disconnectTailnet",responses((status=200,body=Envelope<TailnetStatus>),ApiErrors<404, 409, 503>))]
pub(super) async fn disconnect(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move { (state.disconnect_tailnet(audited.author(&identity))).await };
    Ok(ok(detached(change).await?))
}

/// Runs `change` in its own task, which a client disconnecting doesn't
/// stop, so a stored change is always applied, and returns its result.
///
/// # Errors
/// Returns `change`'s error, or [`ApplicationError::TailnetChange`] when
/// its task panicked or was cancelled.
async fn detached<T: Send + 'static>(
    change: impl Future<Output = Result<T, ApplicationError>> + Send + 'static,
) -> Result<T, ApplicationError> {
    (tokio::spawn(change).await).map_err(ApplicationError::TailnetChange)?
}
