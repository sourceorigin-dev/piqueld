//! Per-route access requirements and their enforcement.
//!
//! Every API route is registered through `public!`, `setup!`,
//! `authenticated!`, `granted!` or `granted_or_read!`, which record the
//! requirement on its `OpenAPI` operation as `x-piqueld-access`. Building the
//! router fails for any operation without one.
//! [`enforce`] checks every API request against that table after authentication.
//!
//! Application permissions are checked on the application a route names, or
//! owning the environment, preview or build it names (callers who cannot read it
//! get 404). Elsewhere they require the permission on some application, and
//! handlers narrow results to the applications the caller may see.
use super::{ApiError, ApiState, mcp::McpTool, ui};
use crate::auth::{AuthError, Identity};
use axum::{
    extract::{
        ConnectInfo, FromRequestParts, MatchedPath, RawPathParams, Request, State,
        rejection::RawPathParamsRejection,
    },
    http::{Method, StatusCode, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use piqueld_core::ApiErrorCode;
use piqueld_core::audit::AuditOutcome;
use piqueld_core::auth::Principal;
use piqueld_core::tailnet::TailnetPeer;
use piqueld_core::{
    ApplicationId, EnvironmentId,
    access::{AppPermission, Denied, GlobalPermission, Grants, Permission, Reauthenticate, Target},
};
use piqueld_store::{AuditOrigin, AuditRequest, Author, EnvironmentOwner, Recorded};
use serde_json::json;
use std::{collections::HashMap, net::SocketAddr, sync::Arc};
use tower_http::request_id::RequestId;
use utoipa::openapi::{OpenApi, PathItem, path::Operation};
use utoipa_axum::router::UtoipaMethodRouter;

/// `OpenAPI` operation extension naming the route's requirement.
const EXTENSION: &str = "x-piqueld-access";
/// What the `{id}` path parameter of a route names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PathOwner {
    /// An application.
    Application,
    /// An environment or preview, checked on its application.
    Environment,
    /// A build, checked on its environment's application.
    Build,
}

impl PathOwner {
    /// Route prefixes whose `{id}` path parameter names an owner.
    const ROUTES: [(&str, Self); 4] = [
        ("/api/v1/applications/{id}", Self::Application),
        ("/api/v1/environments/{id}", Self::Environment),
        ("/api/v1/previews/{id}", Self::Environment),
        ("/api/v1/builds/{id}", Self::Build),
    ];

    /// The owner a matched route names, with its `{id}`, if any.
    pub(super) fn find(
        matched: Option<&MatchedPath>,
        params: Result<RawPathParams, RawPathParamsRejection>,
    ) -> Option<(Self, String)> {
        let path = matched?.as_str();
        let (_, owner) = Self::ROUTES
            .iter()
            .find(|(prefix, _)| path.starts_with(prefix))?;
        let params = params.ok()?;
        let id = params.iter().find(|(name, _)| *name == "id")?.1.to_owned();
        Some((*owner, id))
    }

    /// The application `id` names, and whether it names a preview, if it
    /// exists. Malformed IDs name none.
    async fn owner(self, state: &ApiState, id: &str) -> Result<Option<EnvironmentOwner>, ApiError> {
        Ok(match self {
            Self::Application => {
                ApplicationId::parse(id)
                    .ok()
                    .map(|application| EnvironmentOwner {
                        application,
                        preview: false,
                    })
            }
            Self::Environment => match EnvironmentId::parse(id) {
                Ok(id) => state.environment_owner(&id).await?,
                Err(_) => None,
            },
            Self::Build => match id.parse() {
                Ok(id) => state.build_owner(id).await?,
                Err(_) => None,
            },
        })
    }
}

/// Who may call a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Access {
    /// Anyone, without credentials.
    Public,
    /// Only a first-run setup session or the host operator over the Unix
    /// socket, and only before the first account exists.
    Setup,
    /// Any signed-in caller; the handler decides what it may see or change.
    Authenticated,
    /// Callers holding this permission.
    Granted(Permission),
    /// Callers holding this permission or `system:read`.
    GrantedOrRead(GlobalPermission),
}

impl Access {
    /// What follows the permission in [`Self::GrantedOrRead`]'s wire value.
    const OR_READ: &str = "|system:read";

    /// Wire value of the `x-piqueld-access` extension, such as `setup`,
    /// `apps:read` or `settings:manage|system:read`.
    fn wire(self) -> String {
        match self {
            Self::Public => "public".to_owned(),
            Self::Setup => "setup".to_owned(),
            Self::Authenticated => "authenticated".to_owned(),
            Self::Granted(permission) => permission.as_str().to_owned(),
            Self::GrantedOrRead(permission) => {
                format!("{}{}", permission.as_str(), Self::OR_READ)
            }
        }
    }

    /// Parses an `x-piqueld-access` value.
    pub(super) fn parse(value: &str) -> Option<Self> {
        match value {
            "public" => Some(Self::Public),
            "setup" => Some(Self::Setup),
            "authenticated" => Some(Self::Authenticated),
            granted => match granted.strip_suffix(Self::OR_READ) {
                Some(permission) => GlobalPermission::parse(permission).map(Self::GrantedOrRead),
                None => Permission::parse(granted).map(Self::Granted),
            },
        }
    }

    /// Records this requirement on every operation of a route set. Public
    /// operations also drop the document's default security requirement.
    pub(super) fn declare<S>(
        self,
        (schemas, mut paths, router): UtoipaMethodRouter<S>,
    ) -> UtoipaMethodRouter<S> {
        for item in paths.paths.values_mut() {
            for (_, operation) in operations_mut(item) {
                operation
                    .extensions
                    .get_or_insert_default()
                    .insert(EXTENSION.into(), self.wire().into());
                if self == Self::Public {
                    operation.security = Some(Vec::new());
                }
            }
        }
        (schemas, paths, router)
    }
}

/// Registers routes callable without credentials.
macro_rules! public {
    ($($handler:path),+ $(,)?) => {
        $crate::api::http::access::Access::Public.declare(utoipa_axum::routes!($($handler),+))
    };
}

/// Registers first-run onboarding routes callable only with a live setup
/// session or by the host operator over the Unix socket before the first
/// account exists.
macro_rules! setup {
    ($($handler:path),+ $(,)?) => {
        $crate::api::http::access::Access::Setup.declare(utoipa_axum::routes!($($handler),+))
    };
}

/// Registers routes callable by any signed-in caller; handlers authorize
/// what the caller may see or change.
macro_rules! authenticated {
    ($($handler:path),+ $(,)?) => {
        $crate::api::http::access::Access::Authenticated.declare(utoipa_axum::routes!($($handler),+))
    };
}

/// Registers routes requiring a permission, e.g.
/// `granted!(App(Deploy) => deployments::deploy)`.
macro_rules! granted {
    ($kind:ident($permission:ident) => $($handler:path),+ $(,)?) => {
        $crate::api::http::access::Access::Granted(piqueld_core::access::Permission::$kind(
            granted!(@permission $kind $permission),
        ))
        .declare(utoipa_axum::routes!($($handler),+))
    };
    (@permission App $permission:ident) => { piqueld_core::access::AppPermission::$permission };
    (@permission Global $permission:ident) => { piqueld_core::access::GlobalPermission::$permission };
}

/// Registers routes requiring a global permission or `system:read`, e.g.
/// `granted_or_read!(SettingsManage => dns::providers)`.
macro_rules! granted_or_read {
    ($permission:ident => $($handler:path),+ $(,)?) => {
        $crate::api::http::access::Access::GrantedOrRead(
            piqueld_core::access::GlobalPermission::$permission,
        )
        .declare(utoipa_axum::routes!($($handler),+))
    };
}

/// The requirement of every documented operation, by path template and method.
pub(super) struct RouteAccess(HashMap<(String, Method), Access>);

impl RouteAccess {
    /// Indexes the requirement of every documented operation.
    ///
    /// # Panics
    /// Panics when an operation was registered without one of this module's
    /// macros, or names an unknown permission.
    #[expect(
        clippy::panic,
        reason = "A route without a declared requirement must never be served, so the router refuses to build."
    )]
    pub(super) fn build(document: &OpenApi) -> Arc<Self> {
        let mut routes = HashMap::new();
        for (path, item) in &document.paths.paths {
            for (method, operation) in operations(item) {
                let access = operation
                    .extensions
                    .as_ref()
                    .and_then(|extensions| extensions.get(EXTENSION))
                    .and_then(|value| value.as_str())
                    .and_then(Access::parse)
                    .unwrap_or_else(|| {
                        panic!("{method} {path} must be registered with one of the access macros, such as granted!")
                    });
                routes.insert((path.clone(), method), access);
            }
        }
        Arc::new(Self(routes))
    }

    /// The requirement for a request. `HEAD` follows `GET`; unknown routes and
    /// methods, which only produce 404 or 405, require a signed-in caller.
    fn get(&self, path: Option<&MatchedPath>, method: &Method) -> Access {
        let method = if method == Method::HEAD {
            Method::GET
        } else {
            method.clone()
        };
        path.and_then(|path| self.0.get(&(path.as_str().to_owned(), method)))
            .copied()
            .unwrap_or(Access::Authenticated)
    }
}

/// Authorization middleware for API paths, run after authentication.
///
/// 1. Public routes pass.
/// 2. Requests without an authenticated identity get 401.
/// 3. Permission routes check the caller's grants, on the path's application
///    when there is one.
pub(super) async fn enforce(
    State((routes, state)): State<(Arc<RouteAccess>, ApiState)>,
    matched: Option<MatchedPath>,
    params: Result<RawPathParams, RawPathParamsRejection>,
    request: Request,
    next: Next,
) -> Response {
    if !ui::is_api_path(request.uri().path()) {
        return next.run(request).await;
    }
    let access = routes.get(matched.as_ref(), request.method());
    let owner = PathOwner::find(matched.as_ref(), params);
    let identity = request.extensions().get::<Identity>().cloned();
    if let Some(identity) = &identity
        && let Err(refused) = super::oauth::Issuer::admits(identity, &request, &state)
    {
        return refused.into_response();
    }
    let setup_session = request
        .extensions()
        .get::<super::auth::SetupSession>()
        .is_some();
    match state
        .refusal(access, identity.as_ref(), setup_session, owner)
        .await
    {
        None => next.run(request).await,
        Some(response) => response,
    }
}

impl ApiState {
    /// Checks the route's requirement for `identity` (or a `setup_session`),
    /// returning the refusal response when it is not met.
    async fn refusal(
        &self,
        access: Access,
        identity: Option<&Identity>,
        setup_session: bool,
        owner: Option<(PathOwner, String)>,
    ) -> Option<Response> {
        if access == Access::Public {
            return None;
        }
        if access == Access::Setup {
            let operator = identity.and_then(Identity::socket_operator).is_some();
            if !setup_session && !operator {
                return Some(ApiError::from(AuthError::Unauthorized).into_response());
            }
            return match self.auth_initialized().await {
                Ok(false) => None,
                Ok(true) => Some(
                    ApiError::from(if operator {
                        AuthError::SetupCompleted
                    } else {
                        AuthError::Unauthorized
                    })
                    .into_response(),
                ),
                Err(error) => Some(ApiError::from(error).into_response()),
            };
        }
        let Some(identity) = identity else {
            return Some(ApiError::from(AuthError::Unauthorized).into_response());
        };
        let permission = match access {
            Access::Granted(permission) => permission,
            Access::GrantedOrRead(permission) => {
                return (identity.grants.require_global_or_read(permission))
                    .err()
                    .map(|denied| ApiError::from(denied).into_response());
            }
            Access::Public | Access::Setup | Access::Authenticated => return None,
        };
        let owner = match owner {
            Some((owner, id)) => match owner.owner(self, &id).await {
                Ok(owner) => Some(owner),
                Err(error) => return Some(error.into_response()),
            },
            None => None,
        };
        let target = owner
            .as_ref()
            .map(|owner| EnvironmentOwner::target(owner.as_ref()));
        identity
            .check(permission, target)
            .err()
            .map(|denied| ApiError::from(denied).into_response())
    }
}

/// Audit middleware for API paths, wrapping authentication so its refusals
/// are recorded too. Refusals, writes, and sensitive reads are recorded with
/// their outcome (see [`Audit`]); the caller's identity comes back on the
/// response from authentication.
pub(super) async fn audit(
    State((routes, state)): State<(Arc<RouteAccess>, ApiState)>,
    matched: Option<MatchedPath>,
    params: Result<RawPathParams, RawPathParamsRejection>,
    mut request: Request,
    next: Next,
) -> Response {
    if !ui::is_api_path(request.uri().path()) {
        return next.run(request).await;
    }
    let extensions = request.extensions();
    let audit = Audit {
        access: routes.get(matched.as_ref(), request.method()),
        route: matched.as_ref().map_or_else(
            || request.uri().path().chars().take(256).collect(),
            |path| path.as_str().to_owned(),
        ),
        method: request.method().clone(),
        owner: PathOwner::find(matched.as_ref(), params),
        peer: extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(peer)| peer.ip()),
        request_id: extensions
            .get::<RequestId>()
            .and_then(|id| id.header_value().to_str().ok().map(str::to_owned)),
        tool: extensions.get::<McpTool>().copied(),
        recorded: Recorded::default(),
    };
    request.extensions_mut().insert(audit.clone());
    let response = next.run(request).await;
    let extensions = response.extensions();
    let answer = Answer {
        tailnet: extensions.get::<TailnetPeer>().map(TailnetPeer::describe),
        status: response.status(),
        denied: extensions.get::<Denied>().copied(),
        identity: extensions.get::<Identity>().cloned(),
        signed_in: extensions
            .get::<SignedIn>()
            .map(|SignedIn(who)| who.clone()),
        detail: extensions.get::<AuditDetail>().cloned(),
    };
    if let Some(identity) = &answer.identity
        && let (Some(user), Some(credential), Some(peer)) =
            (identity.user(), identity.credential_id(), audit.peer)
    {
        state.observe_address(credential, &user.id, peer);
    }
    audit.record(&state, answer);
    response
}

/// Who a public request signed in, e.g. by passkey login, a completed CLI
/// login, or a host operator sign-in link, attached to its response so the
/// audit trail names who signed in.
#[derive(Clone)]
pub(super) struct SignedIn(pub(super) Principal);

/// What a request changed beyond its route, attached to its response so the
/// audit trail records it after the route, e.g. an account management
/// action: `POST /api/v1/auth/manage revoke_credential "0190…"`. Recorded up to
/// [`Self::LIMIT`] characters.
#[derive(Clone)]
pub(super) struct AuditDetail(pub(super) String);

impl AuditDetail {
    /// Characters of a detail the audit trail keeps.
    const LIMIT: usize = 1024;

    /// `response`, its audit record adding this detail.
    pub(super) fn on(self, response: impl IntoResponse) -> Response {
        let mut response = response.into_response();
        response.extensions_mut().insert(self);
        response
    }
}

/// The API request a handler's changes are made through, so each change
/// records itself in its own transaction (see `piqueld_store::AuditRequest`),
/// and the request needs no background record of its success. `None` outside
/// the audit middleware, where changes record nothing.
pub(super) struct Audited(Option<AuditRequest>);

impl Audited {
    /// This request, whose route answers every change it makes with
    /// `status` (see `AuditRequest::status`).
    pub(super) fn answering(mut self, status: StatusCode) -> Self {
        if let Some(request) = &mut self.0 {
            request.status = Some(status.as_u16());
        }
        self
    }

    /// The request, outside the audit middleware `None`.
    pub(super) fn request(&self) -> Option<&AuditRequest> {
        self.0.as_ref()
    }

    /// `identity` acting through this request.
    pub(super) fn author<'a>(&'a self, identity: &'a Identity) -> Author<'a> {
        Author {
            actor: identity.actor(),
            request: self.0.as_ref(),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Audited {
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        _: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let extensions = &parts.extensions;
        let tailnet = extensions.get::<TailnetPeer>().map(TailnetPeer::describe);
        let request = extensions
            .get::<Audit>()
            .map(|audit| audit.request(extensions.get::<Identity>(), None, tailnet));
        std::future::ready(Ok(Self(request)))
    }
}

/// What the audit trail needs from a response.
struct Answer {
    /// Tailnet identity of the peer, described.
    tailnet: Option<String>,
    /// HTTP status of the response.
    status: StatusCode,
    /// Authorization refusal behind an error response.
    denied: Option<Denied>,
    /// Caller that authentication resolved, if any.
    identity: Option<Identity>,
    /// Who a sign-in request signed in.
    signed_in: Option<Principal>,
    /// What the request changed beyond its route.
    detail: Option<AuditDetail>,
}

/// One API request, as the audit trail will record it.
#[derive(Clone)]
pub(super) struct Audit {
    /// How the request authenticated and what it was granted.
    access: Access,
    /// Route template, or the raw path (truncated) when no route matched.
    route: String,
    /// HTTP method of the request.
    method: Method,
    /// Application or environment the route names.
    owner: Option<(PathOwner, String)>,
    /// Address of the connecting peer, if known.
    peer: Option<std::net::IpAddr>,
    /// ID the request carried or was given, for correlating logs.
    request_id: Option<String>,
    /// The MCP tool an agent called to make the request.
    tool: Option<McpTool>,
    /// Set once a change the request made recorded its own success.
    recorded: Recorded,
}

impl Audit {
    /// Reads that reveal sensitive data and are always recorded; other reads,
    /// often polled by clients, are recorded only when refused.
    const SENSITIVE_READS: &[&str] = &[
        "/api/v1/system/configuration",
        "/api/v1/auth/directory",
        "/api/v1/applications/{id}/manifest",
    ];
    /// Writes recorded only when refused or signing someone in: CLI login
    /// polling, which repeats every few seconds until approval, and MCP
    /// messages, whose tool calls are recorded as the requests they make.
    const QUIET_WRITES: &[&str] = &["/api/v1/auth/device/poll", "/api/v1/mcp"];

    /// The `{id}` the route names, when it names an `owner`.
    fn owner_id(&self, owner: PathOwner) -> Option<String> {
        self.owner
            .as_ref()
            .filter(|(named, _)| *named == owner)
            .map(|(_, id)| id.clone())
    }

    /// The request's ID, matching `x-request-id` and daemon logs.
    pub(super) fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    /// The request as its audit records name it, made by `identity`, or by
    /// whoever it `signed_in` instead.
    fn request(
        &self,
        identity: Option<&Identity>,
        signed_in: Option<&Principal>,
        tailnet: Option<String>,
    ) -> AuditRequest {
        let mut origin = AuditOrigin {
            peer: self.peer.map(|peer| peer.to_string()),
            tailnet,
            request_id: self.request_id.clone(),
            tool: self.tool.map(McpTool::name),
            ..AuditOrigin::default()
        };
        if let Some(identity) = identity {
            origin = AuditOrigin {
                credential_id: identity.credential_id().map(str::to_owned),
                credential_kind: identity
                    .kind()
                    .map(piqueld_core::auth::CredentialKind::as_str),
                scoped: Some(identity.scoped),
                ..origin.acting((&identity.principal()).into())
            };
        }
        if let Some(who) = signed_in {
            origin = origin.signed_in(who.into());
        }
        AuditRequest {
            route: format!("{} {}", self.method, self.route),
            status: None,
            origin,
            recorded: self.recorded.clone(),
        }
    }

    /// Records a refusal decided after the response was sent, e.g. a
    /// command refused after its WebSocket upgrade was allowed.
    pub(super) fn refused_later(
        self,
        state: &ApiState,
        identity: Identity,
        tailnet: Option<&TailnetPeer>,
        error: &ApiError,
    ) {
        let answer = Answer {
            status: error.status,
            denied: error.denied,
            identity: Some(identity),
            signed_in: None,
            tailnet: tailnet.map(TailnetPeer::describe),
            detail: None,
        };
        self.record(state, answer);
    }

    /// Records the request when it was refused, wrote state, signed someone
    /// in, ran a command, read sensitive data or checked effective grants
    /// over MCP. Counts refusals. Recording happens in the background
    /// (see `ApplicationService::record_audit`). The response never waits. A
    /// success whose changes recorded themselves is not recorded again.
    fn record(self, state: &ApiState, answer: Answer) {
        let Answer {
            tailnet,
            status,
            denied,
            identity,
            signed_in,
            detail,
        } = answer;
        let refused = denied.is_some()
            || matches!(
                status,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
            );
        let write = !matches!(self.method, Method::GET | Method::HEAD | Method::OPTIONS)
            && (signed_in.is_some() || !Self::QUIET_WRITES.contains(&self.route.as_str()));
        let sensitive = matches!(
            self.access,
            Access::Granted(Permission::App(
                AppPermission::LogsRead | AppPermission::Exec
            ))
        ) || Self::SENSITIVE_READS.contains(&self.route.as_str())
            || self.tool == Some(McpTool::GetEffectiveGrants);
        if !(refused || write || sensitive) {
            return;
        }
        let outcome = if refused {
            state.count_denial();
            AuditOutcome::Denied
        } else if status.is_client_error() || status.is_server_error() {
            AuditOutcome::Failed
        } else if self.recorded.get() {
            return;
        } else {
            AuditOutcome::Allowed
        };
        let detail = detail.map(|AuditDetail(detail)| -> String {
            detail.chars().take(AuditDetail::LIMIT).collect()
        });
        let request = self.request(identity.as_ref(), signed_in.as_ref(), tailnet);
        let mut event = request.event(outcome, status.as_u16(), detail.as_deref());
        event.application_id = self.owner_id(PathOwner::Application);
        event.environment_id = self.owner_id(PathOwner::Environment);
        event.permission = match denied {
            Some(Denied::Missing(permission)) => Some(permission.as_str()),
            _ => None,
        };
        state.record_audit(event);
    }
}

impl Identity {
    /// Checks `permission`, on the route's `target` application when it names
    /// one. An unknown one, including a malformed ID, passes only for callers who
    /// hold the permission on every application, so the handler reports it
    /// without revealing anything to others.
    fn check(&self, permission: Permission, target: Option<Target<'_>>) -> Result<(), Denied> {
        let grants = &self.grants;
        match (permission, target) {
            (Permission::App(permission), Some(target)) => {
                grants.require_change(&[permission], target)
            }
            (permission, _) => grants.require(permission),
        }
    }
}

/// History a caller with `grants` may read: events of applications it holds
/// `events:read` on, and daemon events with `system:read`.
///
/// # Errors
/// Returns [`Denied::Missing`] when it may read no history at all.
pub(super) fn history(grants: &Grants) -> Result<piqueld_store::Visibility, Denied> {
    let visible = piqueld_store::Visibility {
        applications: grants.app_scope(AppPermission::EventsRead),
        daemon: grants.has_global(GlobalPermission::SystemRead),
    };
    if visible.applications.is_empty() && !visible.daemon {
        return Err(Denied::Missing(Permission::App(AppPermission::EventsRead)));
    }
    Ok(visible)
}

/// Every operation of a path item with its method, borrowed through
/// `$borrow` (`as_ref` or `as_mut`), in the order `Allow` headers list them.
macro_rules! path_operations {
    ($item:expr, $borrow:ident) => {
        [
            (Method::GET, $item.get.$borrow()),
            (Method::POST, $item.post.$borrow()),
            (Method::PUT, $item.put.$borrow()),
            (Method::PATCH, $item.patch.$borrow()),
            (Method::DELETE, $item.delete.$borrow()),
            (Method::HEAD, $item.head.$borrow()),
            (Method::OPTIONS, $item.options.$borrow()),
            (Method::TRACE, $item.trace.$borrow()),
        ]
        .into_iter()
        .filter_map(|(method, operation)| operation.map(|operation| (method, operation)))
    };
}

/// Every operation of a path item with its method.
pub(super) fn operations(item: &PathItem) -> impl Iterator<Item = (Method, &Operation)> {
    path_operations!(item, as_ref)
}

/// Every operation of a path item with its method, mutably.
pub(super) fn operations_mut(
    item: &mut PathItem,
) -> impl Iterator<Item = (Method, &mut Operation)> {
    path_operations!(item, as_mut)
}

impl From<Denied> for ApiError {
    /// Hidden targets look exactly like missing ones; other refusals name what
    /// the caller lacks.
    fn from(denied: Denied) -> Self {
        let mut error = match denied {
            Denied::Hidden => Self::not_found(),
            Denied::Missing(permission) => Self::new(
                StatusCode::FORBIDDEN,
                ApiErrorCode::PermissionDenied,
                format!("This action requires the {permission} permission"),
            )
            .details(json!({"permission": permission})),
            Denied::Exceeds => Self::new(
                StatusCode::FORBIDDEN,
                ApiErrorCode::PermissionExceeded,
                "The account or grants include access you do not hold",
            ),
            Denied::Scoped => Self::new(
                StatusCode::FORBIDDEN,
                ApiErrorCode::CredentialScoped,
                "Credentials with limited access, like API tokens, cannot create credentials or change their account",
            ),
            Denied::Reauthenticate(reason) => Self::new(
                StatusCode::FORBIDDEN,
                ApiErrorCode::ReauthenticationRequired,
                match reason {
                    Reauthenticate::Stale => {
                        "This action needs a passkey sign-in within the last 2 minutes; confirm with your passkey, then retry"
                    }
                    Reauthenticate::Token => {
                        "API tokens and agents cannot do this; use a signed-in account, which confirms with its passkey, or the host operator"
                    }
                },
            )
            .details(json!({"step_up": reason == Reauthenticate::Stale})),
        };
        error.denied = Some(denied);
        error
    }
}
