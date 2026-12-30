//! The GitHub App: what is connected, connecting it through GitHub's app
//! manifest flow, checking it on GitHub, and turning its push delivery on
//! or off.
use super::access::Audited;
use super::{ApiError, ApiJson, ApiState, detached, ok, openapi::ApiErrors};
use crate::api::ApplicationError;
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::Envelope;
use piqueld_core::github::{
    GithubApp, GithubAppCode, GithubAppForm, GithubAppStart, GithubCheck, GithubStatus,
    GithubWebhookChange,
};

/// Gets the daemon's GitHub connection.
///
/// Needs `system:read` or `settings:manage`. Returns the connected GitHub App,
/// without its private key or webhook secret, the webhook URL GitHub
/// delivers its pushes to, how public traffic reaches piqueld, and when
/// piqueld last accepted a signed delivery.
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
/// read access to repository contents. With `mode` `push`, or without a
/// `mode` while the daemon has a webhook hostname, the app also reports
/// pushes there. GitHub then sends the browser back to the dashboard's
/// settings page, with the code that finishes connecting it within an hour.
/// Fails with 409 `integration_pinned` while the configuration file sets
/// the app, 409 `github_app_connected` while a saved app is connected, and 409
/// `github_webhook_hostname_missing` for `push` without a webhook hostname.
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
/// hour or already finished, 502 `github_refused` when GitHub refuses the
/// code, and 502 `github_unavailable` when it can't be reached or turns the
/// request away for now. Returns 409 `integration_pinned` while the
/// configuration file sets the app.
#[utoipa::path(post,path="/api/v1/github/app",operation_id="connectGithubApp",
    request_body=GithubAppCode,
    responses((status=200,body=Envelope<GithubApp>),ApiErrors<400, 409, 415, 502, 503>))]
pub(super) async fn connect(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(code): ApiJson<GithubAppCode>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move { (state.connect_github_app(audited.author(&identity), &code)).await };
    Ok(ok(detached(change, ApplicationError::GithubChange).await?))
}

/// Disconnects the GitHub App, and returns it.
///
/// Deletes only the saved credentials. A configured app stays active.
/// The app stays on GitHub.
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

/// Checks the GitHub App on GitHub.
///
/// Needs `system:read` or `settings:manage`. Reads, as the app, the accounts
/// it is installed on, the URL its webhook delivers to, and GitHub's latest
/// delivery attempt. Fails with 404 without an app, and 502
/// `github_unavailable` when GitHub can't be reached or turns the request
/// away for now, or `github_refused` when it refuses the app's key or reports
/// a different app or owner from the configuration file.
#[utoipa::path(get,path="/api/v1/github/check",operation_id="checkGithubApp",
    responses((status=200,body=Envelope<GithubCheck>),ApiErrors<403, 404, 502, 503>))]
pub(super) async fn check(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.check_github_app().await?))
}

/// Turns the GitHub App's push delivery on.
///
/// Points the app's webhook on GitHub at the webhook hostname, with a new
/// secret piqueld stores, keeping the app and its installations; run it
/// again after the hostname changes, or after 502 `github_unavailable`, when
/// GitHub may have changed already. `activate` says whether the webhook must
/// still be made **Active** and subscribed to **Push** on GitHub, which its
/// API can't do. Fails with 404 without an app, 502 `github_refused`, which
/// changes nothing, or 409: `integration_pinned` while the file sets the app,
/// `github_webhook_hostname_missing`, or `setup_restarting` while restarting.
#[utoipa::path(put,path="/api/v1/github/app/webhook",operation_id="enableGithubWebhook",
    responses((status=200,body=Envelope<GithubWebhookChange>),ApiErrors<404, 409, 502, 503>))]
pub(super) async fn enable_webhook(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move { state.enable_github_webhook(audited.author(&identity)).await };
    Ok(ok(detached(change, ApplicationError::GithubChange).await?))
}

/// Turns the GitHub App's push delivery off, and returns the app.
///
/// piqueld forgets the webhook's secret and refuses its deliveries. GitHub
/// keeps delivering until the webhook is turned off in the app's settings
/// there. Fails with 404 without an app or 409 `integration_pinned` while
/// the configuration file sets the app.
#[utoipa::path(delete,path="/api/v1/github/app/webhook",operation_id="disableGithubWebhook",
    responses((status=200,body=Envelope<GithubApp>),ApiErrors<404, 409, 503>))]
pub(super) async fn disable_webhook(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state
        .disable_github_webhook(audited.author(&identity))
        .await?))
}
