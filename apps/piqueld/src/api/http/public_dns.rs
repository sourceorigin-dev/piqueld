//! This server's public addresses, which direct public routes' managed A and
//! AAAA records point at, and previews of the records a change publishes.
use super::access::Audited;
use super::{ApiError, ApiJson, ApiState, detached, ok, openapi::ApiErrors};
use crate::api::ApplicationError;
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::{AppPermission, GlobalPermission};
use piqueld_core::api::{Envelope, PublicAddressesRequest, PublicDns, PublicDnsPreview};

/// Reports this server's public addresses, where they come from, how public
/// traffic reaches piqueld, and the addresses this server reaches the
/// internet from, which piqueld suggests without asking any outside service.
/// `configured` means the configuration file sets them, so the API can't
/// change them. Needs `system:read` or `settings:manage`.
#[utoipa::path(get,path="/api/v1/system/public-dns",operation_id="publicDns",responses((status=200,body=Envelope<PublicDns>),ApiErrors<403>))]
pub(super) async fn status(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.public_dns().await?))
}

/// Saves this server's public addresses. Direct public routes' A and AAAA
/// records, and the webhook and MCP hostnames', point at them from the next
/// DNS pass, within seconds, in zones of providers that set
/// `manage_records`; piqueld changes only the names it owns. Empty saves
/// none, which leaves those records to you, as they are. Public traffic
/// stays as it is. Preview the change first with
/// `POST /api/v1/system/public-dns/addresses/check`.
///
/// Fails with 400 `public_address_invalid` for an address no other machine
/// reaches, such as `127.0.0.1` or `0.0.0.0`, and 409 `integration_pinned`
/// while the configuration file sets `ingress.public_addresses`.
#[utoipa::path(put,path="/api/v1/system/public-dns/addresses",operation_id="setPublicAddresses",request_body=PublicAddressesRequest,responses((status=200,body=Envelope<PublicDns>),ApiErrors<400, 409, 415>))]
pub(super) async fn set(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(request): ApiJson<PublicAddressesRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        state
            .set_public_addresses(audited.author(&identity), Some(request.unique()))
            .await
    };
    Ok(ok(
        detached(change, ApplicationError::AddressesChange).await?
    ))
}

/// Forgets the saved public addresses, so none apply. piqueld stops keeping
/// direct public routes' A and AAAA records current, and leaves them as
/// they are.
///
/// Fails with 409 `integration_pinned` while the configuration file sets
/// `ingress.public_addresses`.
#[utoipa::path(delete,path="/api/v1/system/public-dns/addresses",operation_id="resetPublicAddresses",responses((status=200,body=Envelope<PublicDns>),ApiErrors<409>))]
pub(super) async fn reset(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        state
            .set_public_addresses(audited.author(&identity), None)
            .await
    };
    Ok(ok(
        detached(change, ApplicationError::AddressesChange).await?
    ))
}

/// Previews what saving these public addresses changes in each public
/// hostname's DNS records, reading the records in zones of providers that
/// set `manage_records`, and writes nothing. With the current addresses, it
/// checks that the records in place match them. Routes of applications the
/// caller can't read are counted in `hidden`, not named.
#[utoipa::path(post,path="/api/v1/system/public-dns/addresses/check",operation_id="checkPublicAddresses",request_body=PublicAddressesRequest,responses((status=200,body=Envelope<PublicDnsPreview>),ApiErrors<400, 415>))]
pub(super) async fn check(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    ApiJson(request): ApiJson<PublicAddressesRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let readable = identity.grants.app_scope(AppPermission::Read);
    Ok(ok(state
        .preview_public_addresses(&readable, request.unique())
        .await?))
}
