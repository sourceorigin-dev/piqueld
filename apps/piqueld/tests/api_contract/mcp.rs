//! The MCP endpoint: agents call API operations as tools, with the API's own
//! access checks and audit trail.
use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

/// Tokens for an administrator and an agent with `permissions` on `blog`.
async fn agent<const N: usize>(f: &GrantFixture, permissions: [&str; N]) -> (String, String) {
    let database = database(&f.temp);
    let owner = seed_account(&database, "owner", &[("admin", None)]).await;
    sign_in_with_passkey(&database, "owner").await;
    let grants =
        permissions.map(|permission| json!({"permission": permission, "applications": [f.blog]}));
    let create = json!({
        "action": "create_agent",
        "grants": grants.as_slice(),
        "name": "claude",
        "days": 1,
    });
    let (status, managed) = f
        .router
        .call(&owner, "POST", "/api/v1/auth/manage", create)
        .await;
    assert_eq!(status, 200, "{managed}");
    let token = managed["token"].as_str().expect("the agent has a token");
    (owner, token.to_owned())
}

/// Sends the JSON-RPC `message` to the MCP endpoint on `host` as bearer
/// `token`.
async fn mcp(router: &axum::Router, host: &str, token: &str, message: &Value) -> Received {
    router.send(mcp_request(host, token, message)).await
}

/// Builds a stateless JSON-RPC request with both response types.
fn mcp_request(host: &str, token: &str, message: &Value) -> Request<Body> {
    Request::post("/api/v1/mcp")
        .header("host", host)
        .header("x-forwarded-for", "160.79.104.10")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(Body::from(message.to_string()))
        .expect("the MCP request builds")
}

/// A `tools/call` of `name` with `arguments`.
fn call(name: &str, arguments: &Value) -> Value {
    json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": name, "arguments": arguments},
    })
}

/// The tools offered to the agent with `token`.
async fn listed_tools(f: &GrantFixture, token: &str) -> Value {
    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
    let mut listed = mcp(&f.router, "localhost", token, &list).await.json();
    listed["result"]["tools"].take()
}

/// An agent connects, sees only the tools its grants could allow, and calls
/// them exactly as the API would answer it: a hidden application is the same
/// 404, recorded in the audit trail with the tool behind it.
#[tokio::test]
async fn agents_call_api_operations_as_tools_within_their_grants() {
    let f = GrantFixture::new().await;
    let (owner, token) = agent(&f, ["apps:read", "previews:deploy", "previews:delete"]).await;
    let initialize = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "claude-code", "version": "2.1.0"},
        },
    });
    let reply = mcp(&f.router, "localhost", &token, &initialize).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json()["result"]["serverInfo"]["name"], "piqueld");
    let (_, directory) = f
        .router
        .call(&owner, "GET", "/api/v1/auth/directory", Value::Null)
        .await;
    let credentials = directory["credentials"].as_array().expect("credentials");
    let agent = credentials
        .iter()
        .find(|credential| credential["kind"] == "agent")
        .expect("the agent is listed");
    assert_eq!(
        (&agent["client_name"], &agent["client_version"]),
        (&json!("claude-code"), &json!("2.1.0"))
    );

    let tools = listed_tools(&f, &token).await;
    let names: Vec<_> = tools
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tools are named"))
        .collect();
    for offered in [
        "list_applications",
        "get_application",
        "get_environment_logs",
        "list_builds",
        "get_build_logs",
        "get_effective_grants",
        "get_system_status",
        "plan_promotion",
        "create_preview",
        "deploy_preview",
        "delete_preview",
    ] {
        assert!(
            names.contains(&offered),
            "{offered} is missing from {names:?}"
        );
    }
    for withheld in [
        "get_addresses",
        "get_tailscale",
        "get_github",
        "check_github_app",
        "list_events",
        "get_diagnostic",
        "apply_application",
        "plan_application",
        "deploy_environment",
        "promote_environment",
        "reconcile_environment",
        "start_environment",
        "stop_environment",
    ] {
        assert!(!names.contains(&withheld), "{withheld} is listed");
    }

    for (tool, path) in [
        ("get_effective_grants", "/api/v1/auth/me"),
        ("get_system_status", "/api/v1/system/status"),
    ] {
        let (status, direct) = f.router.call(&token, "GET", path, Value::Null).await;
        assert_eq!(status, 200);
        let reply = mcp(&f.router, "localhost", &token, &call(tool, &json!({})))
            .await
            .json();
        assert_eq!(reply["result"]["structuredContent"], direct);
    }

    for (application, success) in [(&f.blog, true), (&f.shop, false)] {
        let uri = format!("/api/v1/applications/{application}");
        let (status, direct) = f.router.call(&token, "GET", &uri, Value::Null).await;
        assert_eq!(status == 200, success);
        let message = call("get_application", &json!({"id": application}));
        let result = mcp(&f.router, "localhost", &token, &message).await.json()["result"].clone();
        assert_eq!(result["isError"], !success, "{result}");
        let structured = &result["structuredContent"];
        if success {
            assert_eq!(structured, &direct);
        } else {
            assert_eq!(structured["code"], "not_found");
            assert_eq!(structured["message"], direct["message"]);
        }
    }

    let audited = written_until(&f.state, async || {
        let (_, trail) = f
            .router
            .call(&f.auditor, "GET", "/api/v1/audit", Value::Null)
            .await;
        let items = trail["data"]["items"].as_array()?;
        let event = |name: &str| items.iter().find(|event| event["tool"] == name).cloned();
        Some((event("get_effective_grants")?, event("get_application")?))
    });
    let (checked, refused) = tokio::time::timeout(Duration::from_secs(10), audited)
        .await
        .expect("both tool calls are audited");
    assert_eq!(checked["credential_id"], agent["id"]);
    assert_eq!(checked["outcome"], "allowed");
    assert_eq!(checked["status"], 200);
    assert_eq!(refused["action"], "GET /api/v1/applications/{id}");
    assert_eq!(refused["outcome"], "denied");
    assert_eq!(refused["credential_kind"], "agent");
}

/// Retrying a lost apply response returns the original deployments. Changed
/// input conflicts with the receipt, and fresh work checks the generation.
#[tokio::test]
async fn retrying_an_apply_replays_its_operations() {
    let f = GrantFixture::new().await;
    let (_, token) = agent(&f, ["apps:read", "apps:write", "apps:deploy"]).await;
    let listed = listed_tools(&f, &token).await;
    let tools = listed.as_array().expect("tools");
    for name in ["plan_application", "plan_promotion", "apply_application"] {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == name)
            .expect("tool");
        let plan = name != "apply_application";
        let hints = &tool["annotations"];
        assert_eq!(hints["readOnlyHint"], plan, "{name}");
        assert_eq!(hints["destructiveHint"], !plan, "{name}");
        assert_eq!(hints["openWorldHint"], !plan, "{name}");
        if !plan {
            assert_eq!(hints["idempotentHint"], false);
        }
        let properties = &tool["inputSchema"]["properties"];
        assert_eq!(properties.get("idempotency_key").is_some(), !plan, "{name}");
    }
    let mut manifest = manifest();
    manifest.metadata.name = "blog".into();
    manifest.spec.services[0].replicas = 2.into();
    let mut args = json!({
        "body": {"manifest": manifest, "expected_application_id": f.blog, "expected_generation": 1},
        "deploy": true, "idempotency_key": "blog-update",
    });
    let apply = async |args: &Value| {
        let request = call("apply_application", args);
        mcp(&f.router, "localhost", &token, &request).await.json()["result"].clone()
    };
    let accepted = apply(&args).await;
    assert_eq!(accepted["isError"], false, "{accepted}");
    assert!(accepted["structuredContent"]["data"]["operation_ids"][0].is_string());
    assert_eq!(
        apply(&args).await["structuredContent"],
        accepted["structuredContent"]
    );

    args["deploy"] = false.into();
    let conflict = apply(&args).await;
    assert_eq!(
        conflict["structuredContent"]["code"], "request_id_conflict",
        "{conflict}"
    );
    args["idempotency_key"] = "new-work".into();
    let stale = apply(&args).await;
    assert_eq!(
        stale["structuredContent"]["code"], "generation_conflict",
        "{stale}"
    );
}

/// Narrowing access removes other applications from both totals and changes.
/// Missing and stale observations contribute no replicas.
#[tokio::test]
async fn overview_scopes_replica_observations_and_active_changes_together() {
    let f = GrantFixture::new().await;
    let (owner, token) = agent(&f, ["apps:read"]).await;
    for name in ["notes", "news", "docs"] {
        let mut input = manifest();
        input.metadata.name = name.into();
        save(&f.state, input).await;
    }
    f.environment(&f.shop, "staging").await;
    for application in [&f.blog, &f.shop] {
        f.environment(application, "feature").await;
        let change = piqueld::api::Mutation::Deploy {
            id: production(&f.state, application).await,
            revision: None,
            rebuild: false,
        };
        f.state
            .accept(Daemon, change, None, true, None)
            .await
            .expect("request refresh");
    }
    let mut db = sqlite::connect(&database(&f.temp)).await;
    sqlx::query("UPDATE environments SET kind='preview',branch='feature' WHERE name='feature'")
        .execute(&mut db)
        .await
        .expect("mark both previews");
    sqlx::query("UPDATE environment_status SET healthy_replicas=3,desired_replicas=3,health_observed_at_ms=?1")
        .bind(piqueld_store::now_ms()).execute(&mut db).await.expect("record samples");
    let (status, full) = f
        .router
        .call(&owner, "GET", "/api/v1/overview", Value::Null)
        .await;
    assert_eq!(status, 200, "{full}");
    let full = &full["data"];
    assert_eq!(full["applications"], 5);
    assert_eq!(full["environments"], 6);
    assert_eq!(full["previews"], 2);
    assert_eq!(full["active_count"], 2);
    assert_eq!(full["healthy_replicas"], 24);
    assert_eq!(full["desired_replicas"], 24);

    let read = call("get_overview", &json!({}));
    let reply = mcp(&f.router, "localhost", &token, &read).await.json();
    let scoped = &reply["result"]["structuredContent"]["data"];
    assert_eq!(scoped["applications"], 1, "{reply}");
    assert_eq!(scoped["environments"], 1);
    assert_eq!(scoped["previews"], 1);
    assert_eq!(scoped["healthy_replicas"], 6);
    assert_eq!(scoped["desired_replicas"], 6);
    assert_eq!(scoped["active_count"], 1);
    assert_eq!(scoped["active"][0]["application_id"], f.blog);
    assert_eq!(scoped["active"][0]["kind"], "refresh");
    assert!(!reply.to_string().contains(&f.shop));

    sqlx::query("UPDATE environment_status SET health_observed_at_ms=0,healthy_replicas=NULL,desired_replicas=NULL WHERE environment_id=?1")
        .bind(&f.blog_production).execute(&mut db).await.expect("clear one sample");
    sqlx::query("UPDATE environment_status SET health_observed_at_ms=0")
        .execute(&mut db)
        .await
        .expect("age the remaining samples");
    let reply = mcp(&f.router, "localhost", &token, &read).await.json();
    let stale = &reply["result"]["structuredContent"]["data"];
    assert_eq!(stale["missing_observations"], 1);
    assert_eq!(stale["stale_observations"], 1);
    assert_eq!(stale["problem_count"], 1);
    assert_eq!(stale["problems"][0]["kind"], "stale");
    assert_eq!(stale["problems"][0]["preview"], true);
    assert_eq!(stale["healthy_replicas"], Value::Null);
}

/// A recovered runtime can still be serving an earlier deployment.
#[tokio::test]
async fn overview_keeps_failed_targets_until_their_own_replacement_succeeds() {
    use piqueld_core::{
        OperationState::{Failed, Requested, Running, Succeeded},
        access::Scope,
        observability::DiagnosticCode,
    };
    let f = GrantFixture::new().await;
    let (_, token) = agent(&f, ["apps:read"]).await;
    let blog = production(&f.state, &f.blog).await;
    let shop = production(&f.state, &f.shop).await;
    let deploy = async |id: &piqueld_core::EnvironmentId,
                        failure: Option<piqueld_store::OperationFailure>| {
        let op = f
            .store
            .request_deploy(id, None)
            .await
            .expect("request deployment");
        f.store
            .transition_operation(&op.id, Requested, Running, None)
            .await
            .expect("start");
        let state = if failure.is_some() { Failed } else { Succeeded };
        f.store
            .transition_operation(&op.id, Running, state, failure.as_ref())
            .await
            .expect("finish");
        op.id
    };
    for id in [&blog, &shop] {
        deploy(id, None).await;
        deploy(
            id,
            Some(piqueld_store::OperationFailure::new(
                DiagnosticCode::ImageResolutionRejected,
                "image unavailable",
            )),
        )
        .await;
    }
    let mut db = sqlite::connect(&database(&f.temp)).await;
    sqlx::query("UPDATE environment_status SET healthy_replicas=0,desired_replicas=1,health_observed_at_ms=?1,runtime_health='degraded'")
        .bind(piqueld_store::now_ms()).execute(&mut db).await.expect("observe degradation");
    let overview = async || f.store.overview(&Scope::All).await.expect("overview");
    assert_eq!(overview().await.problem_count, 4);
    sqlx::query("UPDATE environment_status SET healthy_replicas=1,runtime_health='ready'")
        .execute(&mut db)
        .await
        .expect("recover");
    assert_eq!(overview().await.problem_count, 2);
    let read = call("get_overview", &json!({}));
    let reply = mcp(&f.router, "localhost", &token, &read).await.json();
    let scoped = &reply["result"]["structuredContent"]["data"];
    assert_eq!(scoped["problem_count"], 1, "{reply}");
    assert_eq!(scoped["problems"][0]["reason"], "image unavailable");
    assert_eq!(scoped["problems"][0]["attempt"], 1);
    assert!(!reply.to_string().contains(&f.shop));
    let replacement = deploy(&blog, None).await;
    let remaining = overview().await;
    assert_eq!(remaining.problem_count, 1);
    assert_eq!(remaining.problems[0].environment_id, shop);

    let reason = "Plan blocked: port 80 in use";
    f.store
        .set_status_for_operation(
            &replacement,
            piqueld_core::ApplicationState::Degraded,
            Some(reason),
        )
        .await
        .expect("block the plan");
    let reply = mcp(&f.router, "localhost", &token, &read).await.json();
    let problems = &reply["result"]["structuredContent"]["data"]["problems"];
    assert_eq!(problems[0]["kind"], "environment_failed");
    assert_eq!(problems[0]["reason"], reason);
}

/// Credentials other than agents are refused the MCP endpoint.
#[tokio::test]
async fn only_agents_may_call_the_mcp_endpoint() {
    let f = GrantFixture::new().await;
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    mcp(&f.router, "localhost", &f.deployer, &list)
        .await
        .assert_error(StatusCode::FORBIDDEN, "agent_required");
}

/// MCP clients find the endpoint's authorization server from its 401: on
/// the website's origin, and on the public MCP hostname, which serves the
/// endpoint and its discovery alone. Each names the origin it was reached
/// through. The hostname answers any other method with 405.
#[tokio::test]
async fn mcp_clients_discover_the_endpoints_metadata_on_each_origin() {
    let f = GrantFixture::new().await;
    let state = f.state.clone().with_public_url("https://piqueld.example");
    let hosts = vec!["piqueld.example".to_owned()];
    let website = (state.clone()).web_router_with_hosts(UiAssets::Disabled, f.auth.clone(), hosts);
    let hostname =
        piqueld_core::manifest::Hostname::parse("mcp.example.com").expect("the hostname parses");
    let public = state.mcp_router(f.auth.clone(), &hostname);
    let request = |method: Method, host: &str, path: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("host", host)
            .header("x-forwarded-for", "160.79.104.10")
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(Body::from("{}"))
            .expect("the request builds")
    };
    for (router, host) in [(&website, "piqueld.example"), (&public, "mcp.example.com")] {
        let origin = format!("https://{host}");
        let server = router
            .send(request(
                Method::GET,
                host,
                "/.well-known/oauth-authorization-server",
            ))
            .await
            .json();
        assert_eq!(server["issuer"], origin);
        assert_eq!(
            server["authorization_response_iss_parameter_supported"],
            true
        );
        let metadata = format!("{origin}/.well-known/oauth-protected-resource/api/v1/mcp");
        let refused = router
            .send(request(Method::POST, host, "/api/v1/mcp"))
            .await;
        refused.assert_error(StatusCode::UNAUTHORIZED, "authentication_required");
        let challenge = format!("Bearer resource_metadata=\"{metadata}\"");
        assert_eq!(refused.header("www-authenticate"), Some(challenge.as_str()));
        for path in [
            "/.well-known/oauth-protected-resource",
            "/.well-known/oauth-protected-resource/api/v1/mcp",
        ] {
            let document = router.send(request(Method::GET, host, path)).await;
            assert_eq!(document.status, StatusCode::OK, "{path}");
            assert_eq!(document.json()["resource"], format!("{origin}/api/v1/mcp"));
            assert_eq!(document.json()["authorization_servers"][0], origin);
        }
    }
    let status = website
        .send(request(Method::GET, "piqueld.example", "/api/v1/status"))
        .await;
    assert_ne!(status.status, StatusCode::NOT_FOUND);
    for path in [
        "/api/v1/status",
        "/api/v1/auth/status",
        "/health",
        "/dashboard/",
    ] {
        let hidden = public
            .send(request(Method::GET, "mcp.example.com", path))
            .await;
        assert_eq!(hidden.status, StatusCode::NOT_FOUND, "{path}");
    }
    for (method, path) in [
        (Method::GET, "/api/v1/mcp"),
        (Method::POST, "/.well-known/oauth-protected-resource"),
    ] {
        let refused = public
            .send(request(method.clone(), "mcp.example.com", path))
            .await;
        assert_eq!(
            refused.status,
            StatusCode::METHOD_NOT_ALLOWED,
            "{method} {path}"
        );
    }
}

/// Claude's client ID, trusted without fetching its metadata document.
const CLAUDE: &str = "https://claude.ai/oauth/mcp-oauth-client-metadata";
/// Where Claude receives the code.
const CALLBACK: &str = "https://claude.ai/api/mcp/auth_callback";
/// The MCP endpoint on the public MCP hostname.
const RESOURCE: &str = "https://mcp.example.com/api/v1/mcp";
/// Its protected resource metadata.
const RESOURCE_METADATA: &str =
    "https://mcp.example.com/.well-known/oauth-protected-resource/api/v1/mcp";

/// The value of `name` in the query of `url`.
fn query_value(url: &str, name: &str) -> String {
    let url = url::Url::parse(url).expect("the URL parses");
    let value = url.query_pairs().find(|(key, _)| key == name);
    value.map_or_else(|| panic!("{url} has no {name}"), |(_, v)| v.into_owned())
}

/// The token request that rotates `refresh`.
fn rotation(refresh: &str) -> [(&str, &str); 3] {
    [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", CLAUDE),
    ]
}

/// A daemon serving the public MCP hostname `mcp.example.com` and the
/// website `piqueld.example`, trusting Claude, with an `admin` account
/// signed in with a passkey.
struct OAuthFixture {
    f: GrantFixture,
    /// The MCP hostname's router.
    public: axum::Router,
    /// The website's API router.
    website: axum::Router,
    /// The account's session token.
    owner: String,
}

impl OAuthFixture {
    async fn new() -> Self {
        let f = GrantFixture::new().await;
        let hostname = piqueld_core::manifest::Hostname::parse("mcp.example.com")
            .expect("the hostname parses");
        let state = (f.state.clone())
            .with_public_url("https://piqueld.example")
            .with_mcp_hostname(Some(hostname.clone()));
        f.auth
            .trust_client(CLAUDE, "Claude", &[CALLBACK])
            .expect("the client is valid");
        let database = database(&f.temp);
        let owner = seed_account(&database, "owner", &[("admin", None)]).await;
        sign_in_with_passkey(&database, "owner").await;
        Self {
            public: state.clone().mcp_router(f.auth.clone(), &hostname),
            website: state.api_router(f.auth.clone()),
            owner,
            f,
        }
    }

    /// The directory entry for the agent Claude signed in as.
    ///
    /// # Panics
    /// Panics if the directory lacks a credentials array or Claude's agent.
    async fn agent(&self) -> Value {
        let (_, directory) = (self.website)
            .call(&self.owner, "GET", "/api/v1/auth/directory", Value::Null)
            .await;
        let credentials = directory["credentials"].as_array().expect("credentials");
        let agent = credentials
            .iter()
            .find(|credential| credential["oauth_client"] == CLAUDE)
            .expect("the agent is recorded with its client");
        agent.clone()
    }

    /// Sends `request` to the MCP hostname, from a public address.
    async fn public(&self, request: http::request::Builder, body: Body) -> Received {
        let request = request
            .header("host", "mcp.example.com")
            .header("x-forwarded-for", "160.79.104.10")
            .body(body)
            .expect("the request builds");
        self.public.send(request).await
    }

    /// Posts the token request `form` to the token endpoint.
    async fn token(&self, form: &[(&str, &str)]) -> Received {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form)
            .finish();
        let request = Request::post("/oauth/token")
            .header("content-type", "application/x-www-form-urlencoded");
        self.public(request, Body::from(body)).await
    }

    /// Starts signing Claude in with `challenge`, returning the consent
    /// page's query parameters.
    async fn authorize(&self, challenge: &str) -> Value {
        self.authorize_as(CLAUDE, CALLBACK, challenge).await
    }

    /// Starts signing `client` in with `challenge`, sending the browser back
    /// to `callback`, returning the consent page's query parameters.
    async fn authorize_as(&self, client: &str, callback: &str, challenge: &str) -> Value {
        let authorize = url::form_urlencoded::Serializer::new("/oauth/authorize?".to_owned())
            .extend_pairs([
                ("response_type", "code"),
                ("client_id", client),
                ("redirect_uri", callback),
                ("code_challenge", challenge),
                ("code_challenge_method", "S256"),
                ("state", "opaque"),
                ("resource", RESOURCE),
            ])
            .finish();
        let sent = self.public(Request::get(authorize), Body::empty()).await;
        assert_eq!(sent.status, StatusCode::SEE_OTHER, "{}", sent.text());
        let consent = sent.header("location").expect("it redirects");
        assert!(consent.starts_with("https://piqueld.example/dashboard/oauth/authorize?"));
        let url = url::Url::parse(consent).expect("the consent URL parses");
        url.query_pairs()
            .map(|(key, value)| (key.into_owned(), Value::from(value.into_owned())))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }

    /// The client the consent page shows for its `params`.
    async fn review(&self, params: &Value) -> Value {
        let (status, client) = self
            .website
            .call(
                &self.owner,
                "POST",
                "/api/v1/auth/oauth/client",
                params.clone(),
            )
            .await;
        assert_eq!(status, 200, "{client}");
        client
    }

    /// Approves the consent page's `params` as the account,
    /// returning the authorization code the client receives.
    async fn approve(&self, params: &Value) -> String {
        let approval = json!({
            "request": params, "name": "claude.ai", "days": 1,
            "grants": [
                {"permission": "apps:read", "applications": [self.f.blog]},
                {"permission": "events:read", "applications": [self.f.blog]}
            ],
        });
        let (status, approved) = self
            .website
            .call(&self.owner, "POST", "/api/v1/auth/oauth/approve", approval)
            .await;
        assert_eq!(status, 200, "{approved}");
        let redirect = approved["redirect_url"].as_str().expect("a redirect URL");
        let callback = params["redirect_uri"].as_str().expect("a redirect URI");
        assert!(redirect.starts_with(callback), "{redirect}");
        assert_eq!(query_value(redirect, "state"), "opaque");
        assert_eq!(
            format!("{}/api/v1/mcp", query_value(redirect, "iss")),
            params["resource"]
        );
        query_value(redirect, "code")
    }
}

/// claude.ai connects through the public MCP hostname: it discovers the
/// authorization server, the account approves it on the dashboard, and its
/// code becomes tokens that call the MCP endpoint there and nowhere else.
/// Pausing the agent refuses its token until it is resumed. Refresh tokens
/// rotate, and a reused one revokes the agent, ending every token. An agent
/// made by hand works only on the website.
#[tokio::test]
async fn claude_connects_with_oauth_until_a_refresh_token_is_reused() {
    let o = OAuthFixture::new().await;
    let metadata = Request::get("/.well-known/oauth-authorization-server");
    let server = o.public(metadata, Body::empty()).await.json();
    assert_eq!(server["issuer"], "https://mcp.example.com");
    assert_eq!(server["client_id_metadata_document_supported"], true);
    assert_eq!(server["code_challenge_methods_supported"], json!(["S256"]));

    let verifier = "claude-verifier-0123456789-abcdefghijklmnopqrstuvwxyz";
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
    let params = o.authorize(&challenge).await;
    let client = o.review(&params).await;
    assert_eq!(client["client_name"], "Claude");
    assert_eq!(client["redirect_host"], "claude.ai");
    assert_eq!(client["registered"], false);
    let denied = client["deny_url"].as_str().expect("a denial URL");
    assert_eq!(query_value(denied, "error"), "access_denied");
    assert_eq!(query_value(denied, "iss"), server["issuer"]);
    assert_eq!(query_value(denied, "state"), "opaque");
    let code = o.approve(&params).await;
    let exchange = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", CLAUDE),
        ("redirect_uri", CALLBACK),
        ("code_verifier", verifier),
        ("resource", RESOURCE),
    ];
    let issued = o.token(&exchange).await;
    assert_eq!(issued.status, StatusCode::OK, "{}", issued.text());
    assert_eq!(issued.header("cache-control"), Some("no-store"));
    let issued = issued.json();

    let access = issued["access_token"].as_str().expect("an access token");
    let get_blog = call("get_application", &json!({"id": o.f.blog}));
    let reply = mcp(&o.public, "mcp.example.com", access, &get_blog).await;
    assert_eq!(reply.json()["result"]["isError"], false, "{}", reply.text());
    let agent = o.agent().await;
    assert!(agent["last_refreshed_at"].is_null());
    for (action, status) in [("pause_agent", 401), ("resume_agent", 200)] {
        let change = json!({"action": action, "id": agent["id"]});
        let (changed, body) = (o.website)
            .call(&o.owner, "POST", "/api/v1/auth/manage", change)
            .await;
        assert_eq!(changed, 200, "{body}");
        let reply = mcp(&o.public, "mcp.example.com", access, &get_blog).await;
        assert_eq!(reply.status, status, "after {action}: {}", reply.text());
    }
    let uri = format!("/api/v1/applications/{}", o.f.blog);
    let (status, direct) = o.website.call(access, "GET", &uri, Value::Null).await;
    assert_eq!(
        (status, &direct["code"]),
        (401, &json!("token_audience_mismatch"))
    );
    mcp(&o.website, "localhost", access, &get_blog)
        .await
        .assert_error(StatusCode::UNAUTHORIZED, "token_audience_mismatch");

    let mut stream = listen(
        &o.public,
        "mcp.example.com",
        access,
        "piqueld://events?kind=operation_failed",
    )
    .await;
    let mut db = sqlite::connect(&database(&o.f.temp)).await;
    sqlx::query("UPDATE auth_oauth_tokens SET expires_at=1 WHERE kind='access'")
        .execute(&mut db)
        .await
        .expect("expire only the access token");
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(31)).await;
    tokio::time::resume();
    assert_eq!(notification(&mut stream).await["id"], 7);

    let refresh = issued["refresh_token"].as_str().expect("a refresh token");
    let rotated = o.token(&rotation(refresh)).await;
    assert_eq!(rotated.status, StatusCode::OK, "{}", rotated.text());
    let refreshed = o.agent().await;
    assert!(refreshed["last_refreshed_at"].is_i64());
    assert_eq!(refreshed["expires_at"], agent["expires_at"]);
    let reused = o.token(&rotation(refresh)).await;
    assert_eq!(reused.status, StatusCode::BAD_REQUEST);
    assert_eq!(reused.json()["error"], "invalid_grant");

    let rotated = rotated.json();
    let access = rotated["access_token"].as_str().expect("an access token");
    mcp(&o.public, "mcp.example.com", access, &get_blog)
        .await
        .assert_error(StatusCode::UNAUTHORIZED, "authentication_required");
    let refresh = rotated["refresh_token"].as_str().expect("a refresh token");
    let ended = o.token(&rotation(refresh)).await;
    assert_eq!(ended.json()["error"], "invalid_grant");

    let create = json!({
        "action": "create_agent",
        "grants": [{"permission": "apps:read", "applications": [o.f.blog]}],
        "name": "by hand",
        "days": 1,
    });
    let (status, managed) = (o.website)
        .call(&o.owner, "POST", "/api/v1/auth/manage", create)
        .await;
    assert_eq!(status, 200, "{managed}");
    let by_hand = managed["token"].as_str().expect("the agent has a token");
    let hand_made = mcp(&o.public, "mcp.example.com", by_hand, &get_blog).await;
    hand_made.assert_error(StatusCode::UNAUTHORIZED, "token_audience_mismatch");
    let metadata = format!("Bearer resource_metadata=\"{RESOURCE_METADATA}\"");
    assert_eq!(
        hand_made.header("www-authenticate"),
        Some(metadata.as_str())
    );
    let params = o.authorize(&challenge).await;
    let (status, review) = (o.website)
        .call(by_hand, "POST", "/api/v1/auth/oauth/client", params)
        .await;
    assert_eq!(
        (status, &review["code"]),
        (403, &json!("credential_scoped"))
    );
}

/// Each origin's `/oauth/token` only redeems or rotates grants issued for its
/// own resource (leaving another origin's agent intact), and its throttle does
/// not lock out interactive passkey sign-in from the same peer IP.
#[tokio::test]
async fn oauth_token_endpoint_isolates_issuers_and_throttles_separately_from_sign_in() {
    let o = OAuthFixture::new().await;
    let verifier = "website-verifier-0123456789-abcdefghijklmnopqrstuvwxyz";
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
    let website_resource = "https://piqueld.example/api/v1/mcp";
    let website_params = json!({
        "response_type": "code",
        "client_id": CLAUDE,
        "redirect_uri": CALLBACK,
        "code_challenge": challenge,
        "code_challenge_method": "S256",
        "state": "opaque",
        "resource": website_resource,
    });
    let code = o.approve(&website_params).await;
    let base = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", CLAUDE),
        ("redirect_uri", CALLBACK),
        ("code_verifier", verifier),
    ];
    let with_public = [
        base[0],
        base[1],
        base[2],
        base[3],
        base[4],
        ("resource", RESOURCE),
    ];
    for attempt in [base.as_slice(), with_public.as_slice()] {
        assert_eq!(o.token(attempt).await.json()["error"], "invalid_grant");
    }

    let hostname =
        piqueld_core::manifest::Hostname::parse("mcp.example.com").expect("the hostname parses");
    let website = (o.f.state.clone())
        .with_public_url("https://piqueld.example")
        .with_mcp_hostname(Some(hostname))
        .web_router_with_hosts(
            UiAssets::Disabled,
            o.f.auth.clone(),
            vec!["piqueld.example".into()],
        );

    let form_body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("client_id", CLAUDE),
            ("redirect_uri", CALLBACK),
            ("code_verifier", verifier),
            ("resource", website_resource),
        ])
        .finish();
    let redeem = Request::post("/oauth/token")
        .header("host", "piqueld.example")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(form_body))
        .expect("the request builds");
    let issued = website.send(redeem).await;
    assert_eq!(issued.status, StatusCode::OK, "{}", issued.text());
    let refresh = issued.json()["refresh_token"]
        .as_str()
        .expect("a refresh token")
        .to_owned();
    assert_eq!(
        o.token(&rotation(&refresh)).await.json()["error"],
        "invalid_grant"
    );

    let peer: std::net::SocketAddr = "198.51.100.42:12345".parse().expect("socket addr");
    let bogus = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(rotation("unknown-token"))
        .finish();
    let post_bogus = || {
        Request::post("/oauth/token")
            .header("host", "mcp.example.com")
            .header("x-forwarded-for", "198.51.100.42")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(bogus.clone()))
            .expect("the request builds")
    };
    for _ in 0..30 {
        assert_eq!(
            o.public.send(post_bogus()).await.status,
            StatusCode::BAD_REQUEST
        );
    }
    let limited = o.public.send(post_bogus()).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.header("retry-after"), Some("60"));

    let mut login = Request::post("/api/v1/auth/login/start")
        .header("host", "piqueld.example")
        .header("origin", "https://piqueld.example")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .expect("the request builds");
    login
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(peer));
    let login = website.send(login).await;
    assert_eq!(login.status, StatusCode::OK, "{}", login.text());
}

/// Replaying an already-redeemed authorization code returns `invalid_grant`
/// and revokes the agent along with every token issued from it (RFC 6749 §4.1.2).
#[tokio::test]
async fn reusing_an_authorization_code_revokes_its_agent() {
    let o = OAuthFixture::new().await;
    let verifier = "replay-verifier-0123456789-abcdefghijklmnopqrstuvwxyz";
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
    let code = o.approve(&o.authorize(&challenge).await).await;
    let exchange = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", CLAUDE),
        ("redirect_uri", CALLBACK),
        ("code_verifier", verifier),
        ("resource", RESOURCE),
    ];
    let issued = o.token(&exchange).await;
    assert_eq!(issued.status, StatusCode::OK, "{}", issued.text());
    let issued = issued.json();
    let access = issued["access_token"].as_str().expect("an access token");
    let refresh = issued["refresh_token"].as_str().expect("a refresh token");
    let get_blog = call("get_application", &json!({"id": o.f.blog}));
    assert_eq!(
        mcp(&o.public, "mcp.example.com", access, &get_blog)
            .await
            .status,
        StatusCode::OK
    );

    let replay = o.token(&exchange).await;
    assert_eq!(replay.status, StatusCode::BAD_REQUEST);
    assert_eq!(replay.json()["error"], "invalid_grant");

    assert_eq!(
        mcp(&o.public, "mcp.example.com", access, &get_blog)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    let rotate = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", CLAUDE),
    ];
    assert_eq!(o.token(&rotate).await.json()["error"], "invalid_grant");
}

/// A client without a metadata document, such as one built on `rmcp`,
/// registers itself on the public MCP hostname (RFC 7591), gets a client ID
/// carrying its registration, and gets tokens with it like any client, from
/// a loopback redirect URI on any port. The consent page marks it as
/// registered by itself. Registrations piqueld can't honour are refused
/// with RFC 7591's error codes.
#[tokio::test]
async fn clients_without_a_metadata_document_register_themselves() {
    let o = OAuthFixture::new().await;
    let metadata = Request::get("/.well-known/oauth-authorization-server");
    let server = o.public(metadata, Body::empty()).await.json();
    let endpoint = "https://mcp.example.com/oauth/register";
    assert_eq!(server["registration_endpoint"], endpoint);

    let register = |body: Value| {
        let request = Request::post("/oauth/register").header("content-type", "application/json");
        o.public(request, Body::from(body.to_string()))
    };
    let registration = json!({
        "client_name": "T3 Code",
        "redirect_uris": ["http://localhost/callback"],
        "grant_types": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_method": "none",
        "response_types": ["code"],
    });
    for (field, value, error) in [
        (
            "token_endpoint_auth_method",
            json!("client_secret_basic"),
            "invalid_client_metadata",
        ),
        ("redirect_uris", json!([]), "invalid_client_metadata"),
        (
            "redirect_uris",
            json!("private-marker"),
            "invalid_client_metadata",
        ),
        (
            "redirect_uris",
            json!(["http://evil.example/callback?state=private-marker"]),
            "invalid_redirect_uri",
        ),
    ] {
        let mut refused = registration.clone();
        refused[field] = value;
        let refused = register(refused).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{field}");
        assert_eq!(refused.json()["error"], error, "{}", refused.text());
        assert!(!refused.text().contains("private-marker"));
    }
    let registered = register(registration).await;
    assert_eq!(
        registered.status,
        StatusCode::CREATED,
        "{}",
        registered.text()
    );
    assert_eq!(registered.header("cache-control"), Some("no-store"));
    let registered = registered.json();
    assert_eq!(registered["token_endpoint_auth_method"], "none");
    let client = registered["client_id"].as_str().expect("a client ID");

    let callback = "http://localhost:53123/callback";
    let verifier = "t3-code-verifier-0123456789-abcdefghijklmnopqrstuvwxyz";
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
    let params = o.authorize_as(client, callback, &challenge).await;
    let shown = o.review(&params).await;
    assert_eq!(shown["client_name"], "T3 Code");
    assert_eq!(shown["registered"], true);
    assert_eq!(shown["redirect_host"], "localhost:53123");
    let code = o.approve(&params).await;
    let exchange = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", client),
        ("redirect_uri", callback),
        ("code_verifier", verifier),
        ("resource", RESOURCE),
    ];
    let issued = o.token(&exchange).await;
    assert_eq!(issued.status, StatusCode::OK, "{}", issued.text());

    let elsewhere = o
        .authorize_as(
            client,
            "https://evil.example/callback?state=private-marker",
            &challenge,
        )
        .await;
    let (status, refused) = (o.website)
        .call(&o.owner, "POST", "/api/v1/auth/oauth/client", elsewhere)
        .await;
    assert_eq!(
        (status, &refused["code"]),
        (400, &json!("oauth_request_invalid"))
    );
    let message = refused["message"].as_str().expect("a recovery step");
    assert!(message.contains("redirect_uri"));
    assert!(!message.contains("private-marker"));
}

/// Reads the JSON text from a history resource.
async fn history(f: &GrantFixture, token: &str, uri: &str) -> Value {
    let read = json!({"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":uri}});
    let reply = mcp(&f.router, "localhost", token, &read).await.json();
    let content = &reply["result"]["contents"][0];
    assert_eq!(content["uri"], uri, "{reply}");
    serde_json::from_str(content["text"].as_str().expect("text content")).expect("JSON history")
}

/// Records one attempted build in the selected production environment.
async fn build_event(f: &GrantFixture, application: &str, failed: bool) -> i64 {
    let mut db = sqlite::connect(&database(&f.temp)).await;
    let (kind, code) = if failed {
        ("operation_failed", Some("git_build_failed"))
    } else {
        ("operation_succeeded", None)
    };
    sqlx::query("INSERT INTO events(application_id,environment_id,kind,error_code,operation_id,attempt,created_at_ms)
        SELECT application_id,id,?2,?3,'op-build',1,?4 FROM environments WHERE application_id=?1 AND name='production'")
        .bind(application).bind(kind).bind(code).bind(piqueld_store::now_ms())
        .execute(&mut db).await.expect("record the build").last_insert_rowid()
}

/// Raw events retain retries while incidents report one opening and one recovery
/// even without a webhook. The same grants filter both histories before paging.
#[tokio::test]
async fn incident_resources_group_failures_and_resume_within_scope() {
    let f = GrantFixture::new().await;
    let (_, token) = agent(&f, ["apps:read", "events:read"]).await;
    let templates = json!({"jsonrpc":"2.0","id":1,"method":"resources/templates/list"});
    let listed = mcp(&f.router, "localhost", &token, &templates).await.json();
    assert_eq!(
        listed["result"]["resourceTemplates"]
            .as_array()
            .expect("templates")
            .len(),
        2
    );
    assert!(!listed.to_string().contains(&f.shop));
    build_event(&f, &f.shop, true).await;
    let first = build_event(&f, &f.blog, true).await;
    let second = build_event(&f, &f.blog, true).await;
    let recovered = build_event(&f, &f.blog, false).await;
    f.store
        .process_notifications()
        .await
        .expect("process events");
    let raw = history(&f, &token, "piqueld://events?kind=operation_failed").await;
    assert_eq!(raw["items"].as_array().expect("failures").len(), 2);
    assert_eq!(raw["items"][0]["id"], first);
    assert_eq!(raw["items"][1]["id"], second);
    let uri = "piqueld://incidents?limit=1";
    let page = history(&f, &token, uri).await;
    assert_eq!(page, history(&f, &token, uri).await);
    assert_eq!(page["items"][0]["category"], "build_failures");
    assert_eq!(page["items"][0]["event"]["id"], first);
    let cursor = page["next_cursor"].as_str().expect("resume cursor");
    let rest = history(&f, &token, &format!("piqueld://incidents?cursor={cursor}")).await;
    assert_eq!(rest["items"].as_array().expect("one recovery").len(), 1);
    assert_eq!(rest["items"][0]["category"], "recovery");
    assert_eq!(rest["items"][0]["event"]["id"], recovered);
    for feed in ["events", "incidents"] {
        let uri = format!("piqueld://{feed}?environment_id={}", f.shop_production);
        assert_eq!(history(&f, &token, &uri).await["items"], json!([]));
    }
}

/// A retained opening can precede newer events that have expired.
#[tokio::test]
async fn retained_history_pages_past_pruned_events() {
    let f = GrantFixture::new().await;
    let (_, token) = agent(&f, ["apps:read", "events:read"]).await;
    let first = build_event(&f, &f.blog, true).await;
    let second = build_event(&f, &f.blog, true).await;
    let mut db = sqlite::connect(&database(&f.temp)).await;
    sqlx::query("UPDATE events SET error_code='docker_request_failed',created_at_ms=0 WHERE id=?1")
        .bind(second)
        .execute(&mut db)
        .await
        .expect("open a second, older condition");
    build_event(&f, &f.shop, true).await;
    build_event(&f, &f.shop, false).await;
    f.store
        .process_notifications()
        .await
        .expect("process events");
    f.store
        .prune_events(i64::MAX)
        .await
        .expect("keep open conditions");
    let last = build_event(&f, &f.blog, false).await;
    f.store.process_notifications().await.expect("recover");
    let mut positions = Vec::new();
    for feed in ["incidents", "events"] {
        let uri = format!("piqueld://{feed}?limit=1&application_id={}", f.blog);
        let id = |page: &Value| {
            let item = &page["items"][0];
            item.get("event").unwrap_or(item)["id"].as_i64()
        };
        let page = history(&f, &token, &uri).await;
        assert_eq!(id(&page), Some(first));
        let cursor = page["next_cursor"].as_str().expect("next page");
        let resume = format!("{uri}&cursor={cursor}");
        let next = history(&f, &token, &resume).await;
        assert_eq!(id(&next), Some(second));
        let cursor = next["next_cursor"].as_str().expect("recovery page");
        assert_eq!(
            id(&history(&f, &token, &format!("{uri}&cursor={cursor}")).await),
            Some(last)
        );
        positions.push(resume);
    }
    f.store
        .prune_events(1)
        .await
        .expect("prune the second opening below the previous cutoff");
    for uri in positions {
        let read = json!({"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":uri}});
        let reply = mcp(&f.router, "localhost", &token, &read).await.json();
        assert_eq!(reply["error"]["data"]["code"], "history_expired", "{reply}");
    }
}

/// Opens an MCP notification stream and checks its first message.
async fn listen(router: &axum::Router, host: &str, token: &str, uri: &str) -> Body {
    let message = json!({
        "jsonrpc":"2.0", "id":7, "method":"subscriptions/listen",
        "params":{
            "_meta":{
                "io.modelcontextprotocol/protocolVersion":"2026-07-28",
                "io.modelcontextprotocol/clientInfo":{"name":"monitor","version":"1"},
                "io.modelcontextprotocol/clientCapabilities":{}
            },
            "notifications":{"resourceSubscriptions":[uri, "piqueld://unknown",
                "piqueld://events?since_ms=100&until_ms=1", "piqueld://incidents?cursor=v1:42",
                "piqueld://events?cursor=v1:999999", "piqueld://incidents?cursor=i1:999999"]}
        }
    });
    let mut request = mcp_request(host, token, &message);
    request.headers_mut().insert(
        "mcp-protocol-version",
        "2026-07-28".parse().expect("version"),
    );
    request.headers_mut().insert(
        "mcp-method",
        "subscriptions/listen".parse().expect("method"),
    );
    let response = router.open(request).await;
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let mut body = response.into_body();
    let acknowledged = notification(&mut body).await;
    assert_eq!(
        acknowledged["method"], "notifications/subscriptions/acknowledged",
        "{acknowledged}"
    );
    assert_eq!(
        acknowledged["params"]["notifications"]["resourceSubscriptions"],
        json!([uri])
    );
    body
}

/// Reads the next JSON-RPC message, skipping SSE keepalives.
async fn notification(body: &mut Body) -> Value {
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(frame) = body.frame().await {
            let frame = frame.expect("the stream is readable");
            let Some(data) = frame.data_ref() else {
                continue;
            };
            let text = std::str::from_utf8(data).expect("SSE text");
            if let Some(data) = text.lines().find_map(|line| line.strip_prefix("data:")) {
                return serde_json::from_str(data.trim()).expect("JSON-RPC notification");
            }
        }
        panic!("the subscription closed");
    })
    .await
    .expect("a subscription message arrives")
}

/// A failure between snapshot and listen is replayed. An unrelated write is
/// quiet, and reconnecting from the last read skips previously handled IDs.
#[tokio::test]
async fn subscriptions_replay_matching_builds_and_end_on_revocation() {
    let f = GrantFixture::new().await;
    let (owner, token) = agent(&f, ["apps:read", "events:read"]).await;
    let base = format!(
        "piqueld://events?application_id={}&error_code=git_build_failed",
        f.blog
    );
    let watch = |page: &Value| {
        format!(
            "{base}&cursor={}",
            page["next_cursor"].as_str().expect("cursor")
        )
    };
    let uri = watch(&history(&f, &token, &base).await);
    let first = build_event(&f, &f.blog, true).await;
    let mut body = listen(&f.router, "localhost", &token, &uri).await;
    let updated = notification(&mut body).await;
    assert_eq!(
        updated["method"], "notifications/resources/updated",
        "{updated}"
    );
    assert_eq!(updated["params"]["uri"], uri);
    assert_eq!(
        updated["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"],
        7
    );
    let page = history(&f, &token, &uri).await;
    assert_eq!(page["items"][0]["id"], first);
    drop(body);
    let second = build_event(&f, &f.blog, true).await;
    let uri = watch(&page);
    let mut body = listen(&f.router, "localhost", &token, &uri).await;
    assert_eq!(notification(&mut body).await["params"]["uri"], uri);
    let page = history(&f, &token, &uri).await;
    assert_eq!(page["items"].as_array().expect("new builds").len(), 1);
    assert_eq!(page["items"][0]["id"], second);
    build_event(&f, &f.shop, true).await;
    f.store
        .process_notifications()
        .await
        .expect("wake listeners");
    tokio::time::timeout(Duration::from_millis(300), body.frame())
        .await
        .expect_err("an unrelated build produces no notification");
    let third = build_event(&f, &f.blog, true).await;
    f.store
        .process_notifications()
        .await
        .expect("wake listeners");
    assert_eq!(notification(&mut body).await["params"]["uri"], uri);
    assert_eq!(
        history(&f, &token, &watch(&page)).await["items"][0]["id"],
        third
    );
    let (_, directory) = f
        .router
        .call(&owner, "GET", "/api/v1/auth/directory", Value::Null)
        .await;
    let agent = directory["credentials"]
        .as_array()
        .expect("credentials")
        .iter()
        .find(|credential| credential["kind"] == "agent")
        .expect("agent");
    let revoke = json!({"action":"revoke_credential","id":agent["id"]});
    let (status, reply) = f
        .router
        .call(&owner, "POST", "/api/v1/auth/manage", revoke)
        .await;
    assert_eq!(status, 200, "{reply}");
    build_event(&f, &f.blog, true).await;
    f.store
        .process_notifications()
        .await
        .expect("wake listeners");
    let end = notification(&mut body).await;
    assert_eq!(end["id"], 7, "{end}");
    assert!(end["method"].is_null());
}

/// A listener cannot silently skip transitions that expired during a disconnect.
#[tokio::test]
async fn subscriptions_report_expired_incidents_before_resuming() {
    let f = GrantFixture::new().await;
    let (_, token) = agent(&f, ["apps:read", "events:read"]).await;
    build_event(&f, &f.blog, true).await;
    build_event(&f, &f.blog, false).await;
    f.store
        .process_notifications()
        .await
        .expect("process events");
    let page = history(&f, &token, "piqueld://incidents?limit=1").await;
    let cursor = page["next_cursor"].as_str().expect("cursor");
    f.store
        .prune_events(i64::MAX)
        .await
        .expect("expire transitions");
    for uri in [
        format!("piqueld://incidents?cursor={cursor}"),
        "piqueld://incidents?cursor=i1:0".to_owned(),
        "piqueld://events?cursor=v1:0".to_owned(),
    ] {
        let mut body = listen(&f.router, "localhost", &token, &uri).await;
        let gap = notification(&mut body).await;
        assert_eq!(gap["error"]["data"]["code"], "history_expired", "{gap}");
    }
    assert_eq!(
        history(&f, &token, "piqueld://incidents").await["items"],
        json!([])
    );
}
