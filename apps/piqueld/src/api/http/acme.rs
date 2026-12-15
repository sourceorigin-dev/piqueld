//! The ACME account piqueld orders DNS-01 certificates with: its certificate
//! authority's directory and its contact email.
use super::access::Audited;
use super::{ApiError, ApiJson, ApiState, detached, ok, openapi::ApiErrors};
use crate::api::ApplicationError;
use crate::auth::Identity;
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{AcmeAccount, AcmeSettings, Envelope};

/// Reports the ACME account in effect: the certificate authority's
/// directory, the contact email, where each comes from, and how many DNS-01
/// certificates piqueld holds and how many fail. `configured` means the
/// configuration file sets the field, so the API can't change it. Needs
/// `system:read` or `settings:manage`.
#[utoipa::path(get,path="/api/v1/system/acme",operation_id="acmeAccount",responses((status=200,body=Envelope<AcmeAccount>),ApiErrors<403>))]
pub(super) async fn status(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    identity
        .grants
        .require_global_or_read(GlobalPermission::SettingsManage)?;
    Ok(ok(state.acme().await?))
}

/// Saves the ACME account settings. When they change the account in effect,
/// piqueld first opens it with the certificate authority: it loads the
/// account it registered with that directory and updates its email, or
/// registers a new one, accepting the authority's terms of service. Nothing
/// is saved unless that succeeds. Issued certificates stay, and renew with
/// the new account when due.
///
/// Fails with 400 `acme_settings_invalid` for a directory that isn't HTTPS or
/// an invalid email, 409 `integration_pinned` when it changes a field the
/// configuration file sets, and 422 `acme_check_failed` when the
/// certificate authority refuses the account or can't be reached.
#[utoipa::path(put,path="/api/v1/system/acme",operation_id="setAcmeAccount",request_body=AcmeSettings,responses((status=200,body=Envelope<AcmeAccount>),ApiErrors<400, 409, 415, 422>))]
pub(super) async fn set(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(request): ApiJson<AcmeSettings>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        state
            .set_acme(audited.author(&identity), Some(request))
            .await
    };
    Ok(ok(detached(change, ApplicationError::AcmeChange).await?))
}

/// Forgets the saved ACME account settings, so the configuration file's
/// and the defaults apply: Let's Encrypt, without an email. When that
/// changes the account in effect, piqueld opens it first, as saving does.
///
/// Fails with 422 `acme_check_failed` when the certificate authority refuses
/// the account or can't be reached.
#[utoipa::path(delete,path="/api/v1/system/acme",operation_id="resetAcmeAccount",responses((status=200,body=Envelope<AcmeAccount>),ApiErrors<422>))]
pub(super) async fn reset(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move { state.set_acme(audited.author(&identity), None).await };
    Ok(ok(detached(change, ApplicationError::AcmeChange).await?))
}
