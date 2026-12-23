//! The collector the daemon exports its own telemetry to: the `[telemetry]`
//! endpoint, or one saved through the API.
use crate::api::ApplicationError;
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{Envelope, TelemetryExport, TelemetryExportRequest};

use super::access::Audited;
use super::{ApiError, ApiJson, ApiState, detached, ok, openapi::ApiErrors};

/// Reports the collector, its source, availability and whether headers
/// are set. Header values stay private.
///
/// Needs `system:read` or `settings:manage`. `source` is `configured` while
/// `[telemetry] endpoint` is set in the configuration file, which then can't
/// be changed here.
#[utoipa::path(get,path="/api/v1/system/telemetry/export",operation_id="telemetryExport",responses((status=200,body=Envelope<TelemetryExport>),ApiErrors<403, 503>))]
pub(super) async fn export(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.telemetry_export().await?))
}

/// Saves the collector and its headers, after a test export to it
/// succeeds, and exports there at once without a restart.
///
/// Omit `headers` to keep saved headers for the same endpoint. To change
/// endpoints, replace them or send an empty string to remove them.
/// A concurrent change to retained headers returns 409 `telemetry_export_invalid`.
/// Fails with 409 `integration_pinned` while `[telemetry] endpoint` is set
/// in the configuration file, 400 `telemetry_export_invalid` when the
/// endpoint or headers don't parse, and 422 `telemetry_export_check_failed`
/// when the collector refuses the test export or can't be reached.
#[utoipa::path(put,path="/api/v1/system/telemetry/export",operation_id="putTelemetryExport",request_body=TelemetryExportRequest,responses((status=200,body=Envelope<TelemetryExport>),ApiErrors<400, 409, 415, 422, 500, 503>))]
pub(super) async fn put_export(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(request): ApiJson<TelemetryExportRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let change =
        async move { (state.put_telemetry_export(audited.author(&identity), request)).await };
    Ok(ok(detached(
        change,
        ApplicationError::TelemetryExportChange,
    )
    .await?))
}

/// Removes the saved collector and stops exporting to it at once.
///
/// Works while `[telemetry] endpoint` is set in the configuration file, to
/// delete a saved collector left behind. Fails with 404 when none is saved.
#[utoipa::path(delete,path="/api/v1/system/telemetry/export",operation_id="deleteTelemetryExport",responses((status=200,body=Envelope<TelemetryExport>),ApiErrors<404, 500, 503>))]
pub(super) async fn delete_export(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move { (state.delete_telemetry_export(audited.author(&identity))).await };
    Ok(ok(detached(
        change,
        ApplicationError::TelemetryExportChange,
    )
    .await?))
}

/// Sends one test log record to the collector in use.
///
/// Fails with 404 when there is none, and 422
/// `telemetry_export_check_failed` when it refuses the record or can't be
/// reached.
#[utoipa::path(post,path="/api/v1/system/telemetry/export/test",operation_id="testTelemetryExport",responses((status=200,body=Envelope<TelemetryExport>),ApiErrors<404, 422, 503>))]
pub(super) async fn test_export(
    State(state): State<ApiState>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.test_telemetry_export().await?))
}
