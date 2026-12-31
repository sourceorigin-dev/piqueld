//! The MCP endpoint, `POST /api/v1/mcp`: stateless Streamable HTTP for
//! agents. Each tool is one API operation (see [`McpTool`]). A call sends
//! that operation's request through the finished API router with the
//! agent's credential and connection, so authentication, access checks,
//! 404s for hidden targets, tailnet binding and audit records apply exactly
//! as to any API request. Only agent credentials may call the endpoint.
mod resources;
mod subscriptions;
mod tools;

use super::{ApiError, ApiState, JSON, UnixPeer, UnixSocket, openapi::ApiErrors};
use crate::auth::Identity;
use axum::{
    Extension, Router,
    body::Body,
    extract::{ConnectInfo, Request},
    response::{IntoResponse, Response},
};
use http::{StatusCode, header, request::Parts};
use http_body_util::BodyExt as _;
use piqueld_core::{ApiErrorCode, auth::CredentialKind, tailnet::TailnetPeer};
use piqueld_store::Visibility;
use resources::{Feed, History};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        InitializeRequestParams, InitializeResult, ListResourceTemplatesResult,
        ListResourcesResult, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams,
        ReadResourceResponse, ReadResourceResult, ResourceContents, ServerCapabilities,
        ServerConfig, SubscriptionFilter, Tool,
    },
    service::{MaybeSendFuture, RequestContext, SubscriptionContext},
    transport::{
        StreamableHttpServerConfig, StreamableHttpService,
        streamable_http_server::session::never::NeverSessionManager,
    },
};
use serde_json::Value;
use std::{net::SocketAddr, sync::Arc};
use tools::{Call, Catalog, Resolved};
use tower::ServiceExt as _;

pub(super) use tools::McpTool;

/// The MCP service the endpoint hands requests to. Every request of the
/// API router carries it as an extension; the router its tool calls go
/// through carries none, so a tool call never reaches the endpoint again.
#[derive(Clone)]
pub(super) struct Endpoint {
    /// Every tool, resolved against the API.
    catalog: Arc<Catalog>,
    /// Records the MCP client an agent connects with.
    state: ApiState,
    /// The finished API router, without the endpoint.
    api: Router,
}

impl Endpoint {
    /// Resolves tools against `document` for dispatch to the finished API router.
    pub(super) fn new(document: &utoipa::openapi::OpenApi, state: ApiState, api: Router) -> Self {
        Self {
            catalog: Arc::new(Catalog::build(document)),
            state,
            api,
        }
    }

    /// Binds the agent's grants before the SDK acknowledges any subscriptions.
    fn service(
        self,
        subscription: Option<SubscriptionAccess>,
    ) -> StreamableHttpService<Server, NeverSessionManager> {
        let server = Server {
            endpoint: self,
            subscription,
        };
        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_max_request_body_bytes(piqueld_core::api::MAX_REQUEST_BODY_BYTES)
            .disable_allowed_hosts()
            .disable_allowed_origins();
        StreamableHttpService::new(
            move || Ok(server.clone()),
            Arc::new(NeverSessionManager::default()),
            config,
        )
    }
}

/// Serves MCP to agents.
///
/// Stateless Streamable HTTP: each JSON-RPC message is one `POST`, answered
/// with JSON, except for `subscriptions/listen` which streams server-sent
/// events. Notifications get 202. Its tools call this API as the
/// agent, with its grants, so they see and change only what the agent may;
/// `tools/list` lists only those the agent's grants could ever allow.
/// Credentials other than agents get 403 `agent_required`. Rejections by
/// the MCP transport itself, such as a missing `Accept`, are plain text.
#[utoipa::path(
    post,
    path = "/api/v1/mcp",
    operation_id = "mcp",
    summary = "Call tools, read resources or listen for updates as an agent",
    request_body(content = Object, description = "A JSON-RPC message", content_type = "application/json"),
    responses(
        (status = 200, description = "JSON-RPC response or subscription stream", content((Object = "application/json"), (String = "text/event-stream"))),
        (status = 202, description = "A notification was accepted"),
        ApiErrors<403>,
    )
)]
pub(super) async fn serve(
    Extension(endpoint): Extension<Endpoint>,
    Extension(identity): Extension<Identity>,
    request: Request,
) -> Response {
    if identity.kind() != Some(CredentialKind::Agent) {
        return ApiError::new(
            StatusCode::FORBIDDEN,
            ApiErrorCode::AgentRequired,
            "The MCP endpoint is for agents: authenticate with an agent's token",
        )
        .into_response();
    }
    let subscription = if request
        .headers()
        .get("mcp-method")
        .is_some_and(|method| method == "subscriptions/listen")
        && let Ok(visible) = Visibility::of(&identity.grants)
    {
        match endpoint.state.history_bounds().await {
            Ok(bounds) => Some(SubscriptionAccess { visible, bounds }),
            Err(error) => return ApiError::from(error).into_response(),
        }
    } else {
        None
    };
    endpoint
        .service(subscription)
        .handle(request)
        .await
        .map(Body::new)
}

/// A stateless server with the caller's scope for subscription negotiation.
#[derive(Clone)]
struct Server {
    /// Shared router and catalog.
    endpoint: Endpoint,
    /// Initial visibility and cursor bounds for the synchronous subscription filter.
    subscription: Option<SubscriptionAccess>,
}

/// Request snapshot taken before the SDK acknowledges any URIs.
#[derive(Clone)]
struct SubscriptionAccess {
    /// What this agent may read.
    visible: Visibility,
    /// Which positions the daemon has issued.
    bounds: piqueld_store::HistoryBounds,
}

/// Copies each extension of the listed types the outer request carries into
/// the inner one.
macro_rules! copy_extensions {
    ($from:expr => $to:expr; $($extension:ty),+ $(,)?) => {
        $(if let Some(extension) = $from.get::<$extension>() {
            $to.insert(extension.clone());
        })+
    };
}

impl Server {
    /// What agents read when they connect.
    const INSTRUCTIONS: &str = "piqueld deploys applications to Docker Swarm. Tools are filtered by your effective grants. Use get_effective_grants to see your configured access limited by your owner's current permissions. Each call checks the target application. A 404 can mean missing or hidden. Use list_applications for application and environment IDs, list_previews for preview IDs. Zero visible applications does not mean the installation is empty or unconfigured. Check your apps:read scope before drawing conclusions. Follow every returned operation with get_operation. For ongoing alerts, suggest piqueld Notifications (Slack, Discord or JSON webhooks). Setup requires notifications:manage, which agents cannot hold. Monitor host outages externally. Only suggest subscribing to piqueld://incidents if server/discover advertises resources.subscribe. Application incidents require events:read and daemon incidents require system:read. Updates carry only a URI. The client must read the resource and start a turn to investigate.";
    /// Characters of an MCP client's name and version kept.
    const CLIENT_LIMIT: usize = 128;

    /// The HTTP request an MCP request arrived in.
    fn parts(context: &RequestContext<RoleServer>) -> Result<&Parts, ErrorData> {
        context
            .extensions
            .get::<Parts>()
            .ok_or_else(|| ErrorData::internal_error("the MCP request has no HTTP request", None))
    }

    /// The agent that sent `parts`.
    fn identity(parts: &Parts) -> Result<&Identity, ErrorData> {
        parts
            .extensions
            .get::<Identity>()
            .ok_or_else(|| ErrorData::internal_error("the MCP request is not authenticated", None))
    }

    /// Sends `call` of `resolved` through the API router as the sender of
    /// `outer`: with its `Authorization` and `Host` headers and its
    /// connection's extensions, which the API's layers read to authenticate
    /// it, check tailnet bindings and audit it. The tool rides along for the
    /// audit trail.
    async fn dispatch(&self, resolved: &Resolved, call: Call, outer: &Parts) -> Response {
        let mut builder = Request::builder()
            .method(resolved.method.clone())
            .uri(call.uri);
        for name in [header::AUTHORIZATION, header::HOST] {
            if let Some(value) = outer.headers.get(&name) {
                builder = builder.header(name, value);
            }
        }
        if let Some(key) = call.idempotency_key {
            builder = builder.header(super::extract::IDEMPOTENCY_KEY, key);
        }
        let body = match call.body {
            Some(body) => {
                builder = builder.header(header::CONTENT_TYPE, JSON);
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let mut request = match builder.body(body) {
            Ok(request) => request,
            Err(error) => {
                log_error!(ERROR, error, "an MCP tool call built no request");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        };
        let extensions = request.extensions_mut();
        copy_extensions!(outer.extensions => extensions;
            ConnectInfo<SocketAddr>,
            ConnectInfo<UnixPeer>,
            UnixSocket,
            Arc<dyn crate::tailnet::TailnetLookup>,
            TailnetPeer,
        );
        extensions.insert(resolved.tool);
        self.endpoint
            .api
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|never| match never {})
    }

    /// The tool result of an API `response`: its body as text, and as
    /// structured content when it is a JSON object, an error unless the
    /// status is a success.
    async fn result(response: Response) -> CallToolResult {
        let status = response.status();
        let body = match response.into_body().collect().await {
            Ok(body) => body.to_bytes(),
            Err(error) => {
                let text = format!("the API response could not be read: {error}");
                return CallToolResult::error(vec![ContentBlock::text(text)]);
            }
        };
        let content = vec![ContentBlock::text(String::from_utf8_lossy(&body))];
        let mut result = if status.is_success() {
            CallToolResult::success(content)
        } else {
            CallToolResult::error(content)
        };
        result.structured_content = serde_json::from_slice::<Value>(&body)
            .ok()
            .filter(Value::is_object);
        result
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_resources_subscribe()
                .build(),
        )
        .with_server_info(Implementation::new("piqueld", env!("CARGO_PKG_VERSION")))
        .with_instructions(Self::INSTRUCTIONS)
    }

    /// Lists the history views this agent can read.
    fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListResourcesResult, ErrorData>> + MaybeSendFuture + '_ {
        std::future::ready(Feed::available(&context).map(|feeds| {
            ListResourcesResult::with_all_items(feeds.iter().map(Feed::resource).collect())
        }))
    }

    /// Lists their filter and pagination parameters.
    fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListResourceTemplatesResult, ErrorData>> + MaybeSendFuture + '_
    {
        std::future::ready(Feed::available(&context).map(|feeds| {
            ListResourceTemplatesResult::with_all_items(feeds.iter().map(Feed::template).collect())
        }))
    }

    /// Returns one JSON page as MCP text content.
    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let identity = Self::identity(Self::parts(&context)?)?;
        let page = History::parse(&request.uri)?
            .read(&self.endpoint.state, identity)
            .await?;
        let text = serde_json::to_string(&page).map_err(|error| {
            log_error!(ERROR, error, "could not encode MCP history");
            ErrorData::internal_error("History unavailable", None)
        })?;
        Ok(ReadResourceResult::new(vec![
            ResourceContents::text(text, request.uri).with_mime_type(JSON),
        ])
        .into())
    }

    /// Accepts only bounded, readable history selections.
    fn accepted_subscription_filter(
        &self,
        requested: &SubscriptionFilter,
    ) -> Option<SubscriptionFilter> {
        Some(self.accepted_history(requested))
    }

    /// Follows the acknowledged resource URIs until the HTTP stream closes.
    async fn listen(&self, context: SubscriptionContext) -> Result<(), ErrorData> {
        tokio::select! {
            () = context.cancelled() => Ok(()),
            result = self.follow_history(&context) => result,
        }
    }

    /// Records the MCP client on the agent's credential, then negotiates.
    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, ErrorData> {
        let parts = Self::parts(&context)?;
        if let Some(credential) = Self::identity(parts)?.credential_id() {
            let client = &request.client_info;
            let name: String = client.name.chars().take(Self::CLIENT_LIMIT).collect();
            let version: String = client.version.chars().take(Self::CLIENT_LIMIT).collect();
            if let Err(error) = self
                .endpoint
                .state
                .note_agent_client(credential, &name, &version)
                .await
            {
                log_error!(WARN, error, "the agent's MCP client could not be recorded");
            }
        }
        context.peer.set_peer_info(request.clone());
        let mut initialized = self.negotiate_initialize(&request)?;
        if let Some(resources) = &mut initialized.capabilities.resources {
            resources.subscribe = None;
        }
        Ok(initialized)
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, ErrorData>> + MaybeSendFuture + '_ {
        let tools = Self::parts(&context)
            .and_then(Self::identity)
            .map(|identity| {
                let offered = self.endpoint.catalog.offered_to(&identity.grants);
                ListToolsResult::with_all_items(
                    offered
                        .map(|resolved| resolved.definition.clone())
                        .collect(),
                )
            });
        std::future::ready(tools)
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.endpoint
            .catalog
            .get(name)
            .map(|resolved| resolved.definition.clone())
    }

    /// Calls the tool's API operation as the agent. Arguments that make no
    /// request are a tool error, so the agent can correct them.
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let parts = Self::parts(&context)?;
        let resolved = self.endpoint.catalog.get(&request.name).ok_or_else(|| {
            ErrorData::invalid_params(format!("unknown tool `{}`", request.name), None)
        })?;
        let call = match resolved.call(request.arguments.unwrap_or_default()) {
            Ok(call) => call,
            Err(error) => {
                let explanation = vec![ContentBlock::text(error.to_string())];
                return Ok(CallToolResult::error(explanation).into());
            }
        };
        let response = self.dispatch(resolved, call, parts).await;
        Ok(Self::result(response).await.into())
    }
}
