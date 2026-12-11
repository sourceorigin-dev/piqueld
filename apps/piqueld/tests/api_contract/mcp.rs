//! The MCP endpoint: agents call API operations as tools, with the API's own
//! access checks and audit trail.
use super::*;
use serde_json::{Value, json};

/// An account holding `admin` and its agent, limited to reading and
/// deploying `blog`: the account's token and the agent's.
async fn agent(f: &GrantFixture) -> (String, String) {
    let database = database(&f.temp);
    let owner = seed_account(&database, "owner", &[("admin", None)]).await;
    sign_in_with_passkey(&database, "owner").await;
    let create = json!({
        "action": "create_agent",
        "grants": [
            {"permission": "apps:read", "applications": [f.blog]},
            {"permission": "apps:deploy", "applications": [f.blog]},
        ],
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

/// Sends the JSON-RPC `message` to the MCP endpoint as bearer `token`.
async fn mcp(router: &axum::Router, token: &str, message: &Value) -> Received {
    let request = Request::post("/api/v1/mcp")
        .header("host", "localhost")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(Body::from(message.to_string()))
        .expect("the MCP request builds");
    router.send(request).await
}

/// A `tools/call` of `name` with `arguments`.
fn call(name: &str, arguments: &Value) -> Value {
    json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": name, "arguments": arguments},
    })
}

/// An agent connects, sees only the tools its grants could allow, and calls
/// them exactly as the API would answer it: a hidden application is the same
/// 404, recorded in the audit trail with the tool behind it.
#[tokio::test]
async fn agents_call_api_operations_as_tools_within_their_grants() {
    let f = GrantFixture::new().await;
    let (owner, token) = agent(&f).await;
    let initialize = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "claude-code", "version": "2.1.0"},
        },
    });
    let reply = mcp(&f.router, &token, &initialize).await;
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

    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
    let listed = mcp(&f.router, &token, &list).await.json();
    let names: Vec<_> = listed["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tools are named"))
        .collect();
    for offered in ["list_applications", "get_application", "deploy_environment"] {
        assert!(
            names.contains(&offered),
            "{offered} is missing from {names:?}"
        );
    }
    for withheld in ["get_environment_logs", "delete_preview"] {
        assert!(!names.contains(&withheld), "{withheld} is listed");
    }

    for (application, success) in [(&f.blog, true), (&f.shop, false)] {
        let uri = format!("/api/v1/applications/{application}");
        let (status, direct) = f.router.call(&token, "GET", &uri, Value::Null).await;
        assert_eq!(status == 200, success);
        let message = call("get_application", &json!({"id": application}));
        let result = mcp(&f.router, &token, &message).await.json()["result"].clone();
        assert_eq!(result["isError"], !success, "{result}");
        let structured = &result["structuredContent"];
        if success {
            assert_eq!(structured, &direct);
        } else {
            assert_eq!(structured["code"], "not_found");
            assert_eq!(structured["message"], direct["message"]);
        }
    }

    let refused = written_until(&f.state, async || {
        let (_, trail) = f
            .router
            .call(&f.auditor, "GET", "/api/v1/audit", Value::Null)
            .await;
        trail["data"]["items"]
            .as_array()?
            .iter()
            .find(|event| event["tool"] == "get_application")
            .cloned()
    });
    let refused = tokio::time::timeout(Duration::from_secs(10), refused)
        .await
        .expect("the tool call is audited");
    assert_eq!(refused["action"], "GET /api/v1/applications/{id}");
    assert_eq!(refused["outcome"], "denied");
    assert_eq!(refused["credential_kind"], "agent");
}

/// Credentials other than agents are refused the MCP endpoint.
#[tokio::test]
async fn only_agents_may_call_the_mcp_endpoint() {
    let f = GrantFixture::new().await;
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    mcp(&f.router, &f.deployer, &list)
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
