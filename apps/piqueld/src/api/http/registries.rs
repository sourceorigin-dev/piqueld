//! Registry login endpoints: list, set and delete the logins application
//! image pulls send to their registry.
use crate::api::ApplicationError;
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{Envelope, RegistryHost, RegistryLoginRequest, RegistryLoginView};

use super::access::Audited;
use super::{ApiError, ApiJson, ApiPath, ApiState, detached, ok, openapi::ApiErrors};

/// Lists the configuration file's registry logins, then those stored
/// through the API that it doesn't pin, never with their passwords.
///
/// Needs `system:read` or `settings:manage`. Only stored logins can be
/// changed or deleted through the API.
#[utoipa::path(get,path="/api/v1/system/registries",operation_id="registryLogins",responses((status=200,body=Envelope<Vec<RegistryLoginView>>),ApiErrors<403, 503>))]
pub(super) async fn logins(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.registry_logins().await?))
}

/// Creates or changes the stored login of a registry host, such as
/// `ghcr.io`, or `docker.io` for Docker Hub.
///
/// Creating one requires `password`; omitted, an existing login keeps its
/// own. The login is checked with the registry first: 422
/// `registry_login_check_failed` when it refuses it. Application image pulls
/// and Swarm services use it at once, without a restart. Fails with 400
/// `registry_host_invalid` for a host image references can't name, 400
/// `registry_password_required` without a password for a new login, and
/// 409 `integration_pinned` while the configuration file sets the host.
#[utoipa::path(put,path="/api/v1/system/registries/{host}",operation_id="putRegistryLogin",params(("host"=String,Path)),request_body=RegistryLoginRequest,responses((status=200,body=Envelope<RegistryLoginView>),ApiErrors<400, 409, 415, 422, 503>))]
pub(super) async fn put_login(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(host): ApiPath<RegistryHost>,
    ApiJson(request): ApiJson<RegistryLoginRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let change =
        async move { (state.put_registry_login(audited.author(&identity), &host, request)).await };
    Ok(ok(
        detached(change, ApplicationError::RegistryLoginChange).await?
    ))
}

/// Deletes the stored login of a registry host. Pulls from it send none
/// from then on, or the configuration file's login if it sets one: deleting
/// a login the file overrides changes nothing in use. Fails with 409
/// `integration_pinned` when only the file sets the host.
#[utoipa::path(delete,path="/api/v1/system/registries/{host}",operation_id="deleteRegistryLogin",params(("host"=String,Path)),responses((status=200,body=Envelope<bool>),ApiErrors<400, 404, 409, 503>))]
pub(super) async fn delete_login(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(host): ApiPath<RegistryHost>,
) -> Result<impl IntoResponse, ApiError> {
    let change =
        async move { (state.delete_registry_login(audited.author(&identity), &host)).await };
    detached(change, ApplicationError::RegistryLoginChange).await?;
    Ok(ok(true))
}
