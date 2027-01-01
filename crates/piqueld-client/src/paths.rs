// Generated from the OpenAPI document. Run `just generate`; do not edit.

use crate::segment::{PathError, encode_path};

/// `GET /api/v1/system/acme`
#[must_use]
pub fn acme_account() -> String {
    String::from("/api/v1/system/acme")
}

/// `POST /api/v1/applications/{id}/services`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn add_application_service(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/applications/{id}/volumes`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn add_application_volume(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/volumes",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/system/addresses`
#[must_use]
pub fn addresses() -> String {
    String::from("/api/v1/system/addresses")
}

/// `PUT /api/v1/auth/phone-alerts`
#[must_use]
pub fn allow_phone_alerts() -> String {
    String::from("/api/v1/auth/phone-alerts")
}

/// `GET /api/v1/applications/{id}/secrets`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn application_secrets(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/secrets",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/applications/apply`
#[must_use]
pub fn apply_application() -> String {
    String::from("/api/v1/applications/apply")
}

/// `POST /api/v1/system/updates/apply`
#[must_use]
pub fn apply_update() -> String {
    String::from("/api/v1/system/updates/apply")
}

/// `PUT /api/v1/environments/{id}/volumes/{name}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn attach_volume(id: &str, name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/volumes/{name}",
        id = encode_path(id)?,
        name = encode_path(name)?
    ))
}

/// `POST /api/v1/auth/device/approve`
#[must_use]
pub fn auth_device_approve() -> String {
    String::from("/api/v1/auth/device/approve")
}

/// `POST /api/v1/auth/device/cancel`
#[must_use]
pub fn auth_device_cancel() -> String {
    String::from("/api/v1/auth/device/cancel")
}

/// `POST /api/v1/auth/device/confirm`
#[must_use]
pub fn auth_device_confirm() -> String {
    String::from("/api/v1/auth/device/confirm")
}

/// `POST /api/v1/auth/device/deny`
#[must_use]
pub fn auth_device_deny() -> String {
    String::from("/api/v1/auth/device/deny")
}

/// `POST /api/v1/auth/device/inspect`
#[must_use]
pub fn auth_device_inspect() -> String {
    String::from("/api/v1/auth/device/inspect")
}

/// `POST /api/v1/auth/device/poll`
#[must_use]
pub fn auth_device_poll() -> String {
    String::from("/api/v1/auth/device/poll")
}

/// `POST /api/v1/auth/device/start`
#[must_use]
pub fn auth_device_start() -> String {
    String::from("/api/v1/auth/device/start")
}

/// `GET /api/v1/auth/directory`
#[must_use]
pub fn auth_directory() -> String {
    String::from("/api/v1/auth/directory")
}

/// `POST /api/v1/auth/login/finish`
#[must_use]
pub fn auth_login_finish() -> String {
    String::from("/api/v1/auth/login/finish")
}

/// `POST /api/v1/auth/login/start`
#[must_use]
pub fn auth_login_start() -> String {
    String::from("/api/v1/auth/login/start")
}

/// `POST /api/v1/auth/logout`
#[must_use]
pub fn auth_logout() -> String {
    String::from("/api/v1/auth/logout")
}

/// `POST /api/v1/auth/manage`
#[must_use]
pub fn auth_manage() -> String {
    String::from("/api/v1/auth/manage")
}

/// `GET /api/v1/auth/me`
#[must_use]
pub fn auth_me() -> String {
    String::from("/api/v1/auth/me")
}

/// `POST /api/v1/auth/oauth/approve`
#[must_use]
pub fn auth_oauth_approve() -> String {
    String::from("/api/v1/auth/oauth/approve")
}

/// `POST /api/v1/auth/oauth/client`
#[must_use]
pub fn auth_oauth_client() -> String {
    String::from("/api/v1/auth/oauth/client")
}

/// `POST /api/v1/auth/login/operator`
#[must_use]
pub fn auth_operator_sign_in() -> String {
    String::from("/api/v1/auth/login/operator")
}

/// `POST /api/v1/auth/reauthenticate/finish`
#[must_use]
pub fn auth_reauthenticate_finish() -> String {
    String::from("/api/v1/auth/reauthenticate/finish")
}

/// `POST /api/v1/auth/reauthenticate/start`
#[must_use]
pub fn auth_reauthenticate_start() -> String {
    String::from("/api/v1/auth/reauthenticate/start")
}

/// `POST /api/v1/auth/recovery`
#[must_use]
pub fn auth_recover_admin() -> String {
    String::from("/api/v1/auth/recovery")
}

/// `POST /api/v1/auth/register/finish`
#[must_use]
pub fn auth_registration_finish() -> String {
    String::from("/api/v1/auth/register/finish")
}

/// `POST /api/v1/auth/register/start`
#[must_use]
pub fn auth_registration_start() -> String {
    String::from("/api/v1/auth/register/start")
}

/// `GET /api/v1/auth/setup-link`
#[must_use]
pub fn auth_setup_link() -> String {
    String::from("/api/v1/auth/setup-link")
}

/// `POST /api/v1/auth/sign-in-link`
#[must_use]
pub fn auth_sign_in_link() -> String {
    String::from("/api/v1/auth/sign-in-link")
}

/// `GET /api/v1/auth/status`
#[must_use]
pub fn auth_status() -> String {
    String::from("/api/v1/auth/status")
}

/// `GET /api/v1/builds/{id}/logs`
#[must_use]
pub fn build_logs(id: i64) -> String {
    format!("/api/v1/builds/{id}/logs")
}

/// `GET /api/v1/system/build-machine`
#[must_use]
pub fn build_machine() -> String {
    String::from("/api/v1/system/build-machine")
}

/// `POST /api/v1/system/tunnel`
#[must_use]
pub fn change_tunnel() -> String {
    String::from("/api/v1/system/tunnel")
}

/// `POST /api/v1/system/builder/check`
#[must_use]
pub fn check_builder() -> String {
    String::from("/api/v1/system/builder/check")
}

/// `POST /api/v1/system/addresses/dashboard/check`
#[must_use]
pub fn check_dashboard_move() -> String {
    String::from("/api/v1/system/addresses/dashboard/check")
}

/// `POST /api/v1/system/updates/check`
#[must_use]
pub fn check_for_updates() -> String {
    String::from("/api/v1/system/updates/check")
}

/// `GET /api/v1/github/check`
#[must_use]
pub fn check_github_app() -> String {
    String::from("/api/v1/github/check")
}

/// `POST /api/v1/system/public-dns/addresses/check`
#[must_use]
pub fn check_public_addresses() -> String {
    String::from("/api/v1/system/public-dns/addresses/check")
}

/// `POST /api/v1/system/ssh-repositories/{repository}/check`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn check_ssh_repository(repository: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/system/ssh-repositories/{repository}/check",
        repository = encode_path(repository)?
    ))
}

/// `POST /api/v1/system/addresses/webhook/check`
#[must_use]
pub fn check_webhook_hostname() -> String {
    String::from("/api/v1/system/addresses/webhook/check")
}

/// `POST /api/v1/github/app`
#[must_use]
pub fn connect_github_app() -> String {
    String::from("/api/v1/github/app")
}

/// `PUT /api/v1/system/tailnet`
#[must_use]
pub fn connect_tailnet() -> String {
    String::from("/api/v1/system/tailnet")
}

/// `PUT /api/v1/system/tailscale`
#[must_use]
pub fn connect_tailscale() -> String {
    String::from("/api/v1/system/tailscale")
}

/// `POST /api/v1/applications`
#[must_use]
pub fn create_application() -> String {
    String::from("/api/v1/applications")
}

/// `POST /api/v1/applications/{id}/environments`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn create_environment(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/environments",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/applications/{id}/previews`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn create_preview(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/previews",
        id = encode_path(id)?
    ))
}

/// `DELETE /api/v1/applications/{id}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn delete_application(id: &str) -> Result<String, PathError> {
    Ok(format!("/api/v1/applications/{id}", id = encode_path(id)?))
}

/// `DELETE /api/v1/applications/{id}/secrets/{name}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn delete_application_secret(id: &str, name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/secrets/{name}",
        id = encode_path(id)?,
        name = encode_path(name)?
    ))
}

/// `DELETE /api/v1/system/build-machine`
#[must_use]
pub fn delete_build_machine() -> String {
    String::from("/api/v1/system/build-machine")
}

/// `DELETE /api/v1/system/dns/providers/{name}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn delete_dns_provider(name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/system/dns/providers/{name}",
        name = encode_path(name)?
    ))
}

/// `DELETE /api/v1/environments/{id}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn delete_environment(id: &str) -> Result<String, PathError> {
    Ok(format!("/api/v1/environments/{id}", id = encode_path(id)?))
}

/// `DELETE /api/v1/environments/{id}/secrets/{name}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn delete_environment_secret(id: &str, name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/secrets/{name}",
        id = encode_path(id)?,
        name = encode_path(name)?
    ))
}

/// `DELETE /api/v1/notifications/destinations/{name}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn delete_notification_destination(name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/notifications/destinations/{name}",
        name = encode_path(name)?
    ))
}

/// `DELETE /api/v1/previews/{id}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn delete_preview(id: &str) -> Result<String, PathError> {
    Ok(format!("/api/v1/previews/{id}", id = encode_path(id)?))
}

/// `DELETE /api/v1/system/ssh-repositories/{repository}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn delete_ssh_repository(repository: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/system/ssh-repositories/{repository}",
        repository = encode_path(repository)?
    ))
}

/// `DELETE /api/v1/system/tailnet-services`
#[must_use]
pub fn delete_tailnet_services() -> String {
    String::from("/api/v1/system/tailnet-services")
}

/// `DELETE /api/v1/system/telemetry/export`
#[must_use]
pub fn delete_telemetry_export() -> String {
    String::from("/api/v1/system/telemetry/export")
}

/// `DELETE /api/v1/volumes/{volume}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn delete_volume(volume: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/volumes/{volume}",
        volume = encode_path(volume)?
    ))
}

/// `POST /api/v1/environments/{id}/deploy`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn deploy_environment(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/deploy",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/applications/{id}/previews/local`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn deploy_local_preview(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/previews/local",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/previews/{id}/deploy`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn deploy_preview(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/previews/{id}/deploy",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/analytics/deployments`
#[must_use]
pub fn deployment_analytics() -> String {
    String::from("/api/v1/analytics/deployments")
}

/// `DELETE /api/v1/github/app/webhook`
#[must_use]
pub fn disable_github_webhook() -> String {
    String::from("/api/v1/github/app/webhook")
}

/// `DELETE /api/v1/github/app`
#[must_use]
pub fn disconnect_github_app() -> String {
    String::from("/api/v1/github/app")
}

/// `DELETE /api/v1/applications/{id}/repository`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn disconnect_manifest_repository(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/repository",
        id = encode_path(id)?
    ))
}

/// `DELETE /api/v1/system/tailnet`
#[must_use]
pub fn disconnect_tailnet() -> String {
    String::from("/api/v1/system/tailnet")
}

/// `DELETE /api/v1/system/tailscale`
#[must_use]
pub fn disconnect_tailscale() -> String {
    String::from("/api/v1/system/tailscale")
}

/// `GET /api/v1/system/dns/providers`
#[must_use]
pub fn dns_providers() -> String {
    String::from("/api/v1/system/dns/providers")
}

/// `GET /api/v1/applications/{id}/manifest`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn download_application_manifest(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/manifest",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/github/app/webhook`
#[must_use]
pub fn enable_github_webhook() -> String {
    String::from("/api/v1/github/app/webhook")
}

/// `GET /api/v1/environments/{id}/logs`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn environment_logs(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/logs",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/environments/{id}/secrets`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn environment_secrets(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/secrets",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/environments/{id}/status`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn environment_status(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/status",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/environments/{id}/traffic`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn environment_traffic(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/traffic",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/environments/{id}/exec`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn exec_environment_command(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/exec",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/applications/{id}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn get_application(id: &str) -> Result<String, PathError> {
    Ok(format!("/api/v1/applications/{id}", id = encode_path(id)?))
}

/// `GET /api/v1/environments/{id}/deployments/{deployment}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn get_deployment(id: &str, deployment: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/deployments/{deployment}",
        id = encode_path(id)?,
        deployment = encode_path(deployment)?
    ))
}

/// `GET /api/v1/diagnostics/{id}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn get_diagnostic(id: &str) -> Result<String, PathError> {
    Ok(format!("/api/v1/diagnostics/{id}", id = encode_path(id)?))
}

/// `GET /api/v1/environments/{id}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn get_environment(id: &str) -> Result<String, PathError> {
    Ok(format!("/api/v1/environments/{id}", id = encode_path(id)?))
}

/// `GET /api/v1/environments/{id}/detail`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn get_environment_detail(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/detail",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/operations/{id}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn get_operation(id: &str) -> Result<String, PathError> {
    Ok(format!("/api/v1/operations/{id}", id = encode_path(id)?))
}

/// `GET /api/v1/operations/{id}/timeline`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn get_operation_timeline(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/operations/{id}/timeline",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/overview`
#[must_use]
pub fn get_overview() -> String {
    String::from("/api/v1/overview")
}

/// `GET /api/v1/previews/{id}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn get_preview(id: &str) -> Result<String, PathError> {
    Ok(format!("/api/v1/previews/{id}", id = encode_path(id)?))
}

/// `GET /api/v1/volumes/{volume}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn get_volume(volume: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/volumes/{volume}",
        volume = encode_path(volume)?
    ))
}

/// `GET /api/v1/github`
#[must_use]
pub fn github() -> String {
    String::from("/api/v1/github")
}

/// `GET /api/v1/auth/accounts/{account}/hidden-setup-items`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn hidden_setup_items(account: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/auth/accounts/{account}/hidden-setup-items",
        account = encode_path(account)?
    ))
}

/// `PUT /api/v1/auth/accounts/{account}/hidden-setup-items/{item}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn hide_setup_item(account: &str, item: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/auth/accounts/{account}/hidden-setup-items/{item}",
        account = encode_path(account)?,
        item = encode_path(item)?
    ))
}

/// `POST /api/v1/auth/accounts/{account}/hidden-setup-items`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn import_setup_items(account: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/auth/accounts/{account}/hidden-setup-items",
        account = encode_path(account)?
    ))
}

/// `GET /api/v1/applications`
#[must_use]
pub fn list_applications() -> String {
    String::from("/api/v1/applications")
}

/// `GET /api/v1/audit`
#[must_use]
pub fn list_audit() -> String {
    String::from("/api/v1/audit")
}

/// `GET /api/v1/builds`
#[must_use]
pub fn list_builds() -> String {
    String::from("/api/v1/builds")
}

/// `GET /api/v1/environments/{id}/deployments/{deployment}/attempts`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn list_deployment_attempts(id: &str, deployment: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/deployments/{deployment}/attempts",
        id = encode_path(id)?,
        deployment = encode_path(deployment)?
    ))
}

/// `GET /api/v1/environments/{id}/deployments`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn list_deployments(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/deployments",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/environments/{id}/volumes`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn list_environment_volumes(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/volumes",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/events/kinds`
#[must_use]
pub fn list_event_kinds() -> String {
    String::from("/api/v1/events/kinds")
}

/// `GET /api/v1/events`
#[must_use]
pub fn list_events() -> String {
    String::from("/api/v1/events")
}

/// `GET /api/v1/applications/{id}/previews`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn list_previews(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/previews",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/applications/{id}/releases`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn list_releases(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/releases",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/volumes`
#[must_use]
pub fn list_volumes() -> String {
    String::from("/api/v1/volumes")
}

/// `POST /api/v1/mcp`
#[must_use]
pub fn mcp() -> String {
    String::from("/api/v1/mcp")
}

/// `PUT /api/v1/system/addresses/dashboard`
#[must_use]
pub fn move_dashboard() -> String {
    String::from("/api/v1/system/addresses/dashboard")
}

/// `GET /api/v1/notifications/deliveries`
#[must_use]
pub fn notification_deliveries() -> String {
    String::from("/api/v1/notifications/deliveries")
}

/// `GET /api/v1/notifications/destinations`
#[must_use]
pub fn notification_destinations() -> String {
    String::from("/api/v1/notifications/destinations")
}

/// `GET /api/v1/openapi.json`
#[must_use]
pub fn open_api_document() -> String {
    String::from("/api/v1/openapi.json")
}

/// `GET /api/v1/auth/phone-alerts`
#[must_use]
pub fn phone_alerts() -> String {
    String::from("/api/v1/auth/phone-alerts")
}

/// `POST /api/v1/applications/plan`
#[must_use]
pub fn plan_application() -> String {
    String::from("/api/v1/applications/plan")
}

/// `POST /api/v1/environments/{id}/promote/plan`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn plan_promotion(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/promote/plan",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/environments/{id}/promote`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn promote_environment(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/promote",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/applications/{id}/previews/prune`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn prune_previews(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/previews/prune",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/system/public-dns`
#[must_use]
pub fn public_dns() -> String {
    String::from("/api/v1/system/public-dns")
}

/// `PUT /api/v1/applications/{id}/secrets/{name}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn put_application_secret(id: &str, name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/secrets/{name}",
        id = encode_path(id)?,
        name = encode_path(name)?
    ))
}

/// `PUT /api/v1/system/build-machine`
#[must_use]
pub fn put_build_machine() -> String {
    String::from("/api/v1/system/build-machine")
}

/// `PUT /api/v1/system/dns/providers/{name}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn put_dns_provider(name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/system/dns/providers/{name}",
        name = encode_path(name)?
    ))
}

/// `PUT /api/v1/notifications/destinations/{name}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn put_notification_destination(name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/notifications/destinations/{name}",
        name = encode_path(name)?
    ))
}

/// `PUT /api/v1/system/settings/{key}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn put_setting(key: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/system/settings/{key}",
        key = encode_path(key)?
    ))
}

/// `PUT /api/v1/system/ssh-repositories/{repository}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn put_ssh_repository(repository: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/system/ssh-repositories/{repository}",
        repository = encode_path(repository)?
    ))
}

/// `PUT /api/v1/system/tailnet-services`
#[must_use]
pub fn put_tailnet_services() -> String {
    String::from("/api/v1/system/tailnet-services")
}

/// `PUT /api/v1/system/telemetry/export`
#[must_use]
pub fn put_telemetry_export() -> String {
    String::from("/api/v1/system/telemetry/export")
}

/// `POST /api/v1/environments/{id}/reconcile`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn reconcile_environment(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/reconcile",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/system/secrets/recover-key`
#[must_use]
pub fn recover_secret_key() -> String {
    String::from("/api/v1/system/secrets/recover-key")
}

/// `POST /api/v1/system/dns/refresh`
#[must_use]
pub fn refresh_dns() -> String {
    String::from("/api/v1/system/dns/refresh")
}

/// `POST /api/v1/environments/{id}/secrets/{name}/regenerate`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn regenerate_environment_secret(id: &str, name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/secrets/{name}/regenerate",
        id = encode_path(id)?,
        name = encode_path(name)?
    ))
}

/// `DELETE /api/v1/applications/{id}/services/{service}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn remove_application_service(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `DELETE /api/v1/applications/{id}/volumes/{volume}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn remove_application_volume(id: &str, volume: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/volumes/{volume}",
        id = encode_path(id)?,
        volume = encode_path(volume)?
    ))
}

/// `DELETE /api/v1/system/addresses/mcp`
#[must_use]
pub fn remove_mcp_hostname() -> String {
    String::from("/api/v1/system/addresses/mcp")
}

/// `DELETE /api/v1/applications/{id}/services/{service}/environment/{key}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn remove_service_environment_entry(
    id: &str,
    service: &str,
    key: &str,
) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/environment/{key}",
        id = encode_path(id)?,
        service = encode_path(service)?,
        key = encode_path(key)?
    ))
}

/// `DELETE /api/v1/applications/{id}/services/{service}/file`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn remove_service_file(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/file",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `DELETE /api/v1/applications/{id}/services/{service}/mount`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn remove_service_mount(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/mount",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `DELETE /api/v1/system/addresses/webhook`
#[must_use]
pub fn remove_webhook_hostname() -> String {
    String::from("/api/v1/system/addresses/webhook")
}

/// `POST /api/v1/environments/{id}/rename`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn rename_environment(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/rename",
        id = encode_path(id)?
    ))
}

/// `DELETE /api/v1/system/acme`
#[must_use]
pub fn reset_acme_account() -> String {
    String::from("/api/v1/system/acme")
}

/// `DELETE /api/v1/system/public-dns/addresses`
#[must_use]
pub fn reset_public_addresses() -> String {
    String::from("/api/v1/system/public-dns/addresses")
}

/// `DELETE /api/v1/system/settings/{key}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn reset_setting(key: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/system/settings/{key}",
        key = encode_path(key)?
    ))
}

/// `POST /api/v1/system/updates/restore`
#[must_use]
pub fn restore_backup() -> String {
    String::from("/api/v1/system/updates/restore")
}

/// `POST /api/v1/environments/{id}/restore`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn restore_deployment(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/restore",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/previews/{id}/restore`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn restore_preview_deployment(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/previews/{id}/restore",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/notifications/deliveries/{id}/retry`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn retry_notification_delivery(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/notifications/deliveries/{id}/retry",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/system/addresses/dashboard/rollback`
#[must_use]
pub fn roll_back_dashboard_move() -> String {
    String::from("/api/v1/system/addresses/dashboard/rollback")
}

/// `POST /api/v1/system/updates/rollback`
#[must_use]
pub fn rollback_update() -> String {
    String::from("/api/v1/system/updates/rollback")
}

/// `POST /api/v1/system/ssh-hosts/{host}/scan`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn scan_ssh_host(host: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/system/ssh-hosts/{host}/scan",
        host = encode_path(host)?
    ))
}

/// `PUT /api/v1/system/acme`
#[must_use]
pub fn set_acme_account() -> String {
    String::from("/api/v1/system/acme")
}

/// `PUT /api/v1/applications/{id}/exports`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_application_exports(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/exports",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/generated-secrets`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_application_generated_secrets(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/generated-secrets",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/imports`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_application_imports(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/imports",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/jobs`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_application_jobs(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/jobs",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/name`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_application_name(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/name",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/routes`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_application_routes(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/routes",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/variables`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_application_variables(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/variables",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/volumes`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_application_volumes(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/volumes",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/environments/{id}/branch`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_environment_branch(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/branch",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/environments/{environment}/rollback`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_environment_rollback(id: &str, environment: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/environments/{environment}/rollback",
        id = encode_path(id)?,
        environment = encode_path(environment)?
    ))
}

/// `PUT /api/v1/environments/{id}/source`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_environment_source(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/source",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/environments/{id}/sync`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_environment_sync(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/sync",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/environments/{id}/telemetry`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_environment_telemetry(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/telemetry",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/environments/{environment}/visibility`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_environment_visibility(id: &str, environment: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/environments/{environment}/visibility",
        id = encode_path(id)?,
        environment = encode_path(environment)?
    ))
}

/// `PUT /api/v1/applications/{id}/repository`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_manifest_repository(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/repository",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/repository/path`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_manifest_repository_path(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/repository/path",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/repository/sync`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_manifest_repository_sync(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/repository/sync",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/applications/{id}/repository/url`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_manifest_repository_url(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/repository/url",
        id = encode_path(id)?
    ))
}

/// `PUT /api/v1/system/addresses/mcp`
#[must_use]
pub fn set_mcp_hostname() -> String {
    String::from("/api/v1/system/addresses/mcp")
}

/// `PUT /api/v1/system/public-dns/addresses`
#[must_use]
pub fn set_public_addresses() -> String {
    String::from("/api/v1/system/public-dns/addresses")
}

/// `PUT /api/v1/applications/{id}/secrets/{name}/access`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_secret_access(id: &str, name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/secrets/{name}/access",
        id = encode_path(id)?,
        name = encode_path(name)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/arguments`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_arguments(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/arguments",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/command`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_command(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/command",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/source/git/context`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_context(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/source/git/context",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/resources/cpu`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_cpu(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/resources/cpu",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/depends-on`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_depends_on(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/depends-on",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/source/git/dockerfile`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_dockerfile(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/source/git/dockerfile",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/environment`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_environment(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/environment",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/environment/{key}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_environment_entry(
    id: &str,
    service: &str,
    key: &str,
) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/environment/{key}",
        id = encode_path(id)?,
        service = encode_path(service)?,
        key = encode_path(key)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/file`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_file(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/file",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/files`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_files(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/files",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/general`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_general(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/general",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/source/git/branch`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_git_branch(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/source/git/branch",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/source/git/commit`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_git_commit(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/source/git/commit",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/source/git/url`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_git_url(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/source/git/url",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/healthcheck/command`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_health_command(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/healthcheck/command",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/healthcheck/interval`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_health_interval(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/healthcheck/interval",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/healthcheck/path`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_health_path(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/healthcheck/path",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/healthcheck/port`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_health_port(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/healthcheck/port",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/healthcheck/retries`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_health_retries(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/healthcheck/retries",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/healthcheck/start-period`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_health_start_period(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/healthcheck/start-period",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/healthcheck/timeout`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_health_timeout(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/healthcheck/timeout",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/healthcheck`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_healthcheck(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/healthcheck",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/source/image`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_image(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/source/image",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/resources/memory`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_memory(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/resources/memory",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/mount`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_mount(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/mount",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/mounts`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_mounts(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/mounts",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/name`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_name(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/name",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/process`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_process(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/process",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/receives-telemetry`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_receives_telemetry(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/receives-telemetry",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/replicas`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_replicas(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/replicas",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/resources`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_resources(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/resources",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/rollout`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_rollout(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/rollout",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/secrets`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_secrets(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/secrets",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/security`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_security(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/security",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/applications/{id}/services/{service}/source`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn set_service_source(id: &str, service: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/applications/{id}/services/{service}/source",
        id = encode_path(id)?,
        service = encode_path(service)?
    ))
}

/// `PUT /api/v1/system/addresses/webhook`
#[must_use]
pub fn set_webhook_hostname() -> String {
    String::from("/api/v1/system/addresses/webhook")
}

/// `GET /api/v1/system/settings`
#[must_use]
pub fn settings() -> String {
    String::from("/api/v1/system/settings")
}

/// `POST /api/v1/setup/advance`
#[must_use]
pub fn setup_advance() -> String {
    String::from("/api/v1/setup/advance")
}

/// `DELETE /api/v1/setup/dns/providers/{name}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn setup_delete_dns_provider(name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/setup/dns/providers/{name}",
        name = encode_path(name)?
    ))
}

/// `POST /api/v1/setup/plan`
#[must_use]
pub fn setup_plan() -> String {
    String::from("/api/v1/setup/plan")
}

/// `PUT /api/v1/setup/dns/providers/{name}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn setup_put_dns_provider(name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/setup/dns/providers/{name}",
        name = encode_path(name)?
    ))
}

/// `POST /api/v1/setup/dns/refresh`
#[must_use]
pub fn setup_refresh_dns() -> String {
    String::from("/api/v1/setup/dns/refresh")
}

/// `POST /api/v1/setup/session`
#[must_use]
pub fn setup_start_session() -> String {
    String::from("/api/v1/setup/session")
}

/// `GET /api/v1/setup`
#[must_use]
pub fn setup_status() -> String {
    String::from("/api/v1/setup")
}

/// `DELETE /api/v1/auth/accounts/{account}/hidden-setup-items`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn show_setup_items(account: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/auth/accounts/{account}/hidden-setup-items",
        account = encode_path(account)?
    ))
}

/// `GET /api/v1/system/ssh-repositories`
#[must_use]
pub fn ssh_repositories() -> String {
    String::from("/api/v1/system/ssh-repositories")
}

/// `POST /api/v1/environments/{id}/start`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn start_environment(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/start",
        id = encode_path(id)?
    ))
}

/// `POST /api/v1/github/app/form`
#[must_use]
pub fn start_github_app() -> String {
    String::from("/api/v1/github/app/form")
}

/// `POST /api/v1/environments/{id}/stop`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn stop_environment(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/stop",
        id = encode_path(id)?
    ))
}

/// `DELETE /api/v1/auth/phone-alerts`
#[must_use]
pub fn stop_phone_alerts() -> String {
    String::from("/api/v1/auth/phone-alerts")
}

/// `GET /api/v1/environments/{id}/logs/stream`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn stream_environment_logs(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/environments/{id}/logs/stream",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/events/stream`
#[must_use]
pub fn stream_events() -> String {
    String::from("/api/v1/events/stream")
}

/// `GET /api/v1/operations/{id}/timeline/stream`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn stream_operation_timeline(id: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/operations/{id}/timeline/stream",
        id = encode_path(id)?
    ))
}

/// `GET /api/v1/system/checks`
#[must_use]
pub fn system_checks() -> String {
    String::from("/api/v1/system/checks")
}

/// `GET /api/v1/system/configuration`
#[must_use]
pub fn system_configuration() -> String {
    String::from("/api/v1/system/configuration")
}

/// `GET /api/v1/system/readiness`
#[must_use]
pub fn system_readiness() -> String {
    String::from("/api/v1/system/readiness")
}

/// `GET /api/v1/system/resources`
#[must_use]
pub fn system_resources() -> String {
    String::from("/api/v1/system/resources")
}

/// `GET /api/v1/system/status`
#[must_use]
pub fn system_status() -> String {
    String::from("/api/v1/system/status")
}

/// `GET /api/v1/system/tailnet`
#[must_use]
pub fn tailnet() -> String {
    String::from("/api/v1/system/tailnet")
}

/// `GET /api/v1/system/tailnet-services`
#[must_use]
pub fn tailnet_services() -> String {
    String::from("/api/v1/system/tailnet-services")
}

/// `GET /api/v1/system/tailscale`
#[must_use]
pub fn tailscale() -> String {
    String::from("/api/v1/system/tailscale")
}

/// `GET /api/v1/system/telemetry/export`
#[must_use]
pub fn telemetry_export() -> String {
    String::from("/api/v1/system/telemetry/export")
}

/// `POST /api/v1/system/heartbeat/test`
#[must_use]
pub fn test_heartbeat() -> String {
    String::from("/api/v1/system/heartbeat/test")
}

/// `POST /api/v1/notifications/destinations/{name}/test`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn test_notification_destination(name: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/notifications/destinations/{name}/test",
        name = encode_path(name)?
    ))
}

/// `POST /api/v1/auth/phone-alerts/test`
#[must_use]
pub fn test_phone_alerts() -> String {
    String::from("/api/v1/auth/phone-alerts/test")
}

/// `POST /api/v1/system/telemetry/export/test`
#[must_use]
pub fn test_telemetry_export() -> String {
    String::from("/api/v1/system/telemetry/export/test")
}

/// `GET /api/v1/system/tunnel/accounts/{provider}`
///
/// # Errors
/// `PathError` if a parameter is empty, `.` or `..`.
pub fn tunnel_accounts(provider: &str) -> Result<String, PathError> {
    Ok(format!(
        "/api/v1/system/tunnel/accounts/{provider}",
        provider = encode_path(provider)?
    ))
}

/// `GET /api/v1/system/tunnel`
#[must_use]
pub fn tunnel_state() -> String {
    String::from("/api/v1/system/tunnel")
}

/// `GET /api/v1/system/updates`
#[must_use]
pub fn update_status() -> String {
    String::from("/api/v1/system/updates")
}

/// `GET /api/v1/audit/verify`
#[must_use]
pub fn verify_audit() -> String {
    String::from("/api/v1/audit/verify")
}
