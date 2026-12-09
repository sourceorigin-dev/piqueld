//! Applications: listing, reading, applying and planning whole manifests,
//! deletion, and manifest download. Mutations of applications and
//! their environments are submitted through an `extract::Mutator`.
use super::extract::{IdempotencyKey, ManifestUpload, Mutator};
use super::{ApiError, ApiPath, ApiQuery, ApiState, QueryParams, ok, openapi::ApiErrors};
use crate::api::Mutation;
use crate::auth::Identity;
use axum::{
    Extension,
    extract::State,
    http::header,
    response::{IntoResponse, Response},
};
use piqueld_core::ApiErrorCode;
use piqueld_core::api::{
    ApplicationSummary, ApplicationView, ApplyApplicationRequest, DeletedApplication, Envelope,
    Page, PlanView, SavedApplication,
};
use piqueld_core::{ApplicationId, EnvironmentId, EnvironmentName};
use serde::Deserialize;

/// Cursor pagination, and a name filter, for the application list.
#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct ListQuery {
    /// `next_cursor` from a previous page.
    cursor: Option<String>,
    /// Only the application with exactly this name, if any.
    name: Option<String>,
    /// Page size.
    #[param(minimum = 1, maximum = 100, default = 100)]
    limit: Option<u16>,
}

impl QueryParams for ListQuery {
    /// The same error as an out-of-range `limit`.
    const INVALID_CODE: ApiErrorCode = ApiErrorCode::PaginationInvalid;
    const INVALID_MESSAGE: &'static str = "pagination parameters are invalid";
}

/// Lists the applications the caller may read, one page at a time.
#[utoipa::path(
    get,
    path = "/api/v1/applications",
    operation_id = "listApplications",
    summary = "List applications",
    params(ListQuery),
    responses(
        (status = 200, description = "Success", body = Envelope<Page<ApplicationSummary>>),
        ApiErrors<400, 500, 503>,
    )
)]
pub(super) async fn list(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state
        .applications(
            &identity
                .grants
                .app_scope(piqueld_core::access::AppPermission::Read),
            query.name.as_deref(),
            query.cursor.as_deref(),
            query.limit,
        )
        .await?))
}

/// Returns one application and its environments.
#[utoipa::path(
    get,
    path = "/api/v1/applications/{id}",
    operation_id = "getApplication",
    summary = "Get an application and its environments",
    params(("id" = String, Path, min_length = 8, max_length = 64)),
    responses(
        (status = 200, description = "Success", body = Envelope<ApplicationView>),
        ApiErrors<400, 404, 500, 503>,
    )
)]
pub(super) async fn get(
    State(state): State<ApiState>,
    ApiPath(id): ApiPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.application(&ApplicationId::parse(id)?).await?))
}

/// Saves a manifest as an application's configuration and, when asked, deploys it.
#[utoipa::path(
    post, path = "/api/v1/applications/apply", operation_id = "applyApplication",
    summary = "Apply an application manifest",
    params(ApplyQuery,("X-Expected-Generation"=Option<u64>,Header,description="TOML only: required unless forced; zero requires absence. JSON uses `expected_generation` in the request body."),("X-Expected-Application-Id"=Option<String>,Header,description="TOML only: inspected application identity. JSON uses `expected_application_id` in the request body."),IdempotencyKey),
    request_body(content((ApplyApplicationRequest = "application/json"), (String = "application/toml"), (String = "text/toml"))),
    responses(
        (status = 200, description = "Configuration saved", body = Envelope<SavedApplication>),
        (status = 202, description = "Configuration saved and deployment accepted", body = Envelope<SavedApplication>),
        ApiErrors<400, 409, 413, 415, 422, 500, 502, 503>)
)]
pub(super) async fn apply(
    mutator: Mutator,
    ApiQuery(query): ApiQuery<ApplyQuery>,
    upload: ManifestUpload,
) -> Result<Response, ApiError> {
    mutator
        .accept(
            Mutation::save_deleting(
                upload.manifest,
                upload.expected_application_id,
                query.deploy,
                environment_names(query.delete_environments.as_deref())?,
            ),
            upload.expected_generation,
            query.force,
        )
        .await
}

/// The environment names in a comma-separated query value, if any.
fn environment_names(names: Option<&str>) -> Result<Vec<EnvironmentName>, ApiError> {
    names
        .into_iter()
        .flat_map(|names| names.split(','))
        .filter(|name| !name.is_empty())
        .map(EnvironmentName::parse)
        .collect::<Result<_, _>>()
        .map_err(ApiError::from)
}

/// Query parameters of applying a manifest.
#[derive(Default, Deserialize, utoipa::IntoParams)]
#[serde(default, deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub(super) struct ApplyQuery {
    /// Explicitly bypass revision and identity preconditions.
    pub(super) force: bool,
    /// Deploy the saved configuration to the application's only environment or,
    /// when its manifest declares environments, every declared one not promoted
    /// from another; omission saves only.
    deploy: bool,
    /// Comma-separated names of environments whose block the saved manifest
    /// has and this one removes, to delete with their secrets and deployment
    /// history, detaching their volumes; omission keeps them running.
    delete_environments: Option<String>,
}

impl QueryParams for ApplyQuery {
    const INVALID_CODE: ApiErrorCode = ApiErrorCode::QueryInvalid;
    const INVALID_MESSAGE: &'static str =
        "force and deploy must be true or false, and delete_environments must appear at most once";
}

/// Application deletion preconditions and confirmation.
#[derive(Default, Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub(super) struct DeleteApplicationQuery {
    /// Current application revision; required unless forced.
    expected_generation: Option<u64>,
    /// Explicitly bypass the revision precondition. Never skips confirmation.
    #[serde(default)]
    force: bool,
    /// Comma-separated names of every environment; required when there are several.
    environments: Option<String>,
}

impl QueryParams for DeleteApplicationQuery {
    const INVALID_CODE: ApiErrorCode = ApiErrorCode::QueryInvalid;
    const INVALID_MESSAGE: &'static str =
        "expected_generation must be an integer and force must be true or false";
}

/// Deletes an application, with its environments and previews, after the generation precondition;
/// accepts the deletion operations.
#[utoipa::path(
    delete, path = "/api/v1/applications/{id}", operation_id = "deleteApplication",
    summary = "Delete an application with its environments, detaching their volumes, and its previews",
    params(("id" = String, Path, min_length = 8, max_length = 64), DeleteApplicationQuery,IdempotencyKey),
    responses(
        (status = 202, description = "Deletion operations", body = Envelope<DeletedApplication>),
        ApiErrors<400, 404, 409, 500, 503>)
)]
pub(super) async fn delete(
    mutator: Mutator,
    ApiPath(id): ApiPath<String>,
    ApiQuery(query): ApiQuery<DeleteApplicationQuery>,
) -> Result<Response, ApiError> {
    let environments = environment_names(query.environments.as_deref())?;
    mutator
        .accept(
            Mutation::DeleteApplication {
                id: ApplicationId::parse(id)?,
                environments,
            },
            query.expected_generation,
            query.force,
        )
        .await
}

/// Previews applying a manifest without changing anything.
#[utoipa::path(
    post, path = "/api/v1/applications/plan", operation_id = "planApplication",
    summary = "Preview an application manifest",
    params(PlanQuery,("X-Expected-Generation"=Option<u64>,Header,description="TOML only: inspected intent revision; zero requires absence. JSON uses `expected_generation` in the request body."),("X-Expected-Application-Id"=Option<String>,Header,description="TOML only: inspected application identity. JSON uses `expected_application_id` in the request body.")),
    request_body(content((ApplyApplicationRequest = "application/json"), (String = "application/toml"), (String = "text/toml"))),
    responses(
        (status = 200, description = "Preview", body = Envelope<PlanView>),
        ApiErrors<400, 409, 413, 415, 422, 500, 502, 503>)
)]
pub(super) async fn plan(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    ApiQuery(query): ApiQuery<PlanQuery>,
    upload: ManifestUpload,
) -> Result<impl IntoResponse, ApiError> {
    let environment = query.environment.map(EnvironmentId::parse).transpose()?;
    Ok(ok(state
        .plan(
            &identity.grants,
            upload.manifest,
            upload.expected_generation,
            upload.expected_application_id,
            environment.as_ref(),
        )
        .await?))
}

/// Environment a preview compares against.
#[derive(Default, Deserialize, utoipa::IntoParams)]
#[serde(default, deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub(super) struct PlanQuery {
    /// Environment of the application whose latest deployment and runtime the
    /// preview compares against; defaults to its only environment.
    environment: Option<String>,
}

impl QueryParams for PlanQuery {
    const INVALID_CODE: ApiErrorCode = ApiErrorCode::QueryInvalid;
    const INVALID_MESSAGE: &'static str = "environment must appear at most once";
}

/// Query parameters of deleting an environment or application.
#[derive(Default, Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub(super) struct GenerationQuery {
    /// Current intent revision; optional for reconcile, required for deletion unless forced.
    pub(super) expected_generation: Option<u64>,
    /// Explicitly bypass intent preconditions.
    #[serde(default)]
    pub(super) force: bool,
}

impl QueryParams for GenerationQuery {
    const INVALID_CODE: ApiErrorCode = ApiErrorCode::GenerationInvalid;
    const INVALID_MESSAGE: &'static str = "invalid expected generation";
}

/// Downloads the saved configuration as a TOML manifest.
///
/// Reads only saved configuration, so it works while the runtime is unavailable.
#[utoipa::path(get,path="/api/v1/applications/{id}/manifest",operation_id="downloadApplicationManifest",
    params(("id"=String,Path)),
    responses((status=200,description="Saved application configuration",body=String,content_type="application/toml",
        headers(("Content-Disposition"=String,description="Attachment filename for the saved TOML manifest"),
                ("Cache-Control"=String,description="no-store"))),
    ApiErrors<400, 404, 500, 503>))]
pub(super) async fn manifest_download(
    State(state): State<ApiState>,
    ApiPath(id): ApiPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let manifest = state.manifest(&ApplicationId::parse(id)?).await?;
    let filename = format!("attachment; filename=\"{}\"", manifest.filename);
    Ok((
        [
            (header::CONTENT_TYPE, "application/toml".to_owned()),
            (header::CONTENT_DISPOSITION, filename),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        manifest.contents,
    ))
}
