//! Alerts on the phone of the caller's own session, through the push relay.
use super::access::Audited;
use super::{ApiError, ApiJson, ApiState, openapi::ApiErrors};
use crate::auth::Identity;
use axum::{Extension, Json, extract::State};
use piqueld_core::push::{AllowPhoneAlerts, PhoneAlerts};
use utoipa_axum::router::OpenApiRouter;

/// Registers the endpoints. Every account may use them on its own session.
pub(super) fn router() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(authenticated!(
            phone_alerts,
            allow_phone_alerts,
            stop_phone_alerts
        ))
        .routes(authenticated!(test_phone_alerts))
}

/// Gets whether the caller's session alerts its phone.
///
/// A session gets no alerts until its app asks with `allowPhoneAlerts`.
/// `available` tells whether it may: only while the installation is
/// registered with a push relay. Refused for the host operator, which has no
/// session, with 400 `authentication_invalid`, and for limited credentials,
/// such as API tokens, with 403 `credential_scoped`.
#[utoipa::path(get,path="/api/v1/auth/phone-alerts",operation_id="phoneAlerts",responses((status=200,body=PhoneAlerts),ApiErrors<400, 403>))]
pub(super) async fn phone_alerts(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<Json<PhoneAlerts>, ApiError> {
    Ok(Json(state.phone_alerts(identity.caller()?).await?))
}
/// Alerts the phone of the caller's session.
///
/// The phone is alerted when a build, deployment, service or the daemon
/// fails, and when it recovers, within what the account may read then:
/// applications it holds `events:read` on, previews left out, and the daemon
/// with `system:read`. An alert names only its kind and the returned
/// `profile`. Send the request again to replace a changed `token`: the
/// `profile` stays. Ending the session ends its alerts. Refused like
/// `phoneAlerts`, and with 409 while the installation isn't registered.
#[utoipa::path(put,path="/api/v1/auth/phone-alerts",operation_id="allowPhoneAlerts",request_body=AllowPhoneAlerts,responses((status=200,body=PhoneAlerts),ApiErrors<400, 403, 409, 415, 502>))]
pub(super) async fn allow_phone_alerts(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(phone): ApiJson<AllowPhoneAlerts>,
) -> Result<Json<PhoneAlerts>, ApiError> {
    let author = audited.caller(&identity)?;
    Ok(Json(state.allow_phone_alerts(author, phone).await?))
}
/// Stops alerting the phone of the caller's session.
///
/// Takes effect at once. The relay drops the phone's token then too, or
/// within an hour of being reachable again. Refused like `phoneAlerts`.
#[utoipa::path(delete,path="/api/v1/auth/phone-alerts",operation_id="stopPhoneAlerts",responses((status=200,body=PhoneAlerts),ApiErrors<400, 403>))]
pub(super) async fn stop_phone_alerts(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<Json<PhoneAlerts>, ApiError> {
    let author = audited.caller(&identity)?;
    Ok(Json(state.stop_phone_alerts(author).await?))
}
/// Sends a test alert to the phone of the caller's session.
///
/// Returns once the push provider accepted it. `profile` is absent from the
/// answer when the provider no longer knows the phone, which ends its alerts.
/// Refused like `phoneAlerts`, with 409 while the session gets no alerts, and
/// with 502 when the relay can't be reached or can't deliver.
#[utoipa::path(post,path="/api/v1/auth/phone-alerts/test",operation_id="testPhoneAlerts",responses((status=200,body=PhoneAlerts),ApiErrors<400, 403, 409, 502>))]
pub(super) async fn test_phone_alerts(
    State(state): State<ApiState>,
    Extension(identity): Extension<Identity>,
) -> Result<Json<PhoneAlerts>, ApiError> {
    Ok(Json(state.test_phone_alerts(identity.caller()?).await?))
}
