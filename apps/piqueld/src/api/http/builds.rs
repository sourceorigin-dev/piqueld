//! Git source build history and captured build output.
use super::{ApiError, ApiPath, ApiQuery, ApiState, QueryParams, ok, openapi::ApiErrors};
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::ApiErrorCode;
use piqueld_core::{
    ApplicationId, EnvironmentId,
    access::{AppPermission, GlobalPermission},
    api::{BuildLogPage, BuildRecord, Envelope, Page},
};
use serde::Deserialize;

/// Query parameters of listing builds.
#[derive(Default, Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in=Query)]
pub(super) struct BuildQuery {
    /// Only include builds of this application's environments.
    application_id: Option<String>,
    /// Only include builds for this environment.
    environment_id: Option<String>,
    /// `next_cursor` from a previous page.
    cursor: Option<String>,
    /// Page size; defaults to 50.
    #[param(minimum = 1, maximum = 100, default = 50)]
    limit: Option<usize>,
}

impl QueryParams for BuildQuery {
    const INVALID_CODE: ApiErrorCode = ApiErrorCode::PaginationInvalid;
    const INVALID_MESSAGE: &'static str = "invalid build query";
}

/// Lists Git source builds and job runs, newest first.
///
/// Optionally filtered to one application or environment. Follow `next_cursor` to load older
/// records. A build machine's endpoint, in `provenance.builder`, needs `system:read`.
#[utoipa::path(get,path="/api/v1/builds",operation_id="listBuilds",params(BuildQuery),
    responses((status=200,description="Build history, newest first",body=Envelope<Page<BuildRecord>>),
    ApiErrors<400, 503>))]
pub(super) async fn list(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    ApiQuery(query): ApiQuery<BuildQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let application = query.application_id.map(ApplicationId::parse).transpose()?;
    let environment = query.environment_id.map(EnvironmentId::parse).transpose()?;
    let mut page = state
        .builds(
            application.as_ref(),
            environment.as_ref(),
            &identity.grants.app_scope(AppPermission::Read),
            query.cursor.as_deref(),
            query.limit.unwrap_or(piqueld_store::DEFAULT_PAGE_SIZE),
        )
        .await?;
    identity.redact_builder(&mut page);
    Ok(ok(page))
}

impl Identity {
    /// Removes the build machine's endpoint from `page`'s builds without
    /// `system:read`, which the build machine's address needs.
    fn redact_builder(&self, page: &mut Page<BuildRecord>) {
        if !self.grants.has_global(GlobalPermission::SystemRead) {
            for provenance in page
                .items
                .iter_mut()
                .filter_map(|build| build.provenance.as_mut())
            {
                provenance.builder = None;
            }
        }
    }
}

/// Query parameters of reading a build's output.
#[derive(Default, Deserialize, utoipa::IntoParams)]
#[serde(default, deny_unknown_fields)]
#[into_params(parameter_in=Query)]
pub(super) struct OutputQuery {
    /// `previous_offset` from a previous page, to load older output.
    before: Option<i64>,
    /// Only include this output stream.
    stream: Option<piqueld_core::api::LogStream>,
}

impl QueryParams for OutputQuery {
    const INVALID_CODE: ApiErrorCode = ApiErrorCode::BuildQueryInvalid;
    const INVALID_MESSAGE: &'static str = "invalid build log query";
}

/// Gets captured output for one build.
///
/// Returns the newest bounded page of output in chronological order. Pass the
/// page's `previous_offset` as `before` to load older output.
#[utoipa::path(get,path="/api/v1/builds/{id}/logs",operation_id="buildLogs",params(("id"=i64,Path),OutputQuery), responses((status=200,description="Bounded build output",body=Envelope<BuildLogPage>),ApiErrors<400, 404, 503>))]
pub(super) async fn logs(
    State(state): State<ApiState>,
    ApiPath(id): ApiPath<i64>,
    ApiQuery(query): ApiQuery<OutputQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.build_logs(id, query.before, query.stream).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use piqueld_core::access::Grants;

    #[test]
    fn the_build_machine_endpoint_shows_only_with_system_read() {
        let build: BuildRecord = serde_json::from_value(serde_json::json!({
            "id": 1,
            "environment_id": "env-01a16d91fb2c7b93bfe138a7d95dc560",
            "operation_id": "op-1",
            "service": "web",
            "source": {"type": "image", "image": "docker.io/library/nginx:1.27"},
            "state": "succeeded",
            "started_at_ms": 0,
            "finished_at_ms": null,
            "commit": null,
            "image_id": null,
            "provenance": {
                "platform": "linux/arm64",
                "builder": "tls://build.example.ts.net:1234",
                "base_images": [],
            },
            "log_bytes": 0,
            "log_truncated": false,
            "log_expired": false,
        }))
        .expect("the build decodes");
        let mut identity = Identity::operator(piqueld_core::auth::HostOperator { uid: 1000 }, None);
        for (grants, shown) in [(Grants::default(), false), (Grants::admin(), true)] {
            identity.grants = grants;
            let mut page = Page {
                items: vec![build.clone()],
                next_cursor: None,
            };
            identity.redact_builder(&mut page);
            let provenance = page.items[0]
                .provenance
                .as_ref()
                .expect("the build has provenance");
            assert_eq!(provenance.builder.is_some(), shown);
            assert_eq!(provenance.platform, "linux/arm64");
        }
    }
}
