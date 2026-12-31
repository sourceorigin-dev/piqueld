//! Authentication HTTP boundary shared by both daemon transports.
use super::access::{AuditDetail, Audited};
use super::{ApiError, ApiJson, ApiPath, ApiState, openapi::ApiErrors};
use crate::auth::{Auth, AuthCookie, AuthError, Identity, Secret};
use crate::tailnet::{LookupTimedOut, TailnetLookup};
use axum::{
    Extension, Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, MatchedPath, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use piqueld_core::ApiErrorCode;
use piqueld_core::api::{HiddenSetupItems, SetupItem};
use piqueld_core::auth::{
    AuthStatus, Ceremony, CeremonyFinish, DeviceApprove, DeviceClient, DeviceConfirmRequest,
    DevicePoll, DeviceRequest, DeviceStart, DeviceStartRequest, DeviceToken, Directory,
    HostOperator, Manage, Managed, OperatorLink, OperatorSignIn, Principal, RegistrationStart,
    Session, SetupLink, User,
};
use piqueld_core::tailnet::TailnetPeer;
use piqueld_store::StoreError;
use std::{collections::HashMap, net::SocketAddr, sync::Arc};
use utoipa::openapi::OpenApi;
use utoipa_axum::router::{OpenApiRouter, UtoipaMethodRouter};

/// Marks a request authenticated by a live first-run onboarding setup cookie.
/// Never carries an [`Identity`], so it cannot reach normal authenticated routes.
#[derive(Clone, Copy)]
pub(super) struct SetupSession;

/// Authentication boundary that every API router requires and applies itself.
/// Daemon listeners use the passkey [`Auth`] service; tests may supply a fake.
pub trait Authenticator: Clone + Send + Sync + 'static {
    /// Wraps every route and fallback already registered on `router`, whose
    /// operations `document` describes.
    fn guard<S: Clone + Send + Sync + 'static>(
        self,
        router: Router<S>,
        document: &OpenApi,
    ) -> Router<S>;
}

impl Authenticator for Auth {
    /// Installs the `authenticate` middleware, with the sign-in rules
    /// `document` declares, and exposes `Auth` to handlers.
    fn guard<S: Clone + Send + Sync + 'static>(
        self,
        router: Router<S>,
        document: &OpenApi,
    ) -> Router<S> {
        let rules = SignInRoutes::build(document);
        router
            .layer(middleware::from_fn_with_state(
                (self.clone(), rules),
                authenticate,
            ))
            .layer(Extension(self))
    }
}

/// Registers the account, sign-in and device login endpoints. Sign-in
/// routes declare their [`SignInRule`]s here, with their access.
pub(super) fn router() -> OpenApiRouter<ApiState> {
    use SignInRule::{Ceremony, Throttled};
    OpenApiRouter::new()
        .routes(public!(status))
        .routes(public!(setup_link))
        .routes(public!(recover_admin))
        .routes(public!(sign_in_link))
        .routes(authenticated!(me))
        .routes(authenticated!(
            hidden_setup_items,
            import_setup_items,
            show_setup_items
        ))
        .routes(authenticated!(hide_setup_item))
        .routes(SignInRule::declare(
            [Throttled, Ceremony],
            sign_in_route(public!(register_start)),
        ))
        .routes(SignInRule::declare(
            [Ceremony],
            sign_in_route(public!(register_finish)),
        ))
        .routes(SignInRule::declare(
            [Throttled, Ceremony],
            public!(login_start),
        ))
        .routes(SignInRule::declare(
            [Ceremony],
            sign_in_route(public!(login_finish)),
        ))
        .routes(SignInRule::declare(
            [Throttled, Ceremony],
            sign_in_route(public!(operator_sign_in)),
        ))
        .routes(SignInRule::declare(
            [Throttled],
            authenticated!(reauthenticate_start),
        ))
        .routes(sign_in_route(authenticated!(reauthenticate_finish)))
        .routes(authenticated!(logout))
        .routes(authenticated!(directory))
        .routes(authenticated!(manage))
        .routes(SignInRule::declare(
            [Throttled],
            device_start_route(public!(device_start)),
        ))
        .routes(sign_in_route(public!(device_poll)))
        .routes(SignInRule::declare(
            [Throttled],
            sign_in_route(authenticated!(device_confirm)),
        ))
        .routes(sign_in_route(public!(device_cancel)))
        .routes(authenticated!(device_inspect))
        .routes(authenticated!(device_approve))
        .routes(authenticated!(device_deny))
}

/// What [`Auth::authorize`] does to a sign-in route beyond authenticating it,
/// declared where the route is registered and recorded on its `OpenAPI`
/// operations as an extension set to `true`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SignInRule {
    /// Charges each request against its peer IP's start throttle, answering
    /// 429 with `Retry-After` once it is exhausted.
    Throttled,
    /// A passkey ceremony that may sign a browser in: refused from another
    /// site unless a bearer token shows the caller is no browser.
    Ceremony,
}

impl SignInRule {
    /// Every rule.
    const ALL: [Self; 2] = [Self::Throttled, Self::Ceremony];

    /// The `OpenAPI` operation extension recording the rule.
    const fn extension(self) -> &'static str {
        match self {
            Self::Throttled => "x-piqueld-throttled",
            Self::Ceremony => "x-piqueld-ceremony",
        }
    }

    /// Records `rules` on every operation of `routes`.
    pub(super) fn declare<S, const N: usize>(
        rules: [Self; N],
        (schemas, mut paths, router): UtoipaMethodRouter<S>,
    ) -> UtoipaMethodRouter<S> {
        for item in paths.paths.values_mut() {
            for (_, operation) in super::access::operations_mut(item) {
                let extensions = operation.extensions.get_or_insert_default();
                for rule in rules {
                    extensions.insert(rule.extension().into(), true.into());
                }
            }
        }
        (schemas, paths, router)
    }
}

/// The sign-in rules of every documented operation, by path template and
/// method.
#[derive(Debug)]
struct SignInRoutes(HashMap<(String, Method), Vec<SignInRule>>);

impl SignInRoutes {
    /// Indexes the rules `document`'s operations declare.
    fn build(document: &OpenApi) -> Arc<Self> {
        let mut routes = HashMap::new();
        for (path, item) in &document.paths.paths {
            for (method, operation) in super::access::operations(item) {
                let rules: Vec<_> = SignInRule::ALL
                    .into_iter()
                    .filter(|rule| {
                        operation
                            .extensions
                            .as_ref()
                            .and_then(|extensions| extensions.get(rule.extension()))
                            .is_some_and(|value| value.as_bool() == Some(true))
                    })
                    .collect();
                if !rules.is_empty() {
                    routes.insert((path.clone(), method), rules);
                }
            }
        }
        Arc::new(Self(routes))
    }

    /// The rules of `request`'s matched route; none for other routes.
    fn of(&self, request: &Request) -> &[SignInRule] {
        request
            .extensions()
            .get::<MatchedPath>()
            .and_then(|path| {
                self.0
                    .get(&(path.as_str().to_owned(), request.method().clone()))
            })
            .map_or(&[], Vec::as_slice)
    }
}

impl From<AuthError> for ApiError {
    /// Maps authentication failures. Passkey verification errors are logged
    /// and reported as a plain 401 so clients learn nothing about the cause.
    fn from(error: AuthError) -> Self {
        match error {
            AuthError::Webauthn(ref source) => {
                log_error!(WARN, *source, "passkey verification failed");
                Self::from(AuthError::Unauthorized)
            }
            AuthError::Unauthorized => Self::new(
                StatusCode::UNAUTHORIZED,
                ApiErrorCode::AuthenticationRequired,
                "Sign in with a passkey or run piquelctl login",
            ),
            AuthError::AgentPaused => Self::new(
                StatusCode::UNAUTHORIZED,
                ApiErrorCode::AgentPaused,
                "This agent is paused; its owner can resume it",
            ),
            AuthError::Invalid(message) => Self::new(
                StatusCode::BAD_REQUEST,
                ApiErrorCode::AuthenticationInvalid,
                message,
            ),
            AuthError::Busy => Self::new(
                StatusCode::TOO_MANY_REQUESTS,
                ApiErrorCode::AuthenticationBusy,
                "Too many authentication requests; try again shortly",
            ),
            AuthError::SetupCompleted => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::SetupCompleted,
                "First-account setup is already completed; run piquelctl login",
            ),
            AuthError::SetupPending => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::SetupPending,
                "First-account setup is not completed; run piquelctl setup instead",
            ),
            AuthError::Store(StoreError::AlreadyExists) => Self::new(
                StatusCode::CONFLICT,
                ApiErrorCode::AccountConflict,
                "Account name or passkey is already registered",
            ),
            AuthError::Store(source) => source.into(),
            AuthError::Denied(denied) => denied.into(),
            error @ (AuthError::Encoding(_)
            | AuthError::Random(_)
            | AuthError::RemoveSetupLink(_)
            | AuthError::ReadSetupLink { .. }
            | AuthError::WriteSetupLink(_)
            | AuthError::OAuthClients(_)) => {
                log_error!(ERROR, error, "authentication operation failed");
                Self::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ApiErrorCode::AuthenticationFailed,
                    "Authentication operation failed",
                )
            }
        }
    }
}

impl Auth {
    /// Reads one of `auth`'s cookies from the `Cookie` headers, all of them.
    ///
    /// ```text
    /// "a=1; piqueld_session=abc" + Session -> Some("abc")
    /// ```
    fn request_cookie<'a>(&self, headers: &'a HeaderMap, cookie: AuthCookie) -> Option<&'a str> {
        let name = self.cookie_name(cookie);
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .find_map(|entry| {
                let (key, value) = entry.trim().split_once('=')?;
                (key == name).then_some(value)
            })
    }
}
/// Authentication middleware for API paths; other paths pass through.
async fn authenticate(
    State((auth, rules)): State<(Auth, Arc<SignInRoutes>)>,
    request: Request,
    next: Next,
) -> Response {
    if !super::ui::is_api_path(request.uri().path()) {
        return next.run(request).await;
    }
    auth.authorize(&rules, request, next).await
}
impl Auth {
    /// Converts a throttle refusal into 429 with `Retry-After`.
    fn throttled(result: Result<(), AuthError>) -> Option<Response> {
        let error = result.err()?;
        let mut response = ApiError::from(error).into_response();
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, header::HeaderValue::from_static("60"));
        Some(response)
    }

    /// Charges `peer`'s IP, `None` for the Unix socket, against its start
    /// throttle, returning 429 with `Retry-After` once it is exhausted.
    async fn throttle(&self, peer: Option<&ConnectInfo<SocketAddr>>) -> Option<Response> {
        Self::throttled(self.admit_start(peer.map(|peer| peer.0.ip())).await)
    }

    /// Charges `peer`'s IP, `None` for the Unix socket, against its OAuth
    /// token throttle, separate from interactive sign-in ceremonies, returning
    /// 429 with `Retry-After` once it is exhausted.
    pub(super) async fn throttle_oauth_token(
        &self,
        peer: Option<&ConnectInfo<SocketAddr>>,
    ) -> Option<Response> {
        Self::throttled(self.admit_oauth_token(peer.map(|peer| peer.0.ip())).await)
    }

    /// Authenticates one API request before running the handler, after the browser
    /// trust policy (see `browser`) refused untrusted hosts. In order: takes the
    /// credential from `Authorization: Bearer`, else the session cookie; blocks
    /// cross-site mutations and upgrades by `Origin`; throttles the routes
    /// `rules` marks [`SignInRule::Throttled`] per peer IP; lets a
    /// header-less Unix socket request from root or the daemon's user act as the host
    /// operator (see `UnixPeer`); refuses a paused agent with 401
    /// `agent_paused`; looks up the tailnet peer (see
    /// [`FreshTailnet::verify`]); and inserts the resolved `Identity` and peer as
    /// extensions, leaving `access::enforce` to decide whether one is needed.
    async fn authorize(&self, rules: &SignInRoutes, mut request: Request, next: Next) -> Response {
        let authorization = request.headers().get(header::AUTHORIZATION);
        let bearer = authorization
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split_once(' '))
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
            .map(|(_, token)| token);
        let session = self.request_cookie(request.headers(), AuthCookie::Session);
        let setup = self.request_cookie(request.headers(), AuthCookie::Setup);
        let secret = bearer.or(session);
        let operator = (authorization.is_none() && !request.headers().contains_key(header::COOKIE))
            .then(|| super::UnixPeer::host_operator(request.extensions()))
            .flatten();
        let route = rules.of(&request);
        let ceremony = route.contains(&SignInRule::Ceremony);
        if self
            .cross_site(
                (request.method(), request.headers(), ceremony),
                bearer,
                session.or(setup),
            )
            .await
        {
            let response = ApiError::new(
                StatusCode::FORBIDDEN,
                ApiErrorCode::OriginMismatch,
                "Request origin does not match the configured website",
            )
            .into_response();
            return self.refused(secret, operator, response).await;
        }
        if route.contains(&SignInRule::Throttled)
            && let Some(response) = self
                .throttle(request.extensions().get::<ConnectInfo<SocketAddr>>())
                .await
        {
            return self.refused(secret, operator, response).await;
        }
        let mut identity = operator.map(|operator| Identity::operator(operator, None));
        if let Some(secret) = secret {
            match self.authenticate(secret).await {
                Ok(resolved) => identity = Some(resolved),
                Err(AuthError::Unauthorized) => {}
                Err(error @ AuthError::AgentPaused) => {
                    let response = ApiError::from(error).into_response();
                    return self.refused(Some(secret), None, response).await;
                }
                Err(error) => return ApiError::from(error).into_response(),
            }
        }
        let setup = setup.filter(|_| identity.is_none() && authorization.is_none());
        let setup_session = match setup {
            Some(setup) => match self.authenticate_setup(setup).await {
                Ok(valid) => valid,
                Err(error) => return ApiError::from(error).into_response(),
            },
            None => false,
        };
        let source = TailnetSource::of(request.extensions());
        let fresh = match &identity {
            Some(resolved) => FreshTailnet::check(resolved, source.as_ref()).await,
            None => None,
        };
        let tailnet = match (&fresh, &source) {
            (Some(fresh), _) => fresh.peer().cloned(),
            (None, Some(source)) => source.whois(false).await.ok().flatten(),
            (None, None) => None,
        };
        if let (Some(fresh), Some(resolved)) = (&fresh, &identity)
            && let Err(error) = fresh.verify(resolved)
        {
            let mut response = error.into_response();
            response.extensions_mut().insert(resolved.clone());
            if let Some(peer) = tailnet {
                response.extensions_mut().insert(peer);
            }
            return response;
        }
        if let Some(peer) = &tailnet {
            request.extensions_mut().insert(peer.clone());
        }
        if let Some(identity) = &identity {
            request.extensions_mut().insert(identity.clone());
        } else if setup_session {
            request.extensions_mut().insert(SetupSession);
        }
        let mut response = next.run(request).await;
        if let Some(identity) = identity {
            response.extensions_mut().insert(identity);
        }
        if let Some(peer) = tailnet {
            response.extensions_mut().insert(peer);
        }
        response
    }
}
impl Auth {
    /// Whether a `method` request with `headers`, carrying `bearer` or `session`,
    /// to a route that is a [`SignInRule::Ceremony`] or not, is a mutation or
    /// upgrade that may come from another site. Any foreign `Origin` is, and
    /// cookies must come with the configured one. So must ceremonies, unless a
    /// bearer token that authenticates shows the caller is no browser. A token
    /// that could not be checked, e.g. while storage fails, is left for
    /// authentication to report.
    async fn cross_site(
        &self,
        (method, headers, ceremony): (&Method, &HeaderMap, bool),
        bearer: Option<&str>,
        session: Option<&str>,
    ) -> bool {
        let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
        let mutation = !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
            || headers.contains_key(header::UPGRADE);
        if !mutation || origin == Some(self.origin()) {
            return false;
        }
        origin.is_some()
            || (bearer.is_none() && session.is_some())
            || (ceremony
                && match bearer {
                    Some(token) => {
                        matches!(self.identify(token).await, Err(AuthError::Unauthorized))
                    }
                    None => true,
                })
    }
}
/// A fresh lookup of a request's tailnet peer, made to check a token bound
/// to a tailnet identity.
pub(super) struct FreshTailnet(Result<Option<TailnetPeer>, LookupTimedOut>);

impl FreshTailnet {
    /// Looks the request's peer up afresh when `identity` is bound to a
    /// tailnet identity; `None` for unbound identities. Requests from outside
    /// the tailnet node have no peer.
    pub(super) async fn check(identity: &Identity, source: Option<&TailnetSource>) -> Option<Self> {
        identity.tailnet.as_ref()?;
        Some(Self(match source {
            Some(source) => source.whois(true).await,
            None => Ok(None),
        }))
    }

    /// The peer, when the lookup identified one.
    pub(super) fn peer(&self) -> Option<&TailnetPeer> {
        self.0.as_ref().ok()?.as_ref()
    }

    /// Refuses `identity` unless the peer satisfies its binding: 503
    /// `tailnet_unavailable` when the lookup timed out, and 401
    /// `tailnet_binding_mismatch` from anywhere but a matching tailnet peer.
    pub(super) fn verify(&self, identity: &Identity) -> Result<(), ApiError> {
        let peer = self.0.as_ref().map_err(|LookupTimedOut| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                ApiErrorCode::TailnetUnavailable,
                "The tailnet peer could not be identified in time; try again",
            )
        })?;
        let matches = identity
            .tailnet
            .as_ref()
            .zip(peer.as_ref())
            .is_some_and(|(binding, peer)| binding.matches(peer));
        if !matches {
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                ApiErrorCode::TailnetBindingMismatch,
                "This token is bound to a tailnet identity; use it through the daemon's tailnet node from a matching device",
            ));
        }
        Ok(())
    }
}

/// Where a request came from on the tailnet node's listener: the lookup and
/// the connection's address. Absent on other listeners.
#[derive(Clone)]
pub(super) struct TailnetSource {
    /// Resolves a peer's tailnet identity.
    lookup: Arc<dyn TailnetLookup>,
    /// Address of the connection to resolve.
    peer: SocketAddr,
}

impl TailnetSource {
    /// Reads the lookup and peer address a tailnet listener attached to a request; `None` on other
    /// listeners.
    pub(super) fn of(extensions: &http::Extensions) -> Option<Self> {
        let lookup = extensions.get::<Arc<dyn TailnetLookup>>().cloned()?;
        let ConnectInfo(peer) = *extensions.get::<ConnectInfo<SocketAddr>>()?;
        Some(Self { lookup, peer })
    }

    /// The peer's tailnet identity, from the cache unless `fresh`.
    async fn whois(&self, fresh: bool) -> Result<Option<TailnetPeer>, LookupTimedOut> {
        self.lookup.whois(self.peer, fresh).await
    }
}

impl<S: Send + Sync> axum::extract::OptionalFromRequestParts<S> for TailnetSource {
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        parts: &mut http::request::Parts,
        _: &S,
    ) -> impl Future<Output = Result<Option<Self>, Self::Rejection>> + Send {
        std::future::ready(Ok(Self::of(&parts.extensions)))
    }
}
impl Auth {
    /// Attaches a valid caller's identity to a refusal made before
    /// authentication, so the audit trail names it, without refreshing its
    /// credential: a refused request must not keep a session alive.
    async fn refused(
        &self,
        secret: Option<&str>,
        operator: Option<HostOperator>,
        mut response: Response,
    ) -> Response {
        if let Some(secret) = secret
            && let Ok(identified) = self.identify(secret).await
        {
            response.extensions_mut().insert(identified.identity);
        } else if let Some(operator) = operator {
            response
                .extensions_mut()
                .insert(Identity::operator(operator, None));
        }
        response
    }
}
impl Auth {
    /// Returns the user as JSON, setting a seven-day session cookie when a new
    /// session `token` was issued.
    fn session_response(&self, user: User, token: Option<Secret>) -> Response {
        let who = Principal::User(user.clone());
        let session = token.map(|token| (token, crate::auth::BROWSER_SESSION_LIFETIME));
        self.signed_in(who, user, session)
    }
}
impl Auth {
    /// Returns `body` as JSON, setting a session cookie that lasts `age`
    /// seconds when a new session `(token, age)` was issued. The audit trail
    /// then records `who` signed in; otherwise, e.g. adding a passkey to the
    /// caller's account, the caller.
    fn signed_in(
        &self,
        who: Principal,
        body: impl serde::Serialize,
        session: Option<(Secret, i64)>,
    ) -> Response {
        let mut response = Json(body).into_response();
        if let Some((token, age)) = session {
            response
                .extensions_mut()
                .insert(super::access::SignedIn(who));
            set_cookie(&mut response, self, AuthCookie::Session, Some(&token), age);
        }
        response
    }
}

/// Adds a `Set-Cookie` header that sets `auth`'s `cookie` to `value` for
/// `age` seconds, or clears it for `None`.
#[expect(
    clippy::expect_used,
    reason = "Cookie names and attributes are ASCII and a `Secret` is base64url, so the header always parses."
)]
pub(super) fn set_cookie(
    response: &mut Response,
    auth: &Auth,
    cookie: AuthCookie,
    value: Option<&Secret>,
    age: i64,
) {
    response.headers_mut().append(
        header::SET_COOKIE,
        auth.cookie(cookie, value, age)
            .parse()
            .expect("cookie names and attributes are ASCII and a `Secret` is base64url"),
    );
}
/// The host operator making a Unix socket request without any credential
/// (see [`Identity::socket_operator`]): a credential keeps its meaning, even
/// an unusable one. Anyone else is answered as if the route did not exist.
pub(super) struct OperatorPeer(HostOperator);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for OperatorPeer {
    type Rejection = ApiError;

    fn from_request_parts(
        parts: &mut http::request::Parts,
        _: &S,
    ) -> impl Future<Output = Result<Self, ApiError>> + Send {
        std::future::ready(
            parts
                .extensions
                .get::<Identity>()
                .and_then(Identity::socket_operator)
                .map(Self)
                .ok_or_else(hidden),
        )
    }
}
/// 404 for a route the caller may not know about, which looks absent but is
/// recorded as a refusal in the audit trail.
fn hidden() -> ApiError {
    let mut error = ApiError::endpoint_not_found();
    error.denied = Some(piqueld_core::access::Denied::Hidden);
    error
}
impl Auth {
    /// Reads the ceremony binding cookie that ties a passkey finish request to the
    /// browser that started it. Without it, e.g. once it expired, the ceremony
    /// cannot finish.
    fn binding<'a>(&self, headers: &'a HeaderMap) -> Result<&'a str, ApiError> {
        self.request_cookie(headers, AuthCookie::Ceremony)
            .ok_or_else(|| AuthError::stale_ceremony().into())
    }
}
impl Auth {
    /// Returns a passkey challenge and sets its five-minute ceremony binding cookie.
    fn challenge_response(&self, ceremony: Ceremony, binding: &Secret) -> Response {
        let mut response = Json(ceremony).into_response();
        let age = crate::auth::CEREMONY_LIFETIME;
        set_cookie(
            &mut response,
            self,
            AuthCookie::Ceremony,
            Some(binding),
            age,
        );
        response
    }
}

/// Gets authentication status.
///
/// Public. Reports whether the first account exists and the website origin.
#[utoipa::path(get,path="/api/v1/auth/status",operation_id="authStatus",responses((status=200,body=AuthStatus)))]
pub(super) async fn status(Extension(auth): Extension<Auth>) -> Result<Json<AuthStatus>, ApiError> {
    Ok(Json(auth.status().await?))
}
/// Gets the first-account setup link.
///
/// Public, but served only over the Unix socket, whose group access is the trust boundary; other transports return 404. Says how a browser reaches the link: the loopback HTTP listener and its port, an HTTPS origin, an address chosen during setup that isn't served yet, or nothing while `server.listen_mode` is `off`. Returns 409 once the first account exists.
#[utoipa::path(get,path="/api/v1/auth/setup-link",operation_id="authSetupLink",responses((status=200,body=SetupLink),ApiErrors<404, 409>))]
pub(super) async fn setup_link(
    State(state): State<ApiState>,
    Extension(auth): Extension<Auth>,
    unix: Option<Extension<super::UnixSocket>>,
) -> Result<Json<SetupLink>, ApiError> {
    if unix.is_none() {
        return Err(hidden());
    }
    Ok(Json(SetupLink {
        url: auth.setup_link().await?,
        access: state.dashboard_access().await?,
    }))
}
/// Issues a one-time admin recovery link.
///
/// Public, but only over the Unix socket and only to the host operator: root
/// or the daemon's own user, identified by the kernel (`SO_PEERCRED`), sending
/// no credential, which keeps its meaning; anyone else gets 404. The link is
/// valid for 24 hours, replaces any earlier one, and registers a new account
/// with `admin` on every application. Issuing it raises a `security`
/// notification.
#[utoipa::path(post,path="/api/v1/auth/recovery",operation_id="authRecoverAdmin",responses((status=200,body=OperatorLink),ApiErrors<404, 409>))]
pub(super) async fn recover_admin(
    Extension(auth): Extension<Auth>,
    OperatorPeer(operator): OperatorPeer,
    audited: Audited,
) -> Result<Json<OperatorLink>, ApiError> {
    Ok(Json(auth.recover_admin(operator, audited.request()).await?))
}
/// Issues a one-time host operator sign-in link.
///
/// Public, but only over the Unix socket and only to the host operator
/// sending no credential, like `authRecoverAdmin`; anyone else gets 404. The
/// link works once within ten minutes and signs a browser in as the host
/// operator, with `admin` on every application, for 12 hours. Issuing it
/// raises a `security` notification.
#[utoipa::path(post,path="/api/v1/auth/sign-in-link",operation_id="authSignInLink",responses((status=200,body=OperatorLink),ApiErrors<404>))]
pub(super) async fn sign_in_link(
    Extension(auth): Extension<Auth>,
    OperatorPeer(operator): OperatorPeer,
    audited: Audited,
) -> Result<Json<OperatorLink>, ApiError> {
    Ok(Json(auth.sign_in_link(operator, audited.request()).await?))
}
/// Redeems a host operator sign-in link.
///
/// Public. Signs the browser in as the host operator with a 12-hour session
/// cookie. Used, expired, and unknown links fail with 401. Rate limited per
/// client address (429 with `Retry-After`).
#[utoipa::path(post,path="/api/v1/auth/login/operator",operation_id="authOperatorSignIn",request_body=OperatorSignIn,responses((status=200,body=Session),ApiErrors<401>))]
pub(super) async fn operator_sign_in(
    Extension(auth): Extension<Auth>,
    audited: Audited,
    ApiJson(input): ApiJson<OperatorSignIn>,
) -> Result<Response, ApiError> {
    let (operator, token) = auth
        .operator_sign_in(&input.secret, audited.request())
        .await?;
    let session = Identity::operator(operator, None).session();
    let age = crate::auth::OPERATOR_SESSION_LIFETIME;
    Ok(auth.signed_in(session.principal.clone(), session, Some((token, age))))
}
/// Gets who is signed in and what the current credential may do.
///
/// Token-less requests over the Unix socket from root or the daemon's own
/// user act as the host operator.
#[utoipa::path(get,path="/api/v1/auth/me",operation_id="authMe",responses((status=200,body=Session)))]
pub(super) async fn me(Extension(identity): Extension<Identity>) -> Json<Session> {
    Json(identity.session())
}
/// Lists the setup checklist items the signed-in account hides.
///
/// The dashboard's checklist leaves them out unless they fail. `account` is
/// the signed-in account's own ID: any other, and the host operator, which
/// has no account, is refused with 400 `authentication_invalid`.
#[utoipa::path(get,path="/api/v1/auth/accounts/{account}/hidden-setup-items",operation_id="hiddenSetupItems",params(("account"=String,Path)),responses((status=200,body=HiddenSetupItems),ApiErrors<400>))]
pub(super) async fn hidden_setup_items(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    ApiPath(account): ApiPath<String>,
) -> Result<Json<HiddenSetupItems>, ApiError> {
    Ok(Json(auth.hidden_setup_items(&identity, &account).await?))
}
/// Hides an item from the signed-in account's setup checklist.
///
/// `item` is one of the `SetupItem` values, such as `telemetry`. Returns
/// every item the account hides. The choice is the account's own: it changes
/// neither the installation nor what its checks report. Refused like
/// `hiddenSetupItems`, and for limited credentials, such as API tokens, with
/// 403 `credential_scoped`.
#[utoipa::path(put,path="/api/v1/auth/accounts/{account}/hidden-setup-items/{item}",operation_id="hideSetupItem",params(("account"=String,Path),("item"=String,Path)),responses((status=200,body=HiddenSetupItems),ApiErrors<400, 403>))]
pub(super) async fn hide_setup_item(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath((account, item)): ApiPath<(String, SetupItem)>,
) -> Result<Json<HiddenSetupItems>, ApiError> {
    Ok(Json(
        auth.hide_setup_item(&identity, audited.request(), &account, item)
            .await?,
    ))
}
/// Hides the items a browser kept for the signed-in account.
///
/// Dashboards before this endpoint kept them in the browser. Returns every
/// item the account hides. Once the account showed every item again with
/// `showSetupItems`, what a browser still keeps is out of date, so this
/// changes nothing. Refused like `hideSetupItem`.
#[utoipa::path(post,path="/api/v1/auth/accounts/{account}/hidden-setup-items",operation_id="importSetupItems",params(("account"=String,Path)),request_body=HiddenSetupItems,responses((status=200,body=HiddenSetupItems),ApiErrors<400, 403, 415>))]
pub(super) async fn import_setup_items(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(account): ApiPath<String>,
    ApiJson(items): ApiJson<HiddenSetupItems>,
) -> Result<Json<HiddenSetupItems>, ApiError> {
    Ok(Json(
        auth.import_setup_items(&identity, audited.request(), &account, &items)
            .await?,
    ))
}
/// Shows every item again on the signed-in account's setup checklist.
///
/// Returns the items still hidden: none. `importSetupItems` changes nothing
/// from then on; `hideSetupItem` still hides. Refused like `hideSetupItem`.
#[utoipa::path(delete,path="/api/v1/auth/accounts/{account}/hidden-setup-items",operation_id="showSetupItems",params(("account"=String,Path)),responses((status=200,body=HiddenSetupItems),ApiErrors<400, 403>))]
pub(super) async fn show_setup_items(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiPath(account): ApiPath<String>,
) -> Result<Json<HiddenSetupItems>, ApiError> {
    auth.show_setup_items(&identity, audited.request(), &account)
        .await?;
    Ok(Json(HiddenSetupItems::default()))
}
/// Starts passkey registration.
///
/// Public. Registers a new account by redeeming an invitation or setup secret,
/// adds a passkey to an existing account by redeeming an enrollment link, or,
/// when signed in, adds a passkey to the caller's own account. That needs a
/// passkey sign-in within the last 2 minutes (see `authReauthenticateStart`).
/// Sets a short-lived ceremony cookie that the finish request must present.
/// Rate limited per client address (429 with `Retry-After`).
#[utoipa::path(post,path="/api/v1/auth/register/start",operation_id="authRegistrationStart",request_body=RegistrationStart,responses((status=200,body=Ceremony),(status=403,response=inline(super::openapi::ReauthenticationResponse))))]
pub(super) async fn register_start(
    Extension(auth): Extension<Auth>,
    identity: Option<Extension<Identity>>,
    setup: Option<Extension<SetupSession>>,
    ApiJson(input): ApiJson<RegistrationStart>,
) -> Result<Response, ApiError> {
    let binding = Secret::generate()?;
    let ceremony = auth
        .registration_start(
            input,
            binding.as_str(),
            identity.as_deref(),
            setup.is_some(),
        )
        .await?;
    Ok(auth.challenge_response(ceremony, &binding))
}
/// Finishes passkey registration.
///
/// Public. Verifies the passkey against the ceremony started in the same
/// browser. Redeeming an invitation, setup, or enrollment secret signs the
/// account in with a session cookie; a signed-in caller adding a passkey to
/// itself gets none. A finish refused because the caller's passkey sign-in
/// lapsed meanwhile still consumes the ceremony: confirm, then start again.
#[utoipa::path(post,path="/api/v1/auth/register/finish",operation_id="authRegistrationFinish",request_body=CeremonyFinish,responses((status=200,body=User),(status=403,response=inline(super::openapi::ReauthenticationResponse))))]
pub(super) async fn register_finish(
    Extension(auth): Extension<Auth>,
    identity: Option<Extension<Identity>>,
    setup: Option<Extension<SetupSession>>,
    audited: Audited,
    headers: HeaderMap,
    ApiJson(input): ApiJson<CeremonyFinish>,
) -> Result<Response, ApiError> {
    let caller = identity.as_deref();
    let binding = auth.binding(&headers)?;
    let (user, token) = auth
        .registration_finish(input, binding, caller, audited.request())
        .await?;
    let mut response = auth.session_response(user, token);
    if setup.is_some() {
        set_cookie(&mut response, &auth, AuthCookie::Setup, None, 0);
    }
    Ok(response)
}
/// Starts a passkey sign-in.
///
/// Public. Usernameless: any discoverable passkey for this site may answer.
/// Sets a short-lived ceremony cookie that the finish request must present.
/// Rate limited per client address (429 with `Retry-After`).
#[utoipa::path(post,path="/api/v1/auth/login/start",operation_id="authLoginStart",responses((status=200,body=Ceremony)))]
pub(super) async fn login_start(Extension(auth): Extension<Auth>) -> Result<Response, ApiError> {
    let binding = Secret::generate()?;
    let ceremony = auth.login_start(binding.as_str()).await?;
    Ok(auth.challenge_response(ceremony, &binding))
}
/// Finishes a passkey sign-in.
///
/// Public. Verifies the passkey and sets a seven-day session cookie.
#[utoipa::path(post,path="/api/v1/auth/login/finish",operation_id="authLoginFinish",request_body=CeremonyFinish,responses((status=200,body=User)))]
pub(super) async fn login_finish(
    Extension(auth): Extension<Auth>,
    audited: Audited,
    headers: HeaderMap,
    ApiJson(input): ApiJson<CeremonyFinish>,
) -> Result<Response, ApiError> {
    let binding = auth.binding(&headers)?;
    let (user, token) = auth.login_finish(input, binding, audited.request()).await?;
    Ok(auth.session_response(user, Some(token)))
}
/// Starts confirming the browser session with a passkey.
///
/// Sensitive actions, like adding a passkey, need a passkey sign-in within
/// the last 2 minutes and otherwise fail with 403 `reauthentication_required`.
/// This starts a passkey ceremony limited to the signed-in account's
/// passkeys; finishing it makes the current session fresh, then retry the
/// action. Only browser sessions confirm this way: API tokens are refused
/// with 403 `reauthentication_required`. Sets a short-lived ceremony cookie
/// that the finish request must present. Rate limited per client address
/// (429 with `Retry-After`).
#[utoipa::path(post,path="/api/v1/auth/reauthenticate/start",operation_id="authReauthenticateStart",responses((status=200,body=Ceremony),(status=403,response=inline(super::openapi::ReauthenticationResponse))))]
pub(super) async fn reauthenticate_start(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
) -> Result<Response, ApiError> {
    let binding = Secret::generate()?;
    let ceremony = auth
        .reauthenticate_start(&identity, binding.as_str())
        .await?;
    Ok(auth.challenge_response(ceremony, &binding))
}
/// Finishes confirming the browser session with a passkey.
///
/// Verifies the passkey against the ceremony started by the same session in
/// the same browser, and marks that session fresh. It issues no new session
/// and changes nothing else about it.
#[utoipa::path(post,path="/api/v1/auth/reauthenticate/finish",operation_id="authReauthenticateFinish",request_body=CeremonyFinish,responses((status=200,body=Managed)))]
pub(super) async fn reauthenticate_finish(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    headers: HeaderMap,
    ApiJson(input): ApiJson<CeremonyFinish>,
) -> Result<Json<Managed>, ApiError> {
    let binding = auth.binding(&headers)?;
    auth.reauthenticate_finish(input, binding, &identity, audited.request())
        .await?;
    Ok(Json(Managed::default()))
}
/// Signs out.
///
/// Revokes the credential used for this request and clears the session cookie.
#[utoipa::path(post,path="/api/v1/auth/logout",operation_id="authLogout",responses((status=200,body=Managed)))]
pub(super) async fn logout(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
) -> Result<Response, ApiError> {
    auth.logout(&identity, audited.request()).await?;
    let mut response = Json(Managed::default()).into_response();
    set_cookie(&mut response, &auth, AuthCookie::Session, None, 0);
    Ok(response)
}
/// Lists accounts, passkeys, credentials, and open invitations.
///
/// With `accounts:manage`, lists every account and invitation; otherwise only
/// the caller's own account. A scoped credential sees only itself there, and
/// its account with its own grants.
#[utoipa::path(get,path="/api/v1/auth/directory",operation_id="authDirectory",responses((status=200,body=Directory)))]
pub(super) async fn directory(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
) -> Result<Json<Directory>, ApiError> {
    Ok(Json(auth.directory(&identity).await?))
}
/// Applies one account management action as the signed-in user.
///
/// Anyone may manage their own account. Changing other accounts requires
/// `accounts:manage` and every grant the account holds; handing out grants
/// requires holding them (403 `permission_denied` or `permission_exceeded`).
/// Creating tokens, agents, invitations or enrollment links, widening an
/// agent's grants, and handing out `admin`, `accounts:manage`,
/// `system:operate` or `settings:manage`, need a passkey sign-in within the
/// last 2 minutes.
#[utoipa::path(post,path="/api/v1/auth/manage",operation_id="authManage",request_body=Manage,responses((status=200,body=Managed),(status=403,response=inline(super::openapi::ReauthenticationResponse))))]
pub(super) async fn manage(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    audited: Audited,
    ApiJson(input): ApiJson<Manage>,
) -> Response {
    let detail = AuditDetail(input.describe());
    let response = match auth.manage(&identity, audited.request(), input).await {
        Ok(managed) => Json(managed).into_response(),
        Err(error) => ApiError::from(error).into_response(),
    };
    detail.on(response)
}
/// Starts a device sign-in for `piquelctl` or the mobile app.
///
/// Public. Returns a device code to poll with and a user code to approve in a
/// signed-in browser. The optional JSON body's `grants` limit the session,
/// and its `client`, `mobile` or `cli` by default, names it; both are echoed
/// back. Once a `mobile` request is decided, the dashboard opens
/// `piqueld-mobile://auth/return`, without the outcome: poll for it. Bodies
/// over 16 KiB answer 413. Rate limited per client address (429 with
/// `Retry-After`).
#[utoipa::path(post,path="/api/v1/auth/device/start",operation_id="authDeviceStart",request_body=DeviceStartRequest,responses((status=200,body=DeviceStart),ApiErrors<413>))]
pub(super) async fn device_start(
    Extension(auth): Extension<Auth>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<Response, ApiError> {
    let body = super::extract::request_body(body)?;
    let requester = peer.map(|Extension(ConnectInfo(peer))| peer.ip());
    let request = if body.is_empty() {
        DeviceStartRequest::default()
    } else {
        super::extract::decode_json::<DeviceStartRequest>(&body)?
    };
    let start = auth.device_start(requester, request.grants, request.client)?;
    Ok(AuditDetail(request.client.to_string()).on(Json(start)))
}
/// Starts confirming the calling CLI login with a passkey.
///
/// Sensitive actions need a passkey sign-in within the last 2 minutes and
/// otherwise fail with 403 `reauthentication_required`. A CLI login asks
/// here for a device request naming `action`, approved like a sign-in, on the
/// dashboard page `verification_uri_complete`, by its own account. Once
/// approved, polling answers `complete` without a token: the CLI keeps its
/// login, now confirmed, and retries the action. Only CLI logins confirm this
/// way; API tokens are refused with 403 `reauthentication_required`. With a
/// `client` of `mobile`, the dashboard returns to the app once the request is
/// decided. Rate limited per client address (429 with `Retry-After`).
#[utoipa::path(post,path="/api/v1/auth/device/confirm",operation_id="authDeviceConfirm",request_body=DeviceConfirmRequest,responses((status=200,body=DeviceStart),(status=403,response=inline(super::openapi::ReauthenticationResponse))))]
pub(super) async fn device_confirm(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    ApiJson(input): ApiJson<DeviceConfirmRequest>,
) -> Result<Response, ApiError> {
    let requester = peer.map(|Extension(ConnectInfo(peer))| peer.ip());
    let start = auth.device_confirm(&identity, requester, input.action, input.client)?;
    Ok(AuditDetail(input.client.to_string()).on(Json(start)))
}
/// Bodies [`device_start`] accepts: pending logins are kept in memory.
const DEVICE_START_LIMIT_BYTES: usize = 16 * 1024;
/// Bodies the other sign-in and passkey ceremony endpoints accept: most are
/// public, and their JSON, passkey responses included, is small.
const SIGN_IN_LIMIT_BYTES: usize = 64 * 1024;
/// Caps the bodies `routes` accept at `bytes`; larger ones answer 413 while
/// they are read, before anything is buffered beyond it.
fn limit_body<S: Clone + Send + Sync + 'static>(
    (schemas, paths, router): UtoipaMethodRouter<S>,
    bytes: usize,
) -> UtoipaMethodRouter<S> {
    (schemas, paths, router.layer(DefaultBodyLimit::max(bytes)))
}
/// Registers sign-in and passkey ceremony `routes` with the
/// [`SIGN_IN_LIMIT_BYTES`] body limit.
pub(super) fn sign_in_route<S: Clone + Send + Sync + 'static>(
    routes: UtoipaMethodRouter<S>,
) -> UtoipaMethodRouter<S> {
    limit_body(routes, SIGN_IN_LIMIT_BYTES)
}
/// Registers [`device_start`] with its [`DEVICE_START_LIMIT_BYTES`] body
/// limit, marking the body optional in the `OpenAPI` document: older clients
/// send none.
fn device_start_route<S: Clone + Send + Sync + 'static>(
    routes: UtoipaMethodRouter<S>,
) -> UtoipaMethodRouter<S> {
    let (schemas, mut paths, limited) = limit_body(routes, DEVICE_START_LIMIT_BYTES);
    for item in paths.paths.values_mut() {
        if let Some(body) = item
            .post
            .as_mut()
            .and_then(|operation| operation.request_body.as_mut())
        {
            body.required = Some(utoipa::openapi::Required::False);
        }
    }
    (schemas, paths, limited)
}
/// Polls a device sign-in.
///
/// Public. Poll at most every five seconds: the status is
/// `authorization_pending` until approval, `slow_down` when polled too fast,
/// `complete` with a 30-day token exactly once after approval, and `denied`
/// once after denial. Expired, cancelled and unknown codes fail with 401, as
/// does polling again after `complete` or `denied`. An approval whose passkey
/// sign-in is over 2 minutes old by then fails with 403 `reauthentication_required`; sign in again.
#[utoipa::path(post,path="/api/v1/auth/device/poll",operation_id="authDevicePoll",request_body=DevicePoll,responses((status=200,body=DeviceToken),(status=403,response=inline(super::openapi::ReauthenticationResponse))))]
pub(super) async fn device_poll(
    Extension(auth): Extension<Auth>,
    audited: Audited,
    ApiJson(input): ApiJson<DevicePoll>,
) -> Result<Response, ApiError> {
    let token = auth
        .device_poll(&input.device_code, audited.request())
        .await?;
    let signed_in = token
        .user
        .clone()
        .map(|user| super::access::SignedIn(Principal::User(user)));
    let mut response = Json(token).into_response();
    if let Some(signed_in) = signed_in {
        response.extensions_mut().insert(signed_in);
    }
    Ok(response)
}
/// Cancels a device sign-in its client stopped waiting for.
///
/// Public. The request can then no longer be approved, and an approval not
/// yet polled issues nothing. Fails with 400 while a poll that may have
/// issued or confirmed the login hasn't ended the request, and with 401 for
/// expired and unknown codes and those of ended requests, such as a completed
/// one.
#[utoipa::path(post,path="/api/v1/auth/device/cancel",operation_id="authDeviceCancel",request_body=DevicePoll,responses((status=200,body=Managed),ApiErrors<400, 401>))]
pub(super) async fn device_cancel(
    Extension(auth): Extension<Auth>,
    ApiJson(input): ApiJson<DevicePoll>,
) -> Result<Response, ApiError> {
    let client = auth.device_cancel(&input.device_code)?;
    Ok(AuditDetail(client.to_string()).on(Json(Managed::default())))
}
/// Inspects a pending device sign-in.
///
/// Shows the requesting client and address and the remaining lifetime so
/// the user can confirm the request before approving it. A request confirming an existing CLI
/// login names its action and login, and only that login's account sees it.
#[utoipa::path(post,path="/api/v1/auth/device/inspect",operation_id="authDeviceInspect",request_body=DeviceApprove,responses((status=200,body=DeviceRequest)))]
pub(super) async fn device_inspect(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    ApiJson(input): ApiJson<DeviceApprove>,
) -> Result<Json<DeviceRequest>, ApiError> {
    Ok(Json(auth.device_inspect(&input.user_code, &identity)?))
}
/// Approves a pending device sign-in.
///
/// The device's next poll receives a token for the signed-in user, or, for a
/// request confirming an existing CLI login of the same account, marks that
/// login confirmed. Needs a passkey sign-in within the last 2 minutes; the
/// issued or confirmed login counts as signed in when that was.
#[utoipa::path(post,path="/api/v1/auth/device/approve",operation_id="authDeviceApprove",request_body=DeviceApprove,responses((status=200,body=Managed),(status=403,response=inline(super::openapi::ReauthenticationResponse))))]
pub(super) async fn device_approve(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    ApiJson(input): ApiJson<DeviceApprove>,
) -> Response {
    decided(
        "approve",
        &input.user_code,
        auth.device_approve(&input.user_code, &identity),
    )
}
/// Denies a pending device sign-in.
///
/// The device's next poll answers `denied` and ends the request. Needs no
/// recent passkey sign-in. Credentials limited to their own grants, such as
/// API tokens and agents, are refused with 403.
#[utoipa::path(post,path="/api/v1/auth/device/deny",operation_id="authDeviceDeny",request_body=DeviceApprove,responses((status=200,body=Managed),ApiErrors<400>))]
pub(super) async fn device_deny(
    Extension(auth): Extension<Auth>,
    Extension(identity): Extension<Identity>,
    ApiJson(input): ApiJson<DeviceApprove>,
) -> Response {
    decided(
        "deny",
        &input.user_code,
        auth.device_deny(&input.user_code, &identity),
    )
}
/// Answers a `verb` decision on the device request with user code `code`,
/// its audit record naming the decision, the client when it was found, and
/// the code, e.g. `approve mobile "ABCD-EF23"`.
fn decided(verb: &str, code: &str, decided: Result<DeviceClient, AuthError>) -> Response {
    let (client, response) = match decided {
        Ok(client) => (
            format!(" {client}"),
            Json(Managed::default()).into_response(),
        ),
        Err(error) => (String::new(), ApiError::from(error).into_response()),
    };
    AuditDetail(format!("{verb}{client} {code:?}")).on(response)
}

#[cfg(test)]
mod tests {
    use super::{SignInRoutes, SignInRule};
    use std::collections::BTreeSet;

    /// The routes the API declares `rule` on, as `METHOD path`.
    fn declaring(rule: SignInRule) -> BTreeSet<String> {
        let routes = SignInRoutes::build(&super::super::documented_router().into_openapi());
        routes
            .0
            .iter()
            .filter(|(_, rules)| rules.contains(&rule))
            .map(|((path, method), _)| format!("{method} {path}"))
            .collect()
    }

    #[test]
    fn sign_in_starts_are_throttled_and_ceremonies_checked_cross_site() {
        assert_eq!(
            declaring(SignInRule::Throttled),
            BTreeSet::from(
                [
                    "POST /api/v1/auth/device/confirm",
                    "POST /api/v1/auth/device/start",
                    "POST /api/v1/auth/login/operator",
                    "POST /api/v1/auth/login/start",
                    "POST /api/v1/auth/reauthenticate/start",
                    "POST /api/v1/auth/register/start",
                    "POST /api/v1/setup/session",
                ]
                .map(String::from)
            )
        );
        assert_eq!(
            declaring(SignInRule::Ceremony),
            BTreeSet::from(
                [
                    "POST /api/v1/auth/login/finish",
                    "POST /api/v1/auth/login/operator",
                    "POST /api/v1/auth/login/start",
                    "POST /api/v1/auth/register/finish",
                    "POST /api/v1/auth/register/start",
                    "POST /api/v1/setup/session",
                ]
                .map(String::from)
            )
        );
    }
}
