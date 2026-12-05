//! System endpoints: status, configuration, checks, DNS refresh, health and
//! readiness.
use crate::auth::Identity;
use axum::{
    Extension,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use piqueld_core::ApiErrorCode;
use piqueld_core::access::{AppPermission, GlobalPermission};
use piqueld_core::api::{BuilderCheck, DnsStatus, Envelope, SystemStatus};

use super::access::Audited;
use super::{ApiError, ApiJson, ApiPath, ApiState, ok, openapi::ApiErrors};

/// Gets daemon status.
///
/// DNS providers and certificates are empty without `system:read`, and the
/// build machine is absent; see [`redact_host`]. Preview counts per
/// application list only readable applications.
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
    redact_host(&identity, &mut status);
    ok(status)
}

/// Empties host configuration in `status` without `system:read`: DNS
/// providers and certificates, which name every application's routed
/// hostnames, and the build machine.
fn redact_host(identity: &Identity, status: &mut SystemStatus) {
    if !identity.grants.has_global(GlobalPermission::SystemRead) {
        status.dns = DnsStatus::default();
        status.builder = None;
    }
}

/// Empties `dns` without `system:read`; see [`redact_host`].
fn redact_dns(identity: &Identity, dns: &mut DnsStatus) {
    if !identity.grants.has_global(GlobalPermission::SystemRead) {
        *dns = DnsStatus::default();
    }
}

/// Checks the build machine now.
///
/// Connects to its `BuildKit` daemon and its build registry, as before each
/// build, and returns that check, which the system status then shows as its
/// latest. It names no address, so it needs no `system:read`. 404
/// `builder_not_configured` when the host builds images itself.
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
    redact_dns(&identity, &mut dns);
    ok(dns)
}

/// Static liveness body: `{"status":"ok"}`.
#[derive(serde::Serialize)]
struct HealthResponse {
    /// Always `"ok"`.
    status: &'static str,
}

/// Liveness probe. Always succeeds once the listener is serving and
/// deliberately touches no dependencies; see `readiness` for those.
pub(super) async fn health() -> impl IntoResponse {
    (StatusCode::OK, axum::Json(HealthResponse { status: "ok" }))
}

/// Gets the daemon's settings.
///
/// Lists the host's settings, which only the configuration file changes, and
/// every daemon setting with its effective value and where it comes from.
/// Returns 503 when the daemon has no effective configuration to report.
#[utoipa::path(get,path="/api/v1/system/configuration",operation_id="systemConfiguration",
    responses((status=200,description="Effective settings",body=Envelope<piqueld_core::api::HostConfiguration>),
    ApiErrors<503>))]
pub(super) async fn configuration(
    State(state): State<ApiState>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.host_configuration()?))
}

/// Changes a daemon setting.
///
/// The value applies at once, without a restart, and the change is recorded
/// in the audit trail. Fails with 404 `setting_unknown`, 409
/// `setting_configured` for a setting the configuration file sets or
/// `setting_unavailable` for one the installation lacks what it needs for,
/// or 422 `setting_invalid` for a value the setting doesn't take.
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
    Ok(ok(state
        .set_setting(audited.author(&identity), &key, Some(change.value))
        .await?))
}

/// Resets a daemon setting to its default.
///
/// The default applies at once, and the reset is recorded in the audit
/// trail, even while the installation lacks what the setting needs. Fails
/// with 404 `setting_unknown`, or 409 `setting_configured` for a setting
/// the configuration file sets.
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
    Ok(ok(state
        .set_setting(audited.author(&identity), &key, None)
        .await?))
}

/// Lists the registry logins application image pulls send.
///
/// Lists each login by registry host, with its username and where it comes
/// from: set through the API, or the daemon's configuration file. Passwords
/// are write-only and never returned.
#[utoipa::path(get,path="/api/v1/system/registries",operation_id="registryLogins",
    responses((status=200,description="The registry logins, by host",body=Envelope<Vec<piqueld_core::api::SavedRegistryLogin>>),
    ApiErrors<503>))]
pub(super) async fn registry_logins(State(state): State<ApiState>) -> impl IntoResponse {
    ok(state.registry_logins().list())
}

/// Sets a registry's login.
///
/// Every application image pull from the registry `host` sends it from then on,
/// without a restart. The password is stored encrypted, and the change is
/// recorded in the audit trail without it. Fails with 400
/// `registry_host_invalid`, 409 `registry_login_configured` for a login the
/// configuration file sets, or 422 `registry_login_invalid`.
#[utoipa::path(put,path="/api/v1/system/registries/{host}",operation_id="putRegistryLogin",
    params(("host"=String,Path,description="The registry's host, such as `ghcr.io`, or `docker.io` for Docker Hub")),
    request_body=piqueld_core::registry::RegistryLogin,
    responses((status=200,description="The login, set",body=Envelope<piqueld_core::api::SavedRegistryLogin>),
    ApiErrors<400, 409, 415, 422, 503>))]
pub(super) async fn put_registry_login(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(host): ApiPath<String>,
    ApiJson(login): ApiJson<piqueld_core::registry::RegistryLogin>,
) -> Result<impl IntoResponse, ApiError> {
    let host = piqueld_core::RegistryHost::parse(host)?;
    Ok(ok(state
        .put_registry_login(audited.author(&identity), &host, login)
        .await?))
}

/// Deletes a registry's login.
///
/// Pulls from the registry go without a login from then on. Fails with 404
/// when none is stored, or 409 `registry_login_configured` for a login the
/// configuration file sets.
#[utoipa::path(delete,path="/api/v1/system/registries/{host}",operation_id="deleteRegistryLogin",
    params(("host"=String,Path,description="The registry's host, such as `ghcr.io`")),
    responses((status=200,description="The login was deleted",body=Envelope<bool>),
    ApiErrors<400, 404, 409, 503>))]
pub(super) async fn delete_registry_login(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(host): ApiPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let host = piqueld_core::RegistryHost::parse(host)?;
    state
        .delete_registry_login(audited.author(&identity), &host)
        .await?;
    Ok(ok(true))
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
/// Inspects the live installation read-only: the public URL and its
/// certificate, Docker against ingress requirements, ports 80/443, the secret
/// key, the API socket's permissions, the tailnet node, and backups. Each
/// check passes, warns, fails, or is skipped, with a next step when action is
/// needed. Returns 503 when the daemon has no effective configuration, or
/// `server_busy` while two runs are already in progress.
#[utoipa::path(get,path="/api/v1/system/checks",operation_id="systemChecks",
    responses((status=200,description="Installation checks",body=Envelope<piqueld_core::api::SystemChecks>),
    ApiErrors<503>))]
pub(super) async fn checks(State(state): State<ApiState>) -> Result<impl IntoResponse, ApiError> {
    let _admitted = state.admit(crate::api::Expensive::Checks)?;
    Ok(ok(state.system_checks().await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use piqueld_core::access::Grants;
    use piqueld_core::api::BuilderStatus;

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
                ..SystemStatus::default()
            };
            redact_host(&identity, &mut status);
            assert_eq!(status.builder.is_some(), shown);
        }
    }
}
