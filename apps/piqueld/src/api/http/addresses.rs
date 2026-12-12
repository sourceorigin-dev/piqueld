//! The addresses piqueld serves itself at, and changing its public MCP
//! hostname once set up.
use crate::api::ApplicationError;
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::api::{Addresses, AddressesChange, Envelope, McpHostnameRequest};

use super::access::Audited;
use super::{ApiError, ApiJson, ApiState, ok, openapi::ApiErrors};

/// Reports the addresses piqueld serves itself at: the dashboard's origin
/// and the public MCP hostname, each with where it comes from. `configured`
/// means the configuration file sets it, so the API can't change it.
#[utoipa::path(get,path="/api/v1/system/addresses",operation_id="addresses",responses((status=200,body=Envelope<Addresses>),ApiErrors<403>))]
pub(super) async fn status(State(state): State<ApiState>) -> impl IntoResponse {
    ok(state.addresses())
}

/// Serves the MCP endpoint at `https://<hostname>`, for agents on the
/// internet such as claude.ai, once piqueld restarts.
///
/// Saves the hostname and restarts piqueld when it changes. Fails with 409
/// `integration_pinned` while the configuration file sets
/// `ingress.mcp_hostname`, and 409 `hostname_conflict` when it is another of
/// the installation's hostnames.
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
    Ok(ok(detached(change).await?))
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
    Ok(ok(detached(change).await?))
}

/// Runs `change` in its own task, which a client disconnecting doesn't
/// stop, so a stored change always restarts piqueld, and returns its result.
///
/// # Errors
/// Returns `change`'s error, or [`ApplicationError::AddressesChange`] when
/// its task panicked or was cancelled.
async fn detached<T: Send + 'static>(
    change: impl Future<Output = Result<T, ApplicationError>> + Send + 'static,
) -> Result<T, ApplicationError> {
    (tokio::spawn(change).await).map_err(ApplicationError::AddressesChange)?
}
