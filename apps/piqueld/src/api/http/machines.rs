//! Machine endpoints: listing the machines with their health, and adding,
//! changing and removing them.
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::api::{Envelope, Machines};
use piqueld_core::machines::{Machine, MachineName, MachineSettings};

use super::access::Audited;
use super::{ApiError, ApiJson, ApiPath, ApiState, ok, openapi::ApiErrors};

/// Lists the machines.
///
/// Every machine, the host included, with what Swarm and its Docker Engine
/// report about it, and the address the Swarm advertises to them.
#[utoipa::path(get,path="/api/v1/system/machines",operation_id="listMachines",
    responses((status=200,description="Every machine",body=Envelope<Machines>),ApiErrors<503>))]
pub(super) async fn list(State(state): State<ApiState>) -> impl IntoResponse {
    ok(state.machines().await)
}

/// Adds a machine, or replaces its settings.
///
/// It applies at once, and the change is recorded in the audit trail. Fails
/// with 422 `machine_invalid` when the settings don't fit the machine, such
/// as another machine without its Docker Engine.
#[utoipa::path(put,path="/api/v1/system/machines/{name}",operation_id="putMachine",
    params(("name"=String,Path,description="The machine's name, such as `nixosbtw`; `host` is the host")),
    request_body=MachineSettings,
    responses((status=200,description="The machine",body=Envelope<Machine>),ApiErrors<400, 415, 422, 503>))]
pub(super) async fn put(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(name): ApiPath<String>,
    ApiJson(settings): ApiJson<MachineSettings>,
) -> Result<impl IntoResponse, ApiError> {
    let name = MachineName::parse(name)?;
    Ok(ok(state
        .put_machine(audited.author(&identity), &name, settings)
        .await?))
}

/// Removes a machine.
///
/// Fails with 409 `machine_protected` for the host, which is always a
/// machine.
#[utoipa::path(delete,path="/api/v1/system/machines/{name}",operation_id="deleteMachine",
    params(("name"=String,Path,description="The machine's name")),
    responses((status=200,body=Envelope<bool>),ApiErrors<400, 404, 409, 503>))]
pub(super) async fn delete(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(name): ApiPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    state
        .remove_machine(audited.author(&identity), &MachineName::parse(name)?)
        .await?;
    Ok(ok(true))
}
