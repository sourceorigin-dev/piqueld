//! SSH host endpoints: the hosts Git reaches repositories on over SSH, with
//! the key piqueld signs in with and the host keys it trusts.
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{
    Envelope, HostKey, SshHost, SshHostCheckRequest, SshHostRequest, SshHostView,
};

use super::access::Audited;
use super::{ApiError, ApiJson, ApiPath, ApiState, ok, openapi::ApiErrors};

/// Lists the SSH hosts Git signs in to with their own key, the
/// configuration file's first, with their public keys and trusted host
/// keys; never a private key.
///
/// Needs `system:read` or `settings:manage`. Repositories on other hosts
/// use the daemon user's `~/.ssh`.
#[utoipa::path(get,path="/api/v1/system/ssh-hosts",operation_id="sshHosts",responses((status=200,body=Envelope<Vec<SshHostView>>),ApiErrors<403, 503>))]
pub(super) async fn hosts(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.ssh_hosts().await?))
}

/// Saves an SSH host: the host keys Git trusts there and the private key it
/// signs in with. Without `private_key`, the saved key is kept, or a new
/// Ed25519 key is generated for a new host: grant its `public_key` read
/// access, such as a deploy key.
///
/// Fails with 409 `integration_pinned` while the configuration file sets
/// the host, and 400 `ssh_host_invalid` without host keys or for a private
/// key OpenSSH can't read without a passphrase.
#[utoipa::path(put,path="/api/v1/system/ssh-hosts/{host}",operation_id="putSshHost",params(("host"=String,Path)),request_body=SshHostRequest,responses((status=200,body=Envelope<SshHostView>),ApiErrors<400, 409, 415, 422, 503>))]
pub(super) async fn put_host(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(host): ApiPath<SshHost>,
    ApiJson(request): ApiJson<SshHostRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state
        .put_ssh_host(audited.author(&identity), &host, request)
        .await?))
}

/// Removes a saved SSH host. Git then reaches it with the daemon user's
/// `~/.ssh`. Works while the configuration file sets the host, to delete
/// the one saved before. Fails with 404 when it isn't saved.
#[utoipa::path(delete,path="/api/v1/system/ssh-hosts/{host}",operation_id="deleteSshHost",params(("host"=String,Path)),responses((status=200,body=Envelope<bool>),ApiErrors<400, 404, 503>))]
pub(super) async fn delete_host(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(host): ApiPath<SshHost>,
) -> Result<impl IntoResponse, ApiError> {
    state
        .delete_ssh_host(audited.author(&identity), &host)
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

/// Lists the branches of a repository on the host, as checkouts do, to
/// check that its key reads it and its host key is trusted. Fails with 404
/// for a host piqueld has no key for, 400 `ssh_host_invalid` for a
/// repository on another host, and 422 `ssh_host_check_failed` when Git
/// fails; the daemon's log has Git's output.
#[utoipa::path(post,path="/api/v1/system/ssh-hosts/{host}/check",operation_id="checkSshHost",params(("host"=String,Path)),request_body=SshHostCheckRequest,responses((status=200,body=Envelope<bool>),ApiErrors<400, 404, 415, 422, 503>))]
pub(super) async fn check_host(
    State(state): State<ApiState>,
    ApiPath(host): ApiPath<SshHost>,
    ApiJson(request): ApiJson<SshHostCheckRequest>,
) -> Result<impl IntoResponse, ApiError> {
    state.check_ssh_host(&host, &request.repository).await?;
    Ok(ok(true))
}
