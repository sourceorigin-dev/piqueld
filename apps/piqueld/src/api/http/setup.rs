//! First-run onboarding endpoints: exchanging the setup link for a short-lived
//! setup session, configuring Tailscale and DNS providers, and choosing the
//! dashboard's address before creating the first account.
use super::access::Audited;
use super::auth::{SignInRule, set_cookie, sign_in_route};
use super::{ApiError, ApiJson, ApiPath, ApiState, detached, ok, openapi::ApiErrors};
use crate::api::{Actor, ApplicationError};
use crate::auth::{Auth, AuthCookie, Identity, SETUP_SESSION_LIFETIME};
use axum::{Extension, extract::State, response::IntoResponse};
use piqueld_core::api::{
    DnsProviderAccount, DnsProviderName, DnsProviderRequest, Envelope, SetupAddressRequest,
    SetupAddressResult, SetupAdvance, SetupPlan, SetupPlanRequest, SetupRouteChange, SetupRoutes,
    SetupSessionRequest, SetupStatus, TailnetNodeRequest, TailnetStatus,
};
use piqueld_store::Author;
use utoipa_axum::router::OpenApiRouter;

/// Registers the first-run onboarding endpoints on `router`.
pub(super) fn mount(router: OpenApiRouter<ApiState>) -> OpenApiRouter<ApiState> {
    use SignInRule::{Ceremony, Throttled};
    router
        .routes(SignInRule::declare(
            [Throttled, Ceremony],
            sign_in_route(public!(start_session)),
        ))
        .routes(setup!(status))
        .routes(setup!(connect_tailnet, disconnect_tailnet))
        .routes(setup!(put_dns_provider, delete_dns_provider))
        .routes(setup!(super::tunnel::setup_accounts))
        .routes(setup!(super::tunnel::setup_change))
        .routes(setup!(set_routes))
        .routes(setup!(set_address))
        .routes(setup!(plan))
        .routes(setup!(advance))
}

/// Starts a short-lived browser setup session from the `piquelctl setup` secret.
///
/// Public, throttled, and bound to this origin. Sets an `HttpOnly` setup cookie
/// valid only for `/api/v1/setup/*` and first-account registration, ending
/// automatically once the first account exists. Returns 401 for an unknown
/// secret and 409 `setup_completed` once an account exists.
#[utoipa::path(post,path="/api/v1/setup/session",operation_id="setupStartSession",request_body=SetupSessionRequest,responses((status=200,body=Envelope<SetupStatus>),ApiErrors<401, 409, 415, 429>))]
pub(super) async fn start_session(
    State(state): State<ApiState>,
    Extension(auth): Extension<Auth>,
    ApiJson(request): ApiJson<SetupSessionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let token = auth.start_setup_session(&request.secret).await?;
    let status = state.setup_status().await?;
    let mut response = ok(status);
    set_cookie(&mut response, &auth, AuthCookie::Session, None, 0);
    set_cookie(
        &mut response,
        &auth,
        AuthCookie::Setup,
        Some(&token),
        SETUP_SESSION_LIFETIME,
    );
    Ok(response)
}

/// Gets the current onboarding state: dashboard address, whether it is pinned,
/// tailnet node status (including login URL while waiting), and DNS
/// providers.
#[utoipa::path(get,path="/api/v1/setup",operation_id="setupStatus",responses((status=200,body=Envelope<SetupStatus>),ApiErrors<401, 409>))]
pub(super) async fn status(State(state): State<ApiState>) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.setup_status().await?))
}

/// Connects or renames piqueld's tailnet node during onboarding.
#[utoipa::path(put,path="/api/v1/setup/tailnet",operation_id="setupConnectTailnet",request_body=TailnetNodeRequest,responses((status=200,body=Envelope<TailnetStatus>),ApiErrors<400, 401, 409, 415, 503>))]
pub(super) async fn connect_tailnet(
    State(state): State<ApiState>,
    identity: Option<Extension<Identity>>,
    audited: Audited,
    ApiJson(request): ApiJson<TailnetNodeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        let author = setup_author(&audited, identity.as_ref().map(|Extension(id)| id));
        state.connect_tailnet(author, request).await
    };
    Ok(ok(detached(change, ApplicationError::SetupChange).await?))
}

/// Disconnects piqueld's tailnet node during onboarding.
#[utoipa::path(delete,path="/api/v1/setup/tailnet",operation_id="setupDisconnectTailnet",responses((status=200,body=Envelope<TailnetStatus>),ApiErrors<401, 404, 409, 503>))]
pub(super) async fn disconnect_tailnet(
    State(state): State<ApiState>,
    identity: Option<Extension<Identity>>,
    audited: Audited,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        let author = setup_author(&audited, identity.as_ref().map(|Extension(id)| id));
        state.disconnect_tailnet(author).await
    };
    Ok(ok(detached(change, ApplicationError::SetupChange).await?))
}

/// Creates or changes a stored DNS provider account during onboarding.
#[utoipa::path(put,path="/api/v1/setup/dns/providers/{name}",operation_id="setupPutDnsProvider",params(("name"=String,Path)),request_body=DnsProviderRequest,responses((status=200,body=Envelope<DnsProviderAccount>),ApiErrors<400, 401, 409, 415, 422, 503>))]
pub(super) async fn put_dns_provider(
    State(state): State<ApiState>,
    identity: Option<Extension<Identity>>,
    audited: Audited,
    ApiPath(name): ApiPath<DnsProviderName>,
    ApiJson(request): ApiJson<DnsProviderRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        let author = setup_author(&audited, identity.as_ref().map(|Extension(id)| id));
        state.put_dns_provider(author, &name, request).await
    };
    Ok(ok(detached(change, ApplicationError::SetupChange).await?))
}

/// Deletes a stored DNS provider account during onboarding.
#[utoipa::path(delete,path="/api/v1/setup/dns/providers/{name}",operation_id="setupDeleteDnsProvider",params(("name"=String,Path)),responses((status=200,body=Envelope<bool>),ApiErrors<400, 401, 404, 409, 503>))]
pub(super) async fn delete_dns_provider(
    State(state): State<ApiState>,
    identity: Option<Extension<Identity>>,
    audited: Audited,
    ApiPath(name): ApiPath<DnsProviderName>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        let author = setup_author(&audited, identity.as_ref().map(|Extension(id)| id));
        state.delete_dns_provider(author, &name).await
    };
    detached(change, ApplicationError::SetupChange).await?;
    Ok(ok(true))
}

/// Changes the gateway or apps node before the first account exists.
/// The chosen public mode must match the selected connector or host ports.
#[utoipa::path(put,path="/api/v1/setup/routes",operation_id="setupSetRoutes",request_body=SetupRouteChange,responses((status=200,body=Envelope<SetupRoutes>),ApiErrors<400, 401, 409, 415, 503>))]
pub(super) async fn set_routes(
    State(state): State<ApiState>,
    identity: Option<Extension<Identity>>,
    audited: Audited,
    ApiJson(change): ApiJson<SetupRouteChange>,
) -> Result<impl IntoResponse, ApiError> {
    let change = async move {
        let author = setup_author(&audited, identity.as_ref().map(|Extension(id)| id));
        state.set_setup_routes(author, change).await
    };
    Ok(ok(detached(change, ApplicationError::SetupChange).await?))
}

/// Chooses the dashboard's address, and the MCP hostname, during onboarding.
///
/// Stores the new dashboard origin, its optional private hostname and
/// the MCP hostname when either address changes.
/// A custom domain needs a running apps node and a matching DNS zone.
/// The daemon rotates the onboarding link for the dashboard's origin,
/// returns that link and triggers a graceful
/// restart so the daemon comes back serving them. Returns 409
/// `hostname_conflict` for an MCP hostname another of the installation's
/// hostnames uses, or an address an application route overlaps.
#[utoipa::path(post,path="/api/v1/setup/address",operation_id="setupSetAddress",request_body=SetupAddressRequest,responses((status=200,body=Envelope<SetupAddressResult>),ApiErrors<400, 401, 409, 415, 503>))]
pub(super) async fn set_address(
    State(state): State<ApiState>,
    Extension(auth): Extension<Auth>,
    identity: Option<Extension<Identity>>,
    audited: Audited,
    ApiJson(request): ApiJson<SetupAddressRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let auth_for_change = auth.clone();
    let change = async move {
        let author = setup_author(&audited, identity.as_ref().map(|Extension(id)| id));
        state
            .apply_setup_address(
                author,
                &auth_for_change,
                request.address,
                request.mcp_hostname,
            )
            .await
    };
    let result = detached(change, ApplicationError::SetupChange).await?;
    let restart = result.restart;
    let mut response = ok(result);
    if restart {
        set_cookie(&mut response, &auth, AuthCookie::Setup, None, 0);
    }
    Ok(response)
}

/// Gets the steps that remain to reach a dashboard address: its goal, or
/// the one inferred from where the dashboard is.
///
/// piqueld derives each step from its effective state, so the plan picks up
/// where any earlier progress, or the configuration file, left it. A step
/// the configuration file blocks says which setting to change.
#[utoipa::path(post,path="/api/v1/setup/plan",operation_id="setupPlan",request_body=SetupPlanRequest,responses((status=200,body=Envelope<SetupPlan>),ApiErrors<400, 401, 409, 415>))]
pub(super) async fn plan(
    State(state): State<ApiState>,
    ApiJson(request): ApiJson<SetupPlanRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(ok(state.setup_plan(request.goal).await?))
}

/// Takes the plan's next step toward a dashboard address when setup can take
/// it itself: connecting a dedicated tailnet node, turning private routes on,
/// or moving the dashboard, which rotates the setup link and restarts
/// piqueld. Never turns public traffic on.
///
/// Returns the step taken, if any, and the steps afterwards. When it moved
/// the dashboard, whatever step the caller expected, `address` carries the
/// rotated onboarding link, which replaces the caller's setup session.
/// Calling it again retries a tailnet node that failed.
#[utoipa::path(post,path="/api/v1/setup/advance",operation_id="setupAdvance",request_body=SetupPlanRequest,responses((status=200,body=Envelope<SetupAdvance>),ApiErrors<400, 401, 409, 415, 503>))]
pub(super) async fn advance(
    State(state): State<ApiState>,
    Extension(auth): Extension<Auth>,
    identity: Option<Extension<Identity>>,
    audited: Audited,
    ApiJson(request): ApiJson<SetupPlanRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let auth_for_change = auth.clone();
    let change = async move {
        let author = setup_author(&audited, identity.as_ref().map(|Extension(id)| id));
        state
            .advance_setup(author, &auth_for_change, request.goal)
            .await
    };
    let result = detached(change, ApplicationError::SetupChange).await?;
    let restart = result
        .address
        .as_ref()
        .is_some_and(|address| address.restart);
    let mut response = ok(result);
    if restart {
        set_cookie(&mut response, &auth, AuthCookie::Setup, None, 0);
    }
    Ok(response)
}

/// Author for an onboarding change: the host operator over the Unix socket, or
/// [`Actor::Setup`] for a browser setup session.
pub(super) fn setup_author<'a>(audited: &'a Audited, identity: Option<&'a Identity>) -> Author<'a> {
    Author {
        actor: identity.map_or(Actor::Setup, Identity::actor),
        request: audited.request(),
    }
}
