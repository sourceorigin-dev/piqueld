//! OAuth for the MCP endpoint. MCP clients discover where to sign in from
//! the protected resource metadata (RFC 9728), which a 401 from the endpoint
//! points them to with `WWW-Authenticate`, then the authorization server
//! metadata (RFC 8414). The documents name the origin the request came
//! through, the [`Issuer`]: the website's own, or the public MCP hostname's,
//! whose socket serves the endpoint, these documents and the authorization
//! server's endpoints alone. The authorization endpoint sends the browser to
//! the dashboard's consent page, whose API is [`consent`]; the token and
//! registration endpoints are in [`endpoints`].
mod consent;
mod endpoints;

use super::{ApiError, ApiState, Authenticator, Slots, UiAssets, gateway_router};
use crate::auth::{
    Identity,
    oauth::{AuthorizationRequest, MCP_PATH},
};
use axum::{
    Extension, Json, Router,
    extract::{FromRequestParts, Request},
    http::{HeaderValue, StatusCode, header, request::Parts},
    middleware::Next,
    response::Response,
    routing::{MethodFilter, get, on_service, post},
};
use piqueld_core::ApiErrorCode;
use piqueld_core::manifest::Hostname;
use serde::Serialize;
use std::sync::Arc;

/// Protected resource metadata for the host's root, which clients fall back
/// to.
const PROTECTED_RESOURCE_PATH: &str = "/.well-known/oauth-protected-resource";
/// Protected resource metadata for the MCP endpoint, where RFC 9728 puts it.
const PROTECTED_RESOURCE_MCP_PATH: &str = "/.well-known/oauth-protected-resource/api/v1/mcp";
/// Authorization server metadata, for an issuer without a path.
const AUTHORIZATION_SERVER_PATH: &str = "/.well-known/oauth-authorization-server";
/// The authorization endpoint, which sends the browser to the consent page.
const AUTHORIZE_PATH: &str = "/oauth/authorize";
/// The token endpoint.
const TOKEN_PATH: &str = "/oauth/token";
/// The dynamic client registration endpoint (RFC 7591).
const REGISTER_PATH: &str = "/oauth/register";
/// The dashboard's consent page, on the website's origin.
const CONSENT_PATH: &str = "/dashboard/oauth/authorize";

/// Most requests the public MCP hostname serves at once; more get 503.
const MCP_HOST_CONCURRENCY: usize = 32;

/// Longest a request to the public MCP hostname may take, its body
/// included; a slower one gets 408, so slow clients can't hold every slot.
const MCP_HOST_TIMEOUT: std::time::Duration = std::time::Duration::from_mins(1);

/// Every route the public MCP hostname serves, by method and path. The
/// daemon's MCP socket has no other route.
const MCP_HOST_ROUTES: [(MethodFilter, &str); 7] = [
    (MethodFilter::POST, MCP_PATH),
    (MethodFilter::GET, PROTECTED_RESOURCE_PATH),
    (MethodFilter::GET, PROTECTED_RESOURCE_MCP_PATH),
    (MethodFilter::GET, AUTHORIZATION_SERVER_PATH),
    (MethodFilter::GET, AUTHORIZE_PATH),
    (MethodFilter::POST, TOKEN_PATH),
    (MethodFilter::POST, REGISTER_PATH),
];

/// The paths of [`MCP_HOST_ROUTES`]: the gateway forwards only these.
pub const MCP_HOST_PATHS: [&str; MCP_HOST_ROUTES.len()] = {
    let mut paths = [""; MCP_HOST_ROUTES.len()];
    let mut index = 0;
    while index < paths.len() {
        paths[index] = MCP_HOST_ROUTES[index].1;
        index += 1;
    }
    paths
};

/// The origin, without a trailing slash, that a request reached the daemon
/// through and that names the MCP resource and its authorization server:
/// `https://<ingress.mcp_hostname>` on the MCP socket, and the website's
/// origin, `auth.public_url`, on every other listener.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Issuer(Arc<str>);

impl Issuer {
    /// The issuer of the public MCP `hostname`.
    fn public(hostname: &Hostname) -> Self {
        Self(format!("https://{hostname}").into())
    }

    /// The website's issuer, its origin.
    fn website(state: &ApiState) -> Self {
        Self(state.public_url().into())
    }

    /// The MCP endpoint's URL on every origin `state` serves it on: the
    /// website's first, then the public MCP hostname's.
    fn resources(state: &ApiState) -> Vec<String> {
        let public = state.mcp_hostname().map(Self::public);
        std::iter::once(Self::website(state))
            .chain(public)
            .map(|issuer| issuer.resource())
            .collect()
    }

    /// The absolute URL of `path` on this origin.
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.0)
    }

    /// The MCP endpoint's URL, the resource tokens are issued for.
    pub(super) fn resource(&self) -> String {
        self.url(MCP_PATH)
    }

    /// The URL of the MCP endpoint's protected resource metadata.
    fn resource_metadata(&self) -> String {
        self.url(PROTECTED_RESOURCE_MCP_PATH)
    }

    /// The `WWW-Authenticate` value of the MCP endpoint's 401s, which points
    /// clients at its protected resource metadata.
    fn challenge(&self) -> Option<HeaderValue> {
        let value = format!("Bearer resource_metadata=\"{}\"", self.resource_metadata());
        HeaderValue::from_str(&value).ok()
    }
}

impl Issuer {
    /// The issuer the MCP socket attached to a request with `extensions`,
    /// else the website's.
    fn of(extensions: &http::Extensions, state: &ApiState) -> Self {
        extensions
            .get::<Self>()
            .cloned()
            .unwrap_or_else(|| Self::website(state))
    }

    /// Admits `identity` to `request`, unless it is an OAuth access token
    /// used anywhere but the MCP endpoint it was issued for, on the origin
    /// that names it, or any other credential used on the public MCP
    /// hostname. The requests the endpoint's tools make are admitted.
    ///
    /// # Errors
    /// 401 `token_audience_mismatch` otherwise.
    pub(super) fn admits(
        identity: &Identity,
        request: &Request,
        state: &ApiState,
    ) -> Result<(), ApiError> {
        if request.extensions().get::<super::mcp::McpTool>().is_some() {
            return Ok(());
        }
        let public = request.extensions().get::<Self>();
        let refusal = match (identity.oauth.as_ref().map(|token| &token.resource), public) {
            (None, None) => return Ok(()),
            (None, Some(issuer)) => format!(
                "Only access tokens from OAuth sign-in work on {}; other credentials work on the website's address",
                issuer.0
            ),
            (Some(resource), _)
                if request.uri().path() == MCP_PATH
                    && *resource == Self::of(request.extensions(), state).resource() =>
            {
                return Ok(());
            }
            (Some(resource), _) => {
                format!("This OAuth access token is only valid on the MCP endpoint {resource}")
            }
        };
        Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            ApiErrorCode::TokenAudienceMismatch,
            refusal,
        ))
    }
}

impl FromRequestParts<ApiState> for Issuer {
    type Rejection = std::convert::Infallible;

    /// The issuer the MCP socket attached to the request, else the website's.
    fn from_request_parts(
        parts: &mut Parts,
        state: &ApiState,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        std::future::ready(Ok(Self::of(&parts.extensions, state)))
    }
}

/// Protected resource metadata (RFC 9728) of the MCP endpoint.
#[derive(Serialize)]
struct ProtectedResource {
    /// The MCP endpoint's URL on the requested origin.
    resource: String,
    /// Authorization servers that issue its tokens, the origin's issuer
    /// first.
    authorization_servers: [String; 1],
    /// How tokens are sent: in the `Authorization` header.
    bearer_methods_supported: [&'static str; 1],
    /// The resource's name, for people.
    resource_name: &'static str,
}

/// Serves the MCP endpoint's protected resource metadata, for the origin the
/// request came through.
async fn protected_resource(issuer: Issuer) -> Json<ProtectedResource> {
    Json(ProtectedResource {
        resource: issuer.resource(),
        authorization_servers: [issuer.0.to_string()],
        bearer_methods_supported: ["header"],
        resource_name: "piqueld",
    })
}

/// Authorization server metadata (RFC 8414): the authorization code flow
/// with PKCE S256, for public clients registered by Client ID Metadata
/// Documents or by themselves (RFC 7591).
#[derive(Serialize)]
struct AuthorizationServer {
    /// The issuer, the requested origin.
    issuer: String,
    /// Whether approval and denial callbacks include the issuer (RFC 9207).
    authorization_response_iss_parameter_supported: bool,
    /// Where the browser starts.
    authorization_endpoint: String,
    /// Where codes and refresh tokens are exchanged.
    token_endpoint: String,
    /// Where clients without a metadata document register themselves.
    registration_endpoint: String,
    /// `code`.
    response_types_supported: [&'static str; 1],
    /// `authorization_code` and `refresh_token`.
    grant_types_supported: [&'static str; 2],
    /// `S256`.
    code_challenge_methods_supported: [&'static str; 1],
    /// `none`: clients don't authenticate.
    token_endpoint_auth_methods_supported: [&'static str; 1],
    /// Client IDs are metadata document URLs.
    client_id_metadata_document_supported: bool,
}

/// Serves the authorization server metadata of the origin the request came
/// through.
async fn authorization_server(issuer: Issuer) -> Json<AuthorizationServer> {
    let authorization_response_iss_parameter_supported =
        AuthorizationRequest::response_issuer(&issuer.resource()).is_some();
    Json(AuthorizationServer {
        authorization_endpoint: issuer.url(AUTHORIZE_PATH),
        token_endpoint: issuer.url(TOKEN_PATH),
        registration_endpoint: issuer.url(REGISTER_PATH),
        issuer: issuer.0.to_string(),
        authorization_response_iss_parameter_supported,
        response_types_supported: ["code"],
        grant_types_supported: ["authorization_code", "refresh_token"],
        code_challenge_methods_supported: ["S256"],
        token_endpoint_auth_methods_supported: ["none"],
        client_id_metadata_document_supported: true,
    })
}

/// The discovery documents and the authorization server's endpoints,
/// outside the API and its `OpenAPI` document, like `/health`. The token
/// and registration endpoints' responses are never cached.
pub(super) fn router() -> Router<ApiState> {
    let uncached = Router::new()
        .route(TOKEN_PATH, post(endpoints::token))
        .route(REGISTER_PATH, post(endpoints::register))
        .layer(axum::middleware::map_response(
            async |mut response: Response| {
                let no_store = HeaderValue::from_static("no-store");
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, no_store);
                response
            },
        ));
    Router::new()
        .route(PROTECTED_RESOURCE_PATH, get(protected_resource))
        .route(PROTECTED_RESOURCE_MCP_PATH, get(protected_resource))
        .route(AUTHORIZATION_SERVER_PATH, get(authorization_server))
        .route(AUTHORIZE_PATH, get(endpoints::authorize))
        .merge(uncached)
}

/// The consent page's API, documented like the rest of the API.
pub(super) fn api_router() -> utoipa_axum::router::OpenApiRouter<ApiState> {
    utoipa_axum::router::OpenApiRouter::new()
        .routes(authenticated!(consent::client))
        .routes(authenticated!(consent::approve))
}

/// Middleware adding `WWW-Authenticate: Bearer resource_metadata="<URL>"` to
/// every 401 of the MCP endpoint, so MCP clients find where to sign in.
pub(super) async fn challenge(issuer: Issuer, request: Request, next: Next) -> Response {
    let mcp = request.uri().path() == MCP_PATH;
    let mut response = next.run(request).await;
    if mcp
        && response.status() == StatusCode::UNAUTHORIZED
        && let Some(value) = issuer.challenge()
    {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, value);
    }
    response
}

impl ApiState {
    /// Builds the router of the MCP socket, which the gateway forwards the
    /// public MCP `hostname` to. It has [`MCP_HOST_ROUTES`] alone, each
    /// handed to the API without the dashboard, addressed only as
    /// `hostname`; any other path gets 404, and another method 405. It
    /// serves at most [`MCP_HOST_CONCURRENCY`] requests at once, each within
    /// [`MCP_HOST_TIMEOUT`], body included, and takes
    /// each client's address from `X-Forwarded-For` (see
    /// [`gateway_router`]). Tool calls go through the whole API.
    pub fn mcp_router(self, auth: impl Authenticator, hostname: &Hostname) -> Router {
        let api = self
            .web_router_with_hosts(UiAssets::Disabled, auth, vec![hostname.to_string()])
            .layer(Extension(Issuer::public(hostname)));
        let router = MCP_HOST_ROUTES
            .iter()
            .fold(Router::new(), |router, &(method, path)| {
                router.route(path, on_service(method, api.clone()))
            })
            .fallback(|| async { super::ui::not_found() });
        Slots::new(MCP_HOST_CONCURRENCY, MCP_HOST_TIMEOUT).limit(gateway_router(router))
    }
}
