//! Machine endpoints: listing the machines with their health, and adding,
//! changing and removing them.
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{Envelope, Machines};
use piqueld_core::machines::{Machine, MachineName, MachineSettings};

use super::access::Audited;
use super::{ApiError, ApiJson, ApiPath, ApiState, ok, openapi::ApiErrors};

/// Lists the machines.
///
/// Every machine, the host included, the configuration file's first, with
/// what Swarm and its Docker Engine report about it, and the address the
/// Swarm advertises to them. Needs `system:read` or `settings:manage`.
#[utoipa::path(get,path="/api/v1/system/machines",operation_id="listMachines",
    responses((status=200,description="Every machine",body=Envelope<Machines>),ApiErrors<403, 503>))]
pub(super) async fn list(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.machines().await?))
}

/// Adds a machine, or replaces its settings.
///
/// It applies at once, and the change is recorded in the audit trail. Fails
/// with 409 `integration_pinned` while the configuration file declares the
/// machine, and with 422 `machine_invalid` when the settings don't fit it,
/// such as another machine without its Docker Engine.
#[utoipa::path(put,path="/api/v1/system/machines/{name}",operation_id="putMachine",
    params(("name"=String,Path,description="The machine's name, such as `nixosbtw`; `host` is the host")),
    request_body=MachineSettings,
    responses((status=200,description="The machine",body=Envelope<Machine>),ApiErrors<400, 409, 415, 422, 503>))]
pub(super) async fn put(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(name): ApiPath<MachineName>,
    ApiJson(settings): ApiJson<MachineSettings>,
) -> Result<impl IntoResponse, ApiError> {
    let machine = Machine { name, settings };
    state
        .put_machine(audited.author(&identity), &machine)
        .await?;
    Ok(ok(machine))
}

/// Removes a machine saved through the API.
///
/// Removing the host resets its settings to their defaults. A machine the
/// configuration file declares stays; removing it fails with 409
/// `integration_pinned` unless one of its name was saved before.
#[utoipa::path(delete,path="/api/v1/system/machines/{name}",operation_id="deleteMachine",
    params(("name"=String,Path,description="The machine's name")),
    responses((status=200,body=Envelope<bool>),ApiErrors<400, 404, 409, 503>))]
pub(super) async fn delete(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(name): ApiPath<MachineName>,
) -> Result<impl IntoResponse, ApiError> {
    state
        .delete_machine(audited.author(&identity), &name)
        .await?;
    Ok(ok(true))
}
