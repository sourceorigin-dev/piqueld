//! System endpoints: status, configuration, checks, DNS refresh, health and
//! readiness.
use crate::auth::{Auth, Identity};
use axum::{
    Extension,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use piqueld_core::ApiErrorCode;
use piqueld_core::access::{AppPermission, GlobalPermission};
use piqueld_core::api::{
    BuilderCheck, DnsStatus, Envelope, Overview, RestoreBackupRequest, SystemCheck, SystemStatus,
    TailnetStatus, TailscaleOverview, UpdateAction, UpdateStatus,
};

use super::access::Audited;
use super::{
    ApiError, ApiJson, ApiPath, ApiState, detached::DetachedChange, ok, openapi::ApiErrors,
};

/// Counts visible applications, environments, previews and fresh replica
/// observations, with active changes and unresolved problems. Requires `apps:read`.
#[utoipa::path(
    get,
    path = "/api/v1/overview",
    operation_id = "getOverview",
    summary = "Summarize visible applications, changes and problems",
    responses(
        (status = 200, description = "Success", body = Envelope<Overview>),
        ApiErrors<500, 503>,
    )
)]
pub(super) async fn overview(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state
        .overview(&identity.grants.app_scope(AppPermission::Read))
        .await?))
}

/// Gets daemon status.
///
/// DNS providers, certificates, the build machine, its registry and the
/// telemetry collector require `system:read`. Telemetry receivers
/// and per-application preview counts cover readable applications only.
/// Preview quota and resource totals cover the whole installation.
#[utoipa::path(
    get,
    path = "/api/v1/system/status",
    operation_id = "systemStatus",
    summary = "Get daemon status",
    responses(
        (status = 200, description = "Success", body = Envelope<SystemStatus>),
    )
)]
pub(super) async fn status(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> impl IntoResponse {
    let mut status = state
        .system_status(&identity.grants.app_scope(AppPermission::Read))
        .await;
    identity.redact_host(&mut status);
    ok(status)
}

impl Identity {
    /// Hides host configuration without `system:read`, keeping the telemetry
    /// receivers of readable applications.
    fn redact_host(&self, status: &mut SystemStatus) {
        if !self.grants.has_global(GlobalPermission::SystemRead) {
            status.dns = DnsStatus::default();
            status.builder = None;
            status.images.registry = None;
            status
                .telemetry
                .destinations
                .retain(|destination| destination.receiver.is_some());
        }
        self.redact_tailnet(&mut status.tailscale);
    }

    /// Clears the tailnet node's login URL without `settings:manage`, so
    /// callers who can't manage the node can't enroll it in their own
    /// tailnet.
    pub(super) fn redact_tailnet(&self, status: &mut TailnetStatus) {
        if !self.grants.has_global(GlobalPermission::SettingsManage) {
            status.login_url = None;
        }
    }

    /// `overview` without its login URLs, unless the caller has
    /// `settings:manage`.
    pub(super) fn redact_tailscale(&self, mut overview: TailscaleOverview) -> TailscaleOverview {
        self.redact_tailnet(&mut overview.dashboard);
        if !self.grants.has_global(GlobalPermission::SettingsManage) {
            overview.services.login_url = None;
        }
        overview
    }
}

impl Identity {
    /// Empties `dns` without `system:read`; see [`Self::redact_host`].
    fn redact_dns(&self, dns: &mut DnsStatus) {
        if !self.grants.has_global(GlobalPermission::SystemRead) {
            *dns = DnsStatus::default();
        }
    }
}

/// Tests daemon monitoring with an immediate check-in.
///
/// Requires `settings:manage`. Resets the missed-heartbeat timer at the
/// relay. Returns 409 while unregistered, off or paused, and 502 when
/// the relay cannot confirm the check-in.
#[utoipa::path(
    post,
    path = "/api/v1/system/heartbeat/test",
    operation_id = "testHeartbeat",
    responses((status = 200, body = Envelope<SystemCheck>), ApiErrors<409, 502>),
)]
pub(super) async fn test_heartbeat(
    State(state): State<ApiState>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.test_heartbeat().await?))
}

/// Checks the build machine now.
///
/// Checks for a running `BuildKit` node through Buildx and anonymous access
/// to the registry's `/v2/` API, as before each build. Creates no images.
/// Returns the latest check without addresses, so it needs no `system:read`.
/// Returns 404 `builder_not_configured` without a build machine.
#[utoipa::path(
    post,
    path = "/api/v1/system/builder/check",
    operation_id = "checkBuilder",
    summary = "Check the build machine now",
    responses(
        (status = 200, description = "Success", body = Envelope<BuilderCheck>),
        ApiErrors<404>,
    )
)]
pub(super) async fn check_builder(State(state): State<ApiState>) -> Result<Response, ApiError> {
    let check = state.check_builder().await.ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            ApiErrorCode::BuilderNotConfigured,
            "this host has no build machine; it builds images itself",
        )
    })?;
    Ok(ok(check).into_response())
}

/// Checks DNS provider credentials now.
///
/// Lists every configured provider's zones immediately instead of at the next
/// hourly discovery, and returns the updated providers and certificates,
/// empty without `system:read` like [`status`]. Credential files are only
/// read at daemon startup.
#[utoipa::path(
    post,
    path = "/api/v1/system/dns/refresh",
    operation_id = "refreshDns",
    summary = "Check DNS providers now",
    responses(
        (status = 200, description = "Success", body = Envelope<DnsStatus>),
    )
)]
pub(super) async fn refresh_dns(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> impl IntoResponse {
    let mut dns = state.refresh_dns().await;
    identity.redact_dns(&mut dns);
    ok(dns)
}

/// Gets the release channel this installation follows, and whether it has
/// a newer build than the daemon, as of the last check.
#[utoipa::path(
    get,
    path = "/api/v1/system/updates",
    operation_id = "updateStatus",
    summary = "Get update status",
    responses(
        (status = 200, description = "Success", body = Envelope<UpdateStatus>),
    )
)]
pub(super) async fn updates(State(state): State<ApiState>) -> impl IntoResponse {
    ok(state.update_status())
}

/// Checks the release channel for a newer build now.
///
/// The first time it finds one, it notifies `update_available`. A feed it
/// can't read is the status's `error`, not a failed request. It installs
/// nothing: `POST /api/v1/system/updates/apply` does. Returns 503 when the
/// check can't be recorded.
#[utoipa::path(
    post,
    path = "/api/v1/system/updates/check",
    operation_id = "checkForUpdates",
    summary = "Check for updates now",
    responses(
        (status = 200, description = "Success", body = Envelope<UpdateStatus>),
        ApiErrors<503>,
    )
)]
pub(super) async fn check_for_updates(State(state): State<ApiState>) -> Result<Response, ApiError> {
    Ok(ok(state.check_for_updates().await?).into_response())
}

/// Installs the channel's newer build on this host, through the updater,
/// which restarts piqueld on it.
///
/// Only where the install script set piqueld up, or with NixOS's managed
/// updates; 409 `update_unavailable` elsewhere, or without a newer build, and
/// `update_running` while an update or rollback runs. The status's `run`
/// follows it.
#[utoipa::path(
    post,
    path = "/api/v1/system/updates/apply",
    operation_id = "applyUpdate",
    summary = "Install the newer build",
    responses(
        (status = 200, description = "Requested", body = Envelope<UpdateStatus>),
        ApiErrors<409>,
    )
)]
pub(super) async fn apply_update(State(state): State<ApiState>) -> Result<Response, ApiError> {
    Ok(ok(state.request_update(UpdateAction::Update, None)?).into_response())
}

/// Returns to the build the last update replaced, through the updater,
/// which restarts piqueld on it.
///
/// Only where the install script set piqueld up, or with NixOS's managed
/// updates; 409 `update_unavailable` elsewhere, or without a previous build,
/// and `update_running` while an update or rollback runs. The status's `run`
/// follows it.
#[utoipa::path(
    post,
    path = "/api/v1/system/updates/rollback",
    operation_id = "rollbackUpdate",
    summary = "Return to the previous build",
    responses(
        (status = 200, description = "Requested", body = Envelope<UpdateStatus>),
        ApiErrors<409>,
    )
)]
pub(super) async fn rollback_update(State(state): State<ApiState>) -> Result<Response, ApiError> {
    Ok(ok(state.request_update(UpdateAction::Rollback, None)?).into_response())
}

/// Restores a pre-migration backup of the database through the updater,
/// then restarts piqueld on the build it goes with: the previous build when
/// it is older and the backup is the newest, which the running one took,
/// else the running build. Every change since the backup is discarded; the
/// state it replaces is kept aside.
///
/// Only where the install script set piqueld up, or with NixOS's managed
/// updates; 409 `update_unavailable` elsewhere, or for a backup the status
/// doesn't list, and `update_running` while a run hasn't finished. The
/// status's `run` follows it.
#[utoipa::path(
    post,
    path = "/api/v1/system/updates/restore",
    operation_id = "restoreBackup",
    summary = "Restore a database backup",
    request_body = RestoreBackupRequest,
    responses(
        (status = 200, description = "Requested", body = Envelope<UpdateStatus>),
        ApiErrors<400, 409, 415>,
    )
)]
pub(super) async fn restore_backup(
    State(state): State<ApiState>,
    ApiJson(request): ApiJson<RestoreBackupRequest>,
) -> Result<Response, ApiError> {
    Ok(ok(state.request_update(UpdateAction::Restore, Some(&request.backup))?).into_response())
}

/// Liveness body: `{"status":"ok"}`, with `setup_id` while first-run setup is
/// open.
#[derive(serde::Serialize)]
struct HealthResponse {
    /// Always `"ok"`.
    status: &'static str,
    /// Identifies this installation's setup link; see [`Auth::setup_id`].
    #[serde(skip_serializing_if = "Option::is_none")]
    setup_id: Option<String>,
}

/// Liveness probe. Always succeeds once the listener is serving; while
/// first-run setup is still open, identifies this installation and allows
/// cross-origin reads, so onboarding can recognize it at the newly chosen
/// origin after restarting. See `readiness` for dependency checks.
pub(super) async fn health(
    State(state): State<ApiState>,
    auth: Option<Extension<Auth>>,
) -> Response {
    let open = state
        .auth_initialized()
        .await
        .is_ok_and(|initialized| !initialized);
    let body = HealthResponse {
        status: "ok",
        setup_id: auth
            .filter(|_| open)
            .and_then(|Extension(auth)| auth.setup_id()),
    };
    let mut response = (StatusCode::OK, axum::Json(body)).into_response();
    if open {
        response.headers_mut().insert(
            http::header::ACCESS_CONTROL_ALLOW_ORIGIN,
            http::header::HeaderValue::from_static("*"),
        );
    }
    response
}

/// Gets the host's settings and the daemon settings.
///
/// Lists the host's settings, which only the configuration file changes, and
/// every daemon setting as `GET /api/v1/system/settings` does, which callers
/// with only `settings:manage` can read. Each read is audited.
/// Returns 503 when the daemon has no effective configuration to report.
#[utoipa::path(get,path="/api/v1/system/configuration",operation_id="systemConfiguration",
    responses((status=200,description="Effective settings",body=Envelope<piqueld_core::api::HostConfiguration>),
    ApiErrors<503>))]
pub(super) async fn configuration(
    State(state): State<ApiState>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.host_configuration()?))
}

/// Lists the daemon settings, each with its effective value and where it
/// comes from.
///
/// Needs `system:read` or `settings:manage`. The host's settings, such as
/// its directories and listeners, are left out: `GET
/// /api/v1/system/configuration` lists them with `system:read`.
#[utoipa::path(get,path="/api/v1/system/settings",operation_id="settings",
    summary="List the daemon settings",
    responses((status=200,description="Every daemon setting",body=Envelope<Vec<piqueld_core::api::Setting>>),
    ApiErrors<403>))]
pub(super) async fn settings(State(state): State<ApiState>) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.settings()))
}

/// Changes a daemon setting.
///
/// The value applies at once, without a restart, and the change is recorded
/// in the audit trail. Fails with 404 `setting_unknown`, 409
/// `setting_configured` for a setting the configuration file sets or
/// `setting_unavailable` for one the installation lacks what it needs for,
/// or 422 `setting_invalid` for a value the setting doesn't take. Naming the
/// apps node, `ingress.apps_hostname`, like the dashboard node or a private
/// route's Tailscale Service fails with 400 `name_invalid`.
#[utoipa::path(put,path="/api/v1/system/settings/{key}",operation_id="putSetting",
    params(("key"=String,Path,description="The setting's key, such as `retention.event_days`")),
    request_body=piqueld_core::api::SettingChange,
    responses((status=200,description="The setting, changed",body=Envelope<piqueld_core::api::Setting>),
    ApiErrors<400, 404, 409, 415, 422, 503>))]
pub(super) async fn put_setting(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(key): ApiPath<String>,
    ApiJson(change): ApiJson<piqueld_core::api::SettingChange>,
) -> Result<impl IntoResponse, ApiError> {
    state
        .change_setting(identity, audited, key, Some(change.value))
        .await
}

/// Resets a daemon setting to its default.
///
/// The default applies at once, and the reset is recorded in the audit
/// trail, even while the installation lacks what the setting needs. Fails
/// with 404 `setting_unknown`, 409 `setting_configured` for a setting the
/// configuration file sets, or 400 `name_invalid` when the dashboard node or a
/// private route's Tailscale Service has the apps node's default name.
#[utoipa::path(delete,path="/api/v1/system/settings/{key}",operation_id="resetSetting",
    params(("key"=String,Path,description="The setting's key, such as `retention.event_days`")),
    responses((status=200,description="The setting, reset",body=Envelope<piqueld_core::api::Setting>),
    ApiErrors<400, 404, 409, 503>))]
pub(super) async fn reset_setting(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(key): ApiPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    state.change_setting(identity, audited, key, None).await
}

impl ApiState {
    /// Finishes publishing a committed setting even if the client disconnects.
    async fn change_setting(
        self,
        identity: Identity,
        audited: Audited,
        key: String,
        value: Option<serde_json::Value>,
    ) -> Result<Response, ApiError> {
        let change = async move {
            self.set_setting(audited.author(&identity), &key, value)
                .await
        };
        Ok(ok(DetachedChange::Setup.run(change).await?))
    }
}

/// Checks whether deployment dependencies are ready.
///
/// Probes the database, Docker Engine, and the Swarm manager with bounded
/// timeouts, and reports ingress status. The same body is returned in both
/// cases; only the status code differs (200 when ready, 503 otherwise).
/// Ingress routes are listed only for applications the caller can read.
#[utoipa::path(get,path="/api/v1/system/readiness",operation_id="systemReadiness",
 responses((status=200,description="Deployment dependencies ready",body=Envelope<piqueld_core::api::ReadinessStatus>),
 (status=503,description="Deployment dependencies unavailable",body=Envelope<piqueld_core::api::ReadinessStatus>)))]
pub(super) async fn readiness(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> impl IntoResponse {
    let status = state
        .readiness(&identity.grants.app_scope(AppPermission::Read))
        .await;
    (
        if status.ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        axum::Json(Envelope { data: status }),
    )
}

/// Checks the installation's health.
///
/// Runs read-only checks of the host and optional features. From the
/// daemon's host these can contact the public URL, GitHub and the public
/// MCP endpoint, including its OAuth discovery documents.
/// Each check reports its state and result (pass, warn, fail or skip).
/// It may also suggest a next step and identify a configuration key,
/// command or restart.
/// Returns 503 without effective configuration, or `server_busy` while two
/// runs are already in progress.
#[utoipa::path(get,path="/api/v1/system/checks",operation_id="systemChecks",
    responses((status=200,description="Installation checks",body=Envelope<piqueld_core::api::SystemChecks>),
    ApiErrors<503>))]
pub(super) async fn checks(State(state): State<ApiState>) -> Result<impl IntoResponse, ApiError> {
    let _admitted = state.admit(crate::api::Expensive::Checks)?;
    Ok(ok(Box::pin(state.system_checks()).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use piqueld_core::access::Grants;
    use piqueld_core::api::{BuilderStatus, ImageStatus, RegistryImageStatus};

    #[test]
    fn the_build_machine_shows_only_with_system_read() {
        let builder = BuilderStatus {
            endpoint: "tls://build.example.ts.net:1234".into(),
            repository: "build.example.ts.net:5000/piqueld".into(),
            last_check: None,
        };
        let mut identity = Identity::operator(piqueld_core::auth::HostOperator { uid: 1000 }, None);
        for (grants, shown) in [(Grants::default(), false), (Grants::admin(), true)] {
            identity.grants = grants;
            let mut status = SystemStatus {
                builder: Some(builder.clone()),
                images: ImageStatus {
                    registry: Some(RegistryImageStatus {
                        repository: builder.repository.clone(),
                        ..RegistryImageStatus::default()
                    }),
                    ..ImageStatus::default()
                },
                ..SystemStatus::default()
            };
            identity.redact_host(&mut status);
            assert_eq!(status.builder.is_some(), shown);
            assert_eq!(status.images.registry.is_some(), shown);
        }
    }
}
