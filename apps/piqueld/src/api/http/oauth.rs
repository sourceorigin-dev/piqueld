//! OAuth for the MCP endpoint. MCP clients discover where to sign in from
//! the protected resource metadata (RFC 9728), which a 401 from the endpoint
//! points them to with `WWW-Authenticate`. The documents name the origin the
//! request came through, the [`Issuer`]: the website's own, or the public MCP
//! hostname's, whose socket serves the endpoint and these documents alone.
use super::{ApiState, Authenticator, UiAssets, gateway_router};
use axum::{
    Extension, Json, Router,
    extract::{FromRequestParts, Request},
    http::{HeaderValue, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use piqueld_core::manifest::Hostname;
use serde::Serialize;
use std::sync::Arc;

/// The MCP endpoint, the protected resource.
pub(super) const MCP_PATH: &str = "/api/v1/mcp";
/// Protected resource metadata for the host's root, which clients fall back
/// to.
const PROTECTED_RESOURCE_PATH: &str = "/.well-known/oauth-protected-resource";
/// Protected resource metadata for the MCP endpoint, where RFC 9728 puts it.
const PROTECTED_RESOURCE_MCP_PATH: &str = "/.well-known/oauth-protected-resource/api/v1/mcp";

/// Every path the public MCP hostname serves: the gateway forwards only
/// these, and the daemon's MCP socket answers any other with 404.
pub const MCP_HOST_PATHS: [&str; 3] = [
    MCP_PATH,
    PROTECTED_RESOURCE_PATH,
    PROTECTED_RESOURCE_MCP_PATH,
];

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

impl FromRequestParts<ApiState> for Issuer {
    type Rejection = std::convert::Infallible;

    /// The issuer the MCP socket attached to the request, else the website's.
    fn from_request_parts(
        parts: &mut Parts,
        state: &ApiState,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        std::future::ready(Ok(parts
            .extensions
            .get::<Self>()
            .cloned()
            .unwrap_or_else(|| Self(state.public_url().into()))))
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

/// The discovery documents, outside the API and its `OpenAPI` document, like
/// `/health`.
pub(super) fn router() -> Router<ApiState> {
    Router::new()
        .route(PROTECTED_RESOURCE_PATH, get(protected_resource))
        .route(PROTECTED_RESOURCE_MCP_PATH, get(protected_resource))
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

/// Middleware answering 404 to every path but [`MCP_HOST_PATHS`].
async fn only_mcp_host_paths(request: Request, next: Next) -> Response {
    if MCP_HOST_PATHS.contains(&request.uri().path()) {
        next.run(request).await
    } else {
        super::ui::not_found()
    }
}

impl ApiState {
    /// Builds the router of the MCP socket, which the gateway forwards the
    /// public MCP `hostname` to: the API without the dashboard, addressed
    /// only as `hostname`, answering only [`MCP_HOST_PATHS`], with each
    /// client's address from `X-Forwarded-For` (see [`gateway_router`]).
    pub fn mcp_router(self, auth: impl Authenticator, hostname: &Hostname) -> Router {
        let router =
            self.web_router_with_hosts(UiAssets::Disabled, auth, vec![hostname.to_string()]);
        gateway_router(router.layer(Extension(Issuer::public(hostname))))
            .layer(middleware::from_fn(only_mcp_host_paths))
    }
}
