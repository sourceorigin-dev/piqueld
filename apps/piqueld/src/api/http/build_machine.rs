//! Build machine endpoints: the `BuildKit` daemon and image repository images
//! build on, connected, changed and disconnected as a pair.
use crate::api::ApplicationError;
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{BuildMachine, Envelope};
use piqueld_core::build_machine::RemoteBuild;

use super::access::Audited;
use super::{ApiError, ApiJson, ApiState, detached, ok, openapi::ApiErrors};

/// Reports the build machine images build on: where it is set, its
/// `BuildKit` daemon and image repository, and its latest check.
///
/// Needs `system:read` or `settings:manage`. `source` is `configured` while
/// `[build] builder` and `repository` pin it in the configuration file,
/// `changed` when it was connected through the API, and `default` while
/// images build on this host's Docker Engine.
#[utoipa::path(
    get,
    path = "/api/v1/system/build-machine",
    operation_id = "buildMachine",
    summary = "Show the build machine",
    responses(
        (status = 200, description = "Success", body = Envelope<BuildMachine>),
        ApiErrors<403, 503>,
    )
)]
pub(super) async fn status(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.build_machine().await?))
}

/// Connects a build machine, or replaces the one connected.
///
/// Registers a candidate with Buildx, checks for a running `BuildKit` node
/// and anonymous access to the registry's `/v2/` API, then saves the pair
/// for new builds. Running builds finish where they started. Returns 409
/// `integration_pinned` while the configuration file pins the pair or 422
/// `build_machine_check_failed` naming the failed check. Either refusal
/// leaves the previous connection in use.
#[utoipa::path(
    put,
    path = "/api/v1/system/build-machine",
    operation_id = "putBuildMachine",
    summary = "Connect or change the build machine",
    request_body = RemoteBuild,
    responses(
        (status = 200, description = "Success", body = Envelope<BuildMachine>),
        ApiErrors<400, 409, 415, 422, 503>,
    )
)]
pub(super) async fn put(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(remote): ApiJson<RemoteBuild>,
) -> Result<impl IntoResponse, ApiError> {
    let change =
        async move { (state.connect_build_machine(audited.author(&identity), remote)).await };
    Ok(ok(
        detached(change, ApplicationError::BuildMachineChange).await?
    ))
}

/// Disconnects the build machine connected through the API.
///
/// Builds that start afterwards run on this host's Docker Engine; builds
/// already running finish where they started. Works while `[build] builder`
/// and `repository` pin a build machine in the configuration file, to remove
/// the one stored, leaving the file's in use. 404 when none is connected.
#[utoipa::path(
    delete,
    path = "/api/v1/system/build-machine",
    operation_id = "deleteBuildMachine",
    summary = "Disconnect the build machine",
    responses(
        (status = 200, description = "Success", body = Envelope<BuildMachine>),
        ApiErrors<404, 503>,
    )
)]
pub(super) async fn delete(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move { (state.disconnect_build_machine(audited.author(&identity))).await };
    Ok(ok(
        detached(change, ApplicationError::BuildMachineChange).await?
    ))
}
