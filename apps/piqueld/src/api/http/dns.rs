//! DNS provider account endpoints: list, create or change, and delete the
//! accounts piqueld stores.
use crate::api::ApplicationError;
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{
    DnsProviderAccount, DnsProviderName, DnsProviderRequest, DnsProviders, Envelope,
};

use super::access::Audited;

use super::{ApiError, ApiJson, ApiPath, ApiState, ok, openapi::ApiErrors};

/// Lists the DNS provider accounts piqueld stores, without credentials.
///
/// Needs `system:read` or `settings:manage`. `pinned` is set while the
/// configuration file lists DNS providers: piqueld uses those instead, and
/// the accounts here can only be deleted.
#[utoipa::path(get,path="/api/v1/system/dns/providers",operation_id="dnsProviders",responses((status=200,body=Envelope<DnsProviders>),ApiErrors<403, 503>))]
pub(super) async fn providers(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.dns_providers().await?))
}

/// Creates or changes a stored DNS provider account.
///
/// Creating one requires `credentials`; omitted, an existing account keeps
/// its own. New credentials are checked by listing the zones they reach:
/// 422 `dns_provider_check_failed` when the provider refuses them. The
/// change applies at once, without a restart. Fails with 409
/// `integration_pinned` while the configuration file lists DNS providers,
/// and 400 `dns_provider_credentials_required` or
/// `dns_provider_credential_empty` for missing or empty credentials.
#[utoipa::path(put,path="/api/v1/system/dns/providers/{name}",operation_id="putDnsProvider",params(("name"=String,Path)),request_body=DnsProviderRequest,responses((status=200,body=Envelope<DnsProviderAccount>),ApiErrors<400, 409, 415, 422, 503>))]
pub(super) async fn put_provider(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(name): ApiPath<DnsProviderName>,
    ApiJson(request): ApiJson<DnsProviderRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let change =
        async move { (state.put_dns_provider(audited.author(&identity), &name, request)).await };
    Ok(ok(detached(change).await?))
}

/// Deletes a stored DNS provider account.
///
/// piqueld stops using it at once. Records it created stay in its zones.
/// While the configuration file lists DNS providers, deleting one only
/// removes its stored credentials.
#[utoipa::path(delete,path="/api/v1/system/dns/providers/{name}",operation_id="deleteDnsProvider",params(("name"=String,Path)),responses((status=200,body=Envelope<bool>),ApiErrors<400, 404, 503>))]
pub(super) async fn delete_provider(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(name): ApiPath<DnsProviderName>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move { (state.delete_dns_provider(audited.author(&identity), &name)).await };
    detached(change).await?;
    Ok(ok(true))
}

/// Runs `change` in its own task, which a client disconnecting doesn't
/// stop, so a stored change is always applied, and returns its result.
///
/// # Errors
/// Returns `change`'s error, or [`ApplicationError::DnsProviderChange`]
/// when its task panicked or was cancelled.
async fn detached<T: Send + 'static>(
    change: impl Future<Output = Result<T, ApplicationError>> + Send + 'static,
) -> Result<T, ApplicationError> {
    (tokio::spawn(change).await).map_err(ApplicationError::DnsProviderChange)?
}
