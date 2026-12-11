//! The GitHub App: what is connected, and connecting it through GitHub's
//! app manifest flow.
use super::access::Audited;
use super::{ApiError, ApiJson, ApiState, ok, openapi::ApiErrors};
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::Envelope;
use piqueld_core::github::{GithubApp, GithubAppCode, GithubAppForm, GithubAppStart, GithubStatus};

/// Gets the daemon's GitHub connection.
///
/// Needs `system:read` or `settings:manage`. Returns the connected GitHub App,
/// without its private key or webhook secret.
#[utoipa::path(get,path="/api/v1/github",operation_id="github",
    responses((status=200,body=Envelope<GithubStatus>),ApiErrors<403, 503>))]
pub(super) async fn status(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.github().await?))
}

/// Starts connecting a GitHub App.
///
/// Returns the form a browser posts to GitHub, which creates the app with
/// read access to repository contents and, when the daemon has a webhook
/// hostname, reports pushes there. GitHub then sends the browser back to the
/// dashboard's settings page, with the code that finishes connecting it
/// within an hour. Fails with 409 `github_app_connected` while an app is
/// connected.
#[utoipa::path(post,path="/api/v1/github/app/form",operation_id="startGithubApp",
    request_body=GithubAppStart,
    responses((status=200,body=Envelope<GithubAppForm>),ApiErrors<400, 409, 415, 500, 503>))]
pub(super) async fn start(
    State(state): State<ApiState>,
    ApiJson(start): ApiJson<GithubAppStart>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.start_github_app(&start).await?))
}

/// Connects the GitHub App GitHub created.
///
/// Exchanges the code GitHub returned to the dashboard for the app's
/// credentials, which are encrypted with the secret master key. Fails with
/// 400 `github_flow_unknown` for a flow this daemon didn't start in the last
/// hour or already finished, and 502 `github_unavailable` when GitHub
/// refuses the code or can't be reached.
#[utoipa::path(post,path="/api/v1/github/app",operation_id="connectGithubApp",
    request_body=GithubAppCode,
    responses((status=200,body=Envelope<GithubApp>),ApiErrors<400, 409, 415, 502, 503>))]
pub(super) async fn connect(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(code): ApiJson<GithubAppCode>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state
        .connect_github_app(audited.author(&identity), &code)
        .await?))
}

/// Disconnects the GitHub App, and returns it.
///
/// Deletes its credentials. The app stays on GitHub, where its owner can
/// delete it.
#[utoipa::path(delete,path="/api/v1/github/app",operation_id="disconnectGithubApp",
    responses((status=200,body=Envelope<GithubApp>),ApiErrors<404, 503>))]
pub(super) async fn disconnect(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state
        .disconnect_github_app(audited.author(&identity))
        .await?))
}
