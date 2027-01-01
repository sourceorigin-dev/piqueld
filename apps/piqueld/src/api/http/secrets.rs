//! Write-only values and metadata-only secret lifecycle endpoints: generated
//! secrets per environment, and each application's store of manually set secrets.
use super::access::Audited;
use super::extract::{body_timeout, single_header};
use super::{
    ApiError, ApiJson, ApiPath, ApiQuery, ApiState, QueryParams, detached::DetachedChange, ok,
    openapi::ApiErrors,
};
use axum::{
    body::Bytes,
    extract::{FromRequest, FromRequestParts, Request, State},
    http::{HeaderMap, StatusCode, header, request::Parts},
    response::IntoResponse,
};
use piqueld_core::ApiErrorCode;
use piqueld_core::{
    ApplicationId, EnvironmentId,
    api::{
        Envelope, EnvironmentAccess, MAX_SECRET_VALUE_BYTES, SecretAccess, SecretAccessChange,
        SecretMetadata, StoredSecret,
    },
};
use serde::Deserialize;

/// `OpenAPI` representation of an opaque octet-stream upload.
struct SecretValue;
impl utoipa::ToSchema for SecretValue {}

impl utoipa::PartialSchema for SecretValue {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        use utoipa::openapi::schema::{KnownFormat, ObjectBuilder, SchemaFormat, Type};
        ObjectBuilder::new()
            .schema_type(Type::String)
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary)))
            .into()
    }
}

/// Lists an environment's generated secrets.
///
/// Returns metadata only; secret values are write-only and never returned.
#[utoipa::path(get,path="/api/v1/environments/{id}/secrets",operation_id="environmentSecrets",params(("id"=String,Path)),responses((status=200,description="Secret metadata",body=Envelope<Vec<SecretMetadata>>),ApiErrors<404, 503>))]
pub(super) async fn list(
    State(state): State<ApiState>,
    ApiPath(id): ApiPath<EnvironmentId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.secrets(&id).await?))
}

/// The mandatory non-negative `X-Expected-Generation` header of a secret
/// change, which must occur once; `0` means the secret must not exist yet.
/// Unless it occurs once as a non-negative integer, the request fails with
/// 400 `secret_generation_required`.
pub(super) struct ExpectedGeneration(i64);

impl ExpectedGeneration {
    /// Reads the header from `headers`.
    fn read(headers: &HeaderMap) -> Result<Self, ApiError> {
        let required = |message| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                ApiErrorCode::SecretGenerationRequired,
                message,
            )
        };
        single_header(headers, "x-expected-generation", || {
            required("Supply X-Expected-Generation once")
        })?
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .filter(|v| *v >= 0)
        .map(Self)
        .ok_or_else(|| required("Supply X-Expected-Generation (0 creates a new secret)"))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for ExpectedGeneration {
    type Rejection = ApiError;

    fn from_request_parts(
        parts: &mut Parts,
        _: &S,
    ) -> impl Future<Output = Result<Self, ApiError>> + Send {
        std::future::ready(Self::read(&parts.headers))
    }
}

/// Deletes a generated secret, so a later deployment generates a new value.
///
/// Fails with 409 while the configuration or a deployment still references it.
/// If cleanup is interrupted, retrying the deletion finishes it.
#[utoipa::path(delete,path="/api/v1/environments/{id}/secrets/{name}",operation_id="deleteEnvironmentSecret",params(("id"=String,Path),("name"=String,Path),("X-Expected-Generation"=i64,Header)),responses((status=200,description="Secret deleted",body=Envelope<bool>),ApiErrors<400, 404, 409, 500, 503>))]
pub(super) async fn delete(
    State(state): State<ApiState>,
    axum::Extension(identity): axum::Extension<crate::auth::Identity>,
    audited: Audited,
    ApiPath((id, name)): ApiPath<(EnvironmentId, String)>,
    ExpectedGeneration(generation): ExpectedGeneration,
) -> Result<impl IntoResponse, ApiError> {
    let change = |state: ApiState| async move {
        state
            .delete_secret(audited.author(&identity), &id, &name, generation)
            .await
    };
    DetachedChange::Secret.run(state, change).await?;
    Ok(ok(true))
}

/// Generates a new version of a generated secret from its declaration.
///
/// `X-Expected-Generation` must be the current generation; a mismatch fails
/// with 409. Rotates the value, or replaces one discarded by key recovery.
/// Running services keep their version until the next deployment. The
/// response carries metadata only.
#[utoipa::path(post,path="/api/v1/environments/{id}/secrets/{name}/regenerate",operation_id="regenerateEnvironmentSecret",params(("id"=String,Path),("name"=String,Path),("X-Expected-Generation"=i64,Header)),responses((status=200,description="Updated metadata; no secret value",body=Envelope<SecretMetadata>),ApiErrors<400, 404, 409, 503>))]
pub(super) async fn regenerate(
    State(state): State<ApiState>,
    axum::Extension(identity): axum::Extension<crate::auth::Identity>,
    audited: Audited,
    ApiPath((id, name)): ApiPath<(EnvironmentId, String)>,
    ExpectedGeneration(generation): ExpectedGeneration,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state
        .regenerate_secret(audited.author(&identity), &id, &name, generation)
        .await?))
}

/// Lists an application's stored secrets and who may mount them.
///
/// Returns metadata only; secret values are write-only and never returned.
#[utoipa::path(get,path="/api/v1/applications/{id}/secrets",operation_id="applicationSecrets",params(("id"=String,Path)),responses((status=200,description="Stored secret metadata and access",body=Envelope<Vec<StoredSecret>>),ApiErrors<404, 503>))]
pub(super) async fn list_stored(
    State(state): State<ApiState>,
    ApiPath(id): ApiPath<ApplicationId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.stored_secrets(&id).await?))
}

/// Access list supplied with a secret value, and the access the caller
/// read, which the secret must still have; see `put_stored`.
#[derive(Default, Deserialize, utoipa::IntoParams)]
#[serde(default, deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub(super) struct AccessQuery {
    /// The environments that may mount the secret: `all`, or comma-separated
    /// environment IDs (empty for none). Supplying it replaces the access list.
    environments: Option<String>,
    /// Whether previews may mount the secret; only with `environments`, and
    /// `false` when omitted.
    previews: Option<bool>,
    /// The access list the caller read, in the form of `environments`: the
    /// upload fails with 409 `secret_access_conflict` once the secret's
    /// access is no longer this, so a concurrent access change isn't lost.
    expected_environments: Option<String>,
    /// Whether previews could mount the secret when the caller read it; only
    /// with `expected_environments`, and `false` when omitted.
    expected_previews: Option<bool>,
}

impl QueryParams for AccessQuery {
    const INVALID_CODE: ApiErrorCode = ApiErrorCode::QueryInvalid;
    const INVALID_MESSAGE: &'static str = "environments and expected_environments must be all or environment IDs; previews and expected_previews must be true or false";
}

impl AccessQuery {
    /// The access list the query sets, if any, and the one it expects the
    /// secret to have, if any.
    fn into_parts(self) -> Result<(Option<SecretAccess>, Option<SecretAccess>), ApiError> {
        let access = Self::access(
            self.environments,
            self.previews,
            "previews requires environments; use the access endpoint to change previews alone",
        )?;
        let expected = Self::access(
            self.expected_environments,
            self.expected_previews,
            "expected_previews requires expected_environments",
        )?;
        Ok((access, expected))
    }

    /// One access list from its two parameters. `previews` alone is refused
    /// with `alone`, so it cannot silently stand for every environment.
    fn access(
        environments: Option<String>,
        previews: Option<bool>,
        alone: &'static str,
    ) -> Result<Option<SecretAccess>, ApiError> {
        let Some(environments) = environments else {
            return match previews {
                None => Ok(None),
                Some(_) => Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    ApiErrorCode::QueryInvalid,
                    alone,
                )),
            };
        };
        Ok(Some(SecretAccess {
            environments: EnvironmentAccess::from_query(&environments)?,
            previews: previews.unwrap_or_default(),
        }))
    }
}

/// Creates or replaces a value in an application's secret store.
///
/// The body is the raw value (`application/octet-stream`, 1–512000 bytes);
/// another content type fails with 415 and a body over the request limit with
/// 413. `X-Expected-Generation` must be 0 to create a secret, or its current
/// generation to replace it (409 otherwise). Running services keep their value
/// until the next deployment. `environments` (`all`, or IDs) with `previews`
/// replaces the access list; a new secret otherwise allows every environment and
/// no previews. `expected_environments` and `expected_previews` fail with 409
/// `secret_access_conflict` once someone changed the access. Names a manifest
/// generates fail with 422. The response carries metadata only.
#[utoipa::path(put,path="/api/v1/applications/{id}/secrets/{name}",operation_id="putApplicationSecret",params(("id"=String,Path),("name"=String,Path),("X-Expected-Generation"=i64,Header),AccessQuery),request_body(content=inline(SecretValue),content_type="application/octet-stream"),responses((status=200,description="Updated metadata; no secret value",body=Envelope<StoredSecret>),ApiErrors<400, 404, 409, 413, 415, 422, 503>))]
pub(super) async fn put_stored(
    State(state): State<ApiState>,
    axum::Extension(identity): axum::Extension<crate::auth::Identity>,
    audited: Audited,
    ApiPath((id, name)): ApiPath<(ApplicationId, String)>,
    ApiQuery(query): ApiQuery<AccessQuery>,
    ExpectedGeneration(generation): ExpectedGeneration,
    request: Request,
) -> Result<impl IntoResponse, ApiError> {
    let (access, expected_access) = query.into_parts()?;
    if request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|v| v != "application/octet-stream")
    {
        return Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ApiErrorCode::SecretContentType,
            "Secret values use application/octet-stream",
        ));
    }
    let body = Bytes::from_request(request, &state).await.map_err(|e| {
        body_timeout(&e).unwrap_or_else(|| {
            ApiError::new(
                e.status(),
                ApiErrorCode::SecretBodyInvalid,
                "Secret body could not be read within the request limit",
            )
        })
    })?;
    if body.is_empty() || body.len() > MAX_SECRET_VALUE_BYTES {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            ApiErrorCode::SecretValueInvalid,
            format!("Secret values must contain 1–{MAX_SECRET_VALUE_BYTES} bytes"),
        ));
    }
    Ok(ok(state
        .put_stored_secret(
            audited.author(&identity),
            &id,
            &name,
            piqueld_store::SecretPrecondition {
                generation,
                access: expected_access.as_ref(),
            },
            body.to_vec(),
            access.as_ref(),
        )
        .await?))
}

/// Replaces which environments, and whether previews, may mount a stored secret.
///
/// Environments are listed by ID and must belong to the application. A
/// narrower list fails later deployments that mount the secret with
/// `secret_access_denied`; running deployments keep their pinned versions.
/// Fails with 409 `secret_deleting` while the secret is being deleted, and
/// with 409 `secret_access_conflict` when `expected` is given and no longer
/// the secret's access.
#[utoipa::path(put,path="/api/v1/applications/{id}/secrets/{name}/access",operation_id="setSecretAccess",params(("id"=String,Path),("name"=String,Path)),request_body=SecretAccessChange,responses((status=200,description="Updated metadata; no secret value",body=Envelope<StoredSecret>),ApiErrors<400, 404, 409, 415, 503>))]
pub(super) async fn set_access(
    State(state): State<ApiState>,
    axum::Extension(identity): axum::Extension<crate::auth::Identity>,
    audited: Audited,
    ApiPath((id, name)): ApiPath<(ApplicationId, String)>,
    ApiJson(change): ApiJson<SecretAccessChange>,
) -> Result<impl IntoResponse, ApiError> {
    let (access, expected) = change.into_parts();
    Ok(ok(state
        .set_secret_access(
            audited.author(&identity),
            &id,
            &name,
            &access,
            expected.as_ref(),
        )
        .await?))
}

/// Deletes a stored secret and every environment's Docker secrets for it.
///
/// Fails with 409 while any environment's configuration or deployment still
/// references it. If cleanup is interrupted, retrying the deletion finishes it.
#[utoipa::path(delete,path="/api/v1/applications/{id}/secrets/{name}",operation_id="deleteApplicationSecret",params(("id"=String,Path),("name"=String,Path),("X-Expected-Generation"=i64,Header)),responses((status=200,description="Secret deleted",body=Envelope<bool>),ApiErrors<400, 404, 409, 500, 503>))]
pub(super) async fn delete_stored(
    State(state): State<ApiState>,
    axum::Extension(identity): axum::Extension<crate::auth::Identity>,
    audited: Audited,
    ApiPath((id, name)): ApiPath<(ApplicationId, String)>,
    ExpectedGeneration(generation): ExpectedGeneration,
) -> Result<impl IntoResponse, ApiError> {
    let change = |state: ApiState| async move {
        state
            .delete_stored_secret(audited.author(&identity), &id, &name, generation)
            .await
    };
    DetachedChange::Secret.run(state, change).await?;
    Ok(ok(true))
}

/// Recovers from a lost secret master key. Running services and route mode stay unchanged.
///
/// Discards stored and generated secrets, stored notification destinations, saved SSH
/// repositories and their private keys, stored DNS providers and Cloudflare Tunnel credentials.
/// Deletes the saved telemetry collector if it has encrypted headers. Keeps pending deliveries to
/// configured destinations. Disconnects the saved GitHub App and stored Tailscale Services OAuth
/// client. Returns 409 for a usable key or a missing key with nothing encrypted. Discards nothing
/// if the key file can't be read (503 `secret_storage_unavailable`) or a stored secret can't (503
/// `storage_unavailable` or 500 `stored_state_corrupt`). Moves aside even an unused wrong-length
/// key. The next write creates a key.
/// Requires a passkey sign-in within 2 minutes for accounts. API tokens cannot recover the key.
#[utoipa::path(post,path="/api/v1/system/secrets/recover-key",operation_id="recoverSecretKey",
    responses((status=200,description="Values discarded; the next value write generates a new key",body=Envelope<piqueld_core::api::SecretKeyRecovery>),
    (status=403,response=inline(super::openapi::ReauthenticationResponse)),ApiErrors<409, 500, 503>))]
pub(super) async fn recover_key(
    State(state): State<ApiState>,
    axum::Extension(identity): axum::Extension<crate::auth::Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    let change =
        |state: ApiState| async move { state.recover_secret_key(audited.author(&identity)).await };
    Ok(ok(DetachedChange::SecretKey.run(state, change).await?))
}
