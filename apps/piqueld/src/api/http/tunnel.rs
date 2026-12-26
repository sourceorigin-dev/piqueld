//! Cloudflare Tunnel endpoints.
use super::{
    ApiError, ApiJson, ApiPath, ApiState, access::Audited, detached, ok, openapi::ApiErrors,
};
use crate::{api::ApplicationError, auth::Identity};
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::{
    access::GlobalPermission,
    api::{DnsProviderName, Envelope, TunnelAccounts, TunnelChange, TunnelState},
};

/// Gets the public route mode and connector status without credentials.
/// `off` tells that the configuration file turns every connector off.
/// Needs `system:read` or `settings:manage`.
#[utoipa::path(get,path="/api/v1/system/tunnel",operation_id="tunnelState",responses((status=200,body=Envelope<TunnelState>),ApiErrors<403,503>))]
pub(super) async fn status(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.tunnel_state().await?))
}

/// Lists Cloudflare accounts owning zones visible to this DNS provider.
///
/// `provider` names a provider in the configuration file or a stored account;
/// the file's is used when both have the name.
#[utoipa::path(get,path="/api/v1/system/tunnel/accounts/{provider}",operation_id="tunnelAccounts",params(("provider"=String,Path)),responses((status=200,body=Envelope<TunnelAccounts>),ApiErrors<400,409,422,503>))]
pub(super) async fn accounts(
    State(state): State<ApiState>,
    ApiPath(provider): ApiPath<DnsProviderName>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.tunnel_accounts(&provider).await?))
}

/// Creates, imports, selects or removes the public connector.
/// Removing a connector requires a stopped gateway or an explicit switch to ports.
/// While the configuration file sets the tunnel, only `forget` is allowed, for
/// the stored connector it overrides; other changes fail with 409
/// `integration_pinned`. While the file turns connectors off, `create`,
/// `import` and `connect` fail the same way.
#[utoipa::path(post,path="/api/v1/system/tunnel",operation_id="changeTunnel",request_body=TunnelChange,responses((status=200,body=Envelope<TunnelState>),ApiErrors<400,409,415,422,503>))]
pub(super) async fn change(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(request): ApiJson<TunnelChange>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        state
            .change_tunnel(audited.author(&identity), request)
            .await
    };
    Ok(ok(detached(change, ApplicationError::TunnelChange).await?))
}
