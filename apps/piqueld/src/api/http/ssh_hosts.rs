//! SSH host endpoints: the hosts Git reaches repositories on over SSH, with
//! the key piqueld signs in with and the host keys it trusts.
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{
    Envelope, HostKey, SshHost, SshRepository, SshRepositoryRequest, SshRepositoryView,
};

use super::access::Audited;
use super::{ApiError, ApiJson, ApiPath, ApiState, ok, openapi::ApiErrors};

/// Lists SSH repositories with public deploy keys and trusted host keys.
/// Needs `system:read` or `settings:manage`.
#[utoipa::path(get,path="/api/v1/system/ssh-repositories",operation_id="sshRepositories",responses((status=200,body=Envelope<Vec<SshRepositoryView>>),ApiErrors<403, 503>))]
pub(super) async fn hosts(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.ssh_repositories().await?))
}

/// Saves a deploy key for the percent-encoded SSH repository URL. Omit
/// the private key to keep it or generate one. Supplying host keys
/// updates trust for every repository on this host and port. Omit them
/// to reuse existing trust. Configuration pins take precedence.
#[utoipa::path(put,path="/api/v1/system/ssh-repositories/{repository}",operation_id="putSshRepository",params(("repository"=String,Path)),request_body=SshRepositoryRequest,responses((status=200,body=Envelope<SshRepositoryView>),ApiErrors<400, 409, 415, 422, 503>))]
pub(super) async fn put_host(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(host): ApiPath<SshRepository>,
    ApiJson(request): ApiJson<SshRepositoryRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state
        .put_ssh_repository(audited.author(&identity), &host, request)
        .await?))
}

/// Removes the saved deploy key. A configured key stays in use.
#[utoipa::path(delete,path="/api/v1/system/ssh-repositories/{repository}",operation_id="deleteSshRepository",params(("repository"=String,Path)),responses((status=200,body=Envelope<bool>),ApiErrors<400, 404, 503>))]
pub(super) async fn delete_host(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(host): ApiPath<SshRepository>,
) -> Result<impl IntoResponse, ApiError> {
    state
        .delete_ssh_repository(audited.author(&identity), &host)
        .await?;
    Ok(ok(true))
}

/// Reads the keys a host presents now, with their fingerprints, without
/// trusting them: compare each with the fingerprints the host's owner
/// publishes before saving it. Fails with 422 `ssh_host_check_failed` when
/// the host can't be reached or presents none.
#[utoipa::path(post,path="/api/v1/system/ssh-hosts/{host}/scan",operation_id="scanSshHost",params(("host"=String,Path)),responses((status=200,body=Envelope<Vec<HostKey>>),ApiErrors<400, 422, 503>))]
pub(super) async fn scan_host(
    State(state): State<ApiState>,
    ApiPath(host): ApiPath<SshHost>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.scan_ssh_host(&host).await?))
}

/// Checks read access with the repository's deploy key and verified server keys. Returns true on success.
#[utoipa::path(post,path="/api/v1/system/ssh-repositories/{repository}/check",operation_id="checkSshRepository",params(("repository"=String,Path)),responses((status=200,body=Envelope<bool>),ApiErrors<400, 404, 422, 503>))]
pub(super) async fn check_host(
    State(state): State<ApiState>,
    ApiPath(host): ApiPath<SshRepository>,
) -> Result<impl IntoResponse, ApiError> {
    state.check_ssh_repository(&host).await?;
    Ok(ok(true))
}
