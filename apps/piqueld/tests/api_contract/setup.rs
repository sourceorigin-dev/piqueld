//! First-run onboarding sessions: isolation from normal endpoints, CSRF checks,
//! address selection with setup-link rotation and restart, and automatic
//! expiry once the first account exists.
use super::authentication::{as_peer, unix_peers};
use super::*;
use piqueld::api::AddressSources;
use piqueld::auth::Auth;
use piqueld::tailnet::TailnetControl;
use piqueld_config::DaemonConfig;
use piqueld_core::api::{CheckAction, CheckState, SettingSource, TailnetStatus, TailscaleProgram};
use piqueld_core::manifest::Hostname;
use piqueld_core::tailnet::BackendState;
use serde_json::json;

/// Origin used by the onboarding router fixtures.
const SETUP_ORIGIN: &str = "http://localhost:7845";

/// Addresses the configuration file sets.
const CONFIGURED: AddressSources = AddressSources {
    public_url: SettingSource::Configured,
    mcp_hostname: SettingSource::Configured,
    webhook_hostname: SettingSource::Configured,
};

/// Builds an uninitialized daemon router backed by real passkey [`Auth`] with
/// a prepared `setup-link` file, returning the router, service state, setup
/// secret, and `setup-link` path.
async fn onboarding_fixture(
    temp: &TempDir,
    tailnet: TailnetControl,
    sources: AddressSources,
) -> (axum::Router, ApiState, String, PathBuf) {
    let store = open_store(temp).await;
    let runtime = Arc::new(FakeRuntime::new(&store));
    let state = api_state(temp, Arc::clone(&store), runtime)
        .await
        .with_public_url(SETUP_ORIGIN)
        .with_configuration(&DaemonConfig::validated_default().expect("default config"))
        .with_address_sources(sources)
        .with_tailnet(tailnet);
    let (router, secret, link_path) = setup_router(temp, &store, &state).await;
    (router, state, secret, link_path)
}

/// Starts setup on an uninitialized service and reads the link it issued.
async fn setup_router(
    temp: &TempDir,
    store: &Store,
    state: &ApiState,
) -> (axum::Router, String, PathBuf) {
    let auth = Auth::new(store, SETUP_ORIGIN).expect("auth builds");
    let link_path = temp.path().join("setup-link");
    auth.prepare_setup(&link_path)
        .await
        .expect("setup link prepares");
    let link = std::fs::read_to_string(&link_path).expect("setup-link reads");
    let secret = link
        .trim()
        .split_once("#invite=")
        .expect("setup link carries #invite=")
        .1
        .to_owned();
    let router = state
        .clone()
        .web_router(UiAssets::Embedded(TEST_BUNDLE), auth);
    (router, secret, link_path)
}

/// Extracts the `name=value` cookie pair from `Set-Cookie` headers starting
/// with `prefix`.
fn cookie_pair(response: &Received, prefix: &str) -> Option<String> {
    response
        .headers
        .get_all(http::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|header| {
            let pair = header.split(';').next()?.trim();
            pair.starts_with(prefix).then(|| pair.to_owned())
        })
}

/// Sends a JSON request carrying `cookie` and optional `origin` to `router`.
async fn send_json(
    router: &axum::Router,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
    body: serde_json::Value,
) -> Received {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost:7845");
    if let Some(cookie) = cookie {
        builder = builder.header("cookie", cookie);
    }
    if let Some(origin) = origin {
        builder = builder.header("origin", origin);
    }
    let request = if body.is_null() {
        builder.body(Body::empty()).expect("request builds")
    } else {
        builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .expect("request builds")
    };
    router.send(request).await
}

/// Sends `GET /api/v1/setup` with optional `cookie`.
async fn get_setup(router: &axum::Router, cookie: Option<&str>) -> Received {
    send_json(
        router,
        Method::GET,
        "/api/v1/setup",
        cookie,
        None,
        json!(null),
    )
    .await
}

/// Redeems `secret` on `router` and returns the issued `piqueld_setup_*` cookie.
async fn start_setup_cookie(router: &axum::Router, secret: &str) -> (Received, String) {
    let started = send_json(
        router,
        Method::POST,
        "/api/v1/setup/session",
        None,
        Some(SETUP_ORIGIN),
        json!({ "secret": secret }),
    )
    .await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.text());
    let cookie = cookie_pair(&started, "piqueld_setup_7845=").expect("setup cookie set");
    (started, cookie)
}

/// A setup session is limited to setup endpoints + first-account registration,
/// requires same-origin on mutations, and ends as soon as the first account
/// exists.
#[tokio::test]
async fn setup_session_is_scoped_csrf_protected_and_ends_after_first_account() {
    let temp = tempfile::tempdir().expect("tempdir");
    let programs = tailnet::programs(temp.path(), &TailscaleProgram::ALL);
    let (control, _supervisor) = TailnetControl::connectable(programs);
    let (router, _state, secret, _link_path) =
        onboarding_fixture(&temp, control, AddressSources::default()).await;

    assert_eq!(
        get_setup(&router, None).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send_json(
            &router,
            Method::POST,
            "/api/v1/setup/session",
            None,
            None,
            json!({ "secret": secret }),
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send_json(
            &router,
            Method::POST,
            "/api/v1/setup/session",
            None,
            Some(SETUP_ORIGIN),
            json!({ "secret": "wrong" }),
        )
        .await
        .status,
        StatusCode::UNAUTHORIZED
    );

    let (started, cookie) = start_setup_cookie(&router, &secret).await;
    let addresses = &started.json()["data"]["addresses"];
    assert_eq!(addresses["public_url"], SETUP_ORIGIN);
    assert_eq!(addresses["public_url_source"], "default");
    assert_eq!(addresses["mcp_hostname_source"], "default");

    for path in [
        "/api/v1/auth/me",
        "/api/v1/applications",
        "/api/v1/system/tailnet",
        "/api/v1/system/dns/providers",
        "/api/v1/system/configuration",
        "/api/v1/system/settings",
    ] {
        let refused = send_json(&router, Method::GET, path, Some(&cookie), None, json!(null)).await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{path}");
    }

    let csrf = send_json(
        &router,
        Method::PUT,
        "/api/v1/setup/tailnet",
        Some(&cookie),
        None,
        json!({ "hostname": "piqueld" }),
    )
    .await;
    csrf.assert_error(StatusCode::FORBIDDEN, "origin_mismatch");

    let connected = send_json(
        &router,
        Method::PUT,
        "/api/v1/setup/tailnet",
        Some(&cookie),
        Some(SETUP_ORIGIN),
        json!({ "hostname": "piqueld" }),
    )
    .await;
    assert_eq!(connected.status, StatusCode::OK, "{}", connected.text());
    assert_eq!(connected.json()["data"]["enabled"], true);

    let ceremony = send_json(
        &router,
        Method::POST,
        "/api/v1/auth/register/start",
        Some(&cookie),
        Some(SETUP_ORIGIN),
        json!({ "username": "alice", "display_name": "Alice", "passkey_name": "Laptop" }),
    )
    .await;
    assert_eq!(ceremony.status, StatusCode::OK, "{}", ceremony.text());

    execute(
        &database(&temp),
        "UPDATE auth_setup SET initialized=1 WHERE singleton=1",
    )
    .await;
    assert_eq!(
        get_setup(&router, Some(&cookie)).await.status,
        StatusCode::UNAUTHORIZED
    );
    send_json(
        &router,
        Method::POST,
        "/api/v1/setup/session",
        None,
        Some(SETUP_ORIGIN),
        json!({ "secret": secret }),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "setup_completed");
}

/// Applies a single route choice from a setup session.
async fn change_routes(router: &axum::Router, cookie: &str, change: serde_json::Value) -> Received {
    send_json(
        router,
        Method::PUT,
        "/api/v1/setup/routes",
        Some(cookie),
        Some(SETUP_ORIGIN),
        change,
    )
    .await
}

/// Neither an unconfigured tunnel nor private traffic turns public
/// traffic on, which alone opens host ports.
#[tokio::test]
async fn setup_only_opens_ports_when_explicitly_requested() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (_tx, rx) = tokio::sync::watch::channel(TailnetStatus::default());
    let (router, _, secret, _) =
        onboarding_fixture(&temp, TailnetControl::pinned(rx), AddressSources::default()).await;
    let (_, cookie) = start_setup_cookie(&router, &secret).await;
    change_routes(&router, &cookie, json!({"kind":"tunnel"}))
        .await
        .assert_error(StatusCode::CONFLICT, "setup_address_not_ready");
    let private = change_routes(&router, &cookie, json!({"kind":"private","enabled":true})).await;
    assert_eq!(private.status, StatusCode::OK, "{}", private.text());
    let data = &private.json()["data"];
    assert_eq!(
        (
            &data["public"]["enabled"],
            &data["mode"],
            &data["private"]["enabled"]
        ),
        (&json!(false), &json!("off"), &json!(true))
    );
}

#[tokio::test]
async fn setup_can_replace_lost_tunnel_credentials_without_stopping_the_gateway() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (_tx, rx) = tokio::sync::watch::channel(TailnetStatus::default());
    let (router, state, secret, _) =
        onboarding_fixture(&temp, TailnetControl::pinned(rx), AddressSources::default()).await;
    let (_, cookie) = start_setup_cookie(&router, &secret).await;
    let change = |body| {
        send_json(
            &router,
            Method::POST,
            "/api/v1/setup/tunnel",
            Some(&cookie),
            Some(SETUP_ORIGIN),
            body,
        )
    };
    let id = "49351d5a-055d-4c8f-bcb0-fc619a822341";
    let key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    let credentials = json!({"AccountTag":"a".repeat(32),"TunnelID":id,"TunnelSecret":key});
    let invalid = change(json!({"kind":"import","credentials":key})).await;
    assert!(!invalid.text().contains(key));
    invalid.assert_error(StatusCode::UNPROCESSABLE_ENTITY, "tunnel_change_failed");
    let import = json!({"kind":"import","credentials":credentials.to_string()});
    let imported = change(import.clone()).await;
    assert_eq!(imported.status, StatusCode::OK, "{}", imported.text());
    assert!(!imported.text().contains(key));
    assert_eq!(imported.json()["data"]["public"]["enabled"], true);
    assert_eq!(imported.json()["data"]["mode"], "tunnel");
    assert_eq!(imported.json()["data"]["tunnel"]["selected"], true);
    change(json!({"kind":"forget","id":id}))
        .await
        .assert_error(StatusCode::CONFLICT, "setting_unavailable");
    change(import.clone())
        .await
        .assert_error(StatusCode::CONFLICT, "setting_unavailable");
    std::fs::write(temp.path().join("secrets.key"), [42; 32]).expect("lose key");
    state.recover_secret_key(Daemon).await.expect("recover");
    assert_eq!(
        get_setup(&router, Some(&cookie)).await.json()["data"]["routes"]["mode"],
        "tunnel",
        "lost credentials never fall back to the host's ports"
    );
    let restored = change(import).await;
    assert_eq!(restored.status, StatusCode::OK, "{}", restored.text());
    assert_eq!(restored.json()["data"]["public"]["enabled"], true);
    assert_eq!(restored.json()["data"]["tunnel"]["selected"], true);
    assert_eq!(restored.json()["data"]["tunnel"]["source"], "stored");
    change_routes(&router, &cookie, json!({"kind":"off"})).await;
    change_routes(&router, &cookie, json!({"kind":"ports"}))
        .await
        .assert_error(StatusCode::CONFLICT, "setup_address_not_ready");
    change(json!({"kind":"delete","id":id}))
        .await
        .assert_error(StatusCode::CONFLICT, "setting_unavailable");
    let removed = change(json!({"kind":"forget","id":id})).await;
    assert_eq!(removed.status, StatusCode::OK, "{}", removed.text());
    assert!(removed.json()["data"]["tunnel"].is_null());
    assert_eq!(removed.json()["data"]["public"]["enabled"], false);
}

/// A private dashboard needs private traffic, under either of its keys,
/// during setup and after registration, but not public traffic.
#[tokio::test]
async fn private_traffic_cannot_stop_while_it_serves_the_dashboard() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = open_store(&temp).await;
    let mut config = DaemonConfig::validated_default().expect("default config");
    config.ingress.private.dashboard_hostname =
        Some(Hostname::parse("dashboard.example.com").expect("hostname"));
    let runtime = Arc::new(FakeRuntime::new(&store));
    let state = api_state(&temp, Arc::clone(&store), runtime)
        .await
        .with_public_url(SETUP_ORIGIN)
        .with_configuration(&config);
    let (router, secret, _) = setup_router(&temp, &store, &state).await;
    let (_, cookie) = start_setup_cookie(&router, &secret).await;
    for change in [
        json!({"kind":"ports"}),
        json!({"kind":"private","enabled":true}),
        json!({"kind":"off"}),
    ] {
        let response = change_routes(&router, &cookie, change).await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    }
    change_routes(&router, &cookie, json!({"kind":"private","enabled":false}))
        .await
        .assert_error(StatusCode::CONFLICT, "setting_unavailable");

    seed_account(&database(&temp), "contract-admin", &[("admin", None)]).await;
    let server = Server::tcp(state.router(FakeAuth)).await;
    let client = server.client();
    for key in ["ingress.private", "ingress.private_enabled"] {
        for change in [
            client.put_setting(key, false.into()).await,
            client.reset_setting(key).await,
        ] {
            let error = api_error(change.expect_err("dashboard needs private traffic"));
            assert_eq!(
                (error.status, error.code.as_str()),
                (409, "setting_unavailable")
            );
        }
    }
    let ingress = store.settings().ingress;
    assert!(!ingress.public && ingress.private);
}

/// Choosing the tailnet address checks readiness, saves the new URL, rotates
/// the setup link for the new origin, clears setup sessions, and requests a
/// daemon restart.
#[tokio::test]
async fn choosing_tailnet_address_saves_url_rotates_setup_link_and_requests_restart() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (tx, rx) = tokio::sync::watch::channel(TailnetStatus {
        enabled: true,
        source: SettingSource::Changed,
        healthy: false,
        state: BackendState::NeedsLogin,
        ..TailnetStatus::default()
    });
    let (router, state, secret, link_path) =
        onboarding_fixture(&temp, TailnetControl::pinned(rx), AddressSources::default()).await;
    let (_, cookie) = start_setup_cookie(&router, &secret).await;

    let current = send_json(
        &router,
        Method::POST,
        "/api/v1/setup/address",
        Some(&cookie),
        Some(SETUP_ORIGIN),
        json!({ "address": { "kind": "current" } }),
    )
    .await;
    assert_eq!(current.status, StatusCode::OK);
    assert_eq!(current.json()["data"]["restart"], false);
    assert!(!state.restart_requested());

    let not_ready = send_json(
        &router,
        Method::POST,
        "/api/v1/setup/address",
        Some(&cookie),
        Some(SETUP_ORIGIN),
        json!({ "address": { "kind": "tailnet" } }),
    )
    .await;
    not_ready.assert_error(StatusCode::CONFLICT, "setup_address_not_ready");

    tx.send_replace(TailnetStatus {
        enabled: true,
        source: SettingSource::Changed,
        healthy: true,
        state: BackendState::Running,
        dns_name: Some("piqueld.tail.ts.net.".into()),
        url: Some("https://piqueld.tail.ts.net".into()),
        ..TailnetStatus::default()
    });
    let colliding = send_json(
        &router,
        Method::POST,
        "/api/v1/setup/address",
        Some(&cookie),
        Some(SETUP_ORIGIN),
        json!({ "address": { "kind": "tailnet" }, "mcp_hostname": "piqueld.tail.ts.net" }),
    )
    .await;
    colliding.assert_error(StatusCode::CONFLICT, "hostname_conflict");
    let enabled = change_routes(&router, &cookie, json!({"kind":"ports"})).await;
    assert_eq!(
        enabled.json()["data"]["public"]["enabled"],
        true,
        "{}",
        enabled.text()
    );
    let switched = send_json(
        &router,
        Method::POST,
        "/api/v1/setup/address",
        Some(&cookie),
        Some(SETUP_ORIGIN),
        json!({ "address": { "kind": "tailnet" }, "mcp_hostname": "mcp.example.com" }),
    )
    .await;
    assert_eq!(switched.status, StatusCode::OK, "{}", switched.text());
    let data = &switched.json()["data"];
    assert_eq!(data["url"], "https://piqueld.tail.ts.net");
    assert_eq!(data["restart"], true);
    let onboarding_url = data["onboarding_url"]
        .as_str()
        .expect("fresh onboarding URL returned");
    assert!(onboarding_url.starts_with("https://piqueld.tail.ts.net/dashboard/auth#invite="));
    assert_ne!(
        onboarding_url.split_once("#invite=").map(|(_, s)| s),
        Some(secret.as_str())
    );
    assert_eq!(
        std::fs::read_to_string(&link_path)
            .expect("setup-link")
            .trim(),
        onboarding_url
    );
    assert!(state.restart_requested());
    assert_eq!(
        open_store(&temp).await.addresses().await.expect("read"),
        piqueld_store::Addresses {
            dashboard_hostname: None,
            public_url: Some("https://piqueld.tail.ts.net".into()),
            mcp_hostname: Some(Hostname::parse("mcp.example.com").expect("hostname")),
            webhook_hostname: None,
        }
    );
    assert_eq!(
        get_setup(&router, Some(&cookie)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

/// The setup link says how a browser reaches it: the loopback listener when it
/// serves the dashboard's origin, nothing when the origin is on localhost and
/// the listener is off, and the origin itself when the configuration file sets
/// it or it is HTTPS. Choosing localhost is refused while the listener is off.
#[tokio::test]
async fn the_setup_link_follows_the_listener_and_localhost_needs_it() {
    use piqueld_core::auth::SetupLinkAccess::{ListenerOff, Localhost, Origin};
    let temp = tempfile::tempdir().expect("tempdir");
    let store = open_store(&temp).await;
    let state = api_state(
        &temp,
        Arc::clone(&store),
        Arc::new(FakeRuntime::new(&store)),
    )
    .await;
    let config = |toml: &str| DaemonConfig::from_toml(toml).expect("config parses");
    let on = config("[server]\nlisten_mode = 'localhost'");
    let moved = config("[server]\nlisten_mode = 'localhost'\nport = 7900");
    let off = config("");
    for (config, url, sources, access) in [
        (
            &on,
            SETUP_ORIGIN,
            AddressSources::default(),
            Localhost { port: 7845 },
        ),
        (&off, SETUP_ORIGIN, AddressSources::default(), ListenerOff),
        (
            &moved,
            "http://localhost:7900",
            AddressSources::default(),
            Localhost { port: 7900 },
        ),
        (&moved, SETUP_ORIGIN, CONFIGURED, Origin),
        (
            &off,
            "https://piqueld.tail.ts.net",
            AddressSources::default(),
            Origin,
        ),
    ] {
        let state = state
            .clone()
            .with_configuration(config)
            .with_public_url(url)
            .with_address_sources(sources);
        assert_eq!(
            state.dashboard_access().await.expect("access"),
            access,
            "{url} {:?}",
            config.server
        );
    }

    let temp = tempfile::tempdir().expect("tempdir");
    let (_tx, rx) = tokio::sync::watch::channel(TailnetStatus::default());
    let (router, state, secret, _) =
        onboarding_fixture(&temp, TailnetControl::pinned(rx), AddressSources::default()).await;
    let (status, cookie) = start_setup_cookie(&router, &secret).await;
    assert!(status.json()["data"].get("localhost").is_none());
    let refused = send_json(
        &router,
        Method::POST,
        "/api/v1/setup/address",
        Some(&cookie),
        Some(SETUP_ORIGIN),
        json!({ "address": { "kind": "localhost" } }),
    )
    .await;
    refused.assert_error(StatusCode::CONFLICT, "setup_address_not_ready");
    assert!(!state.restart_requested());
}

/// Before the first account exists, the setup link says a chosen tailnet
/// address piqueld's node doesn't serve is pending, and the host operator
/// moves the dashboard back to localhost over the Unix socket, rotating the
/// link and restarting. Once an account exists, that is refused.
#[tokio::test]
async fn the_host_operator_moves_a_pending_address_back_to_localhost() {
    const TAILNET: &str = "https://piqueld.tail.ts.net";
    let temp = tempfile::tempdir().expect("tempdir");
    let store = open_store(&temp).await;
    let stored = piqueld_store::Addresses {
        public_url: Some(TAILNET.into()),
        ..piqueld_store::Addresses::default()
    };
    store
        .set_addresses(piqueld_store::Actor::Setup, &stored, None)
        .await
        .expect("store");
    let (_tx, rx) = tokio::sync::watch::channel(TailnetStatus {
        enabled: true,
        source: SettingSource::Changed,
        state: BackendState::NeedsLogin,
        ..TailnetStatus::default()
    });
    let config = DaemonConfig::from_toml("[server]\nlisten_mode = 'localhost'").expect("config");
    let state = api_state(
        &temp,
        Arc::clone(&store),
        Arc::new(FakeRuntime::new(&store)),
    )
    .await
    .with_public_url(TAILNET)
    .with_configuration(&config)
    .with_address_sources(AddressSources {
        public_url: SettingSource::Changed,
        mcp_hostname: SettingSource::Default,
        webhook_hostname: SettingSource::Default,
    })
    .with_tailnet(TailnetControl::pinned(rx));
    let auth = Auth::new(&store, TAILNET).expect("auth builds");
    auth.prepare_setup(&temp.path().join("setup-link"))
        .await
        .expect("setup link prepares");
    let unix = state.clone().api_router(auth);
    let (operator, _) = unix_peers();
    let link = || Request::get("/api/v1/auth/setup-link");
    let (status, pending, _) = as_peer(&unix, link(), Some(operator), None).await;
    assert_eq!(status, 200, "{pending}");
    assert_eq!(
        pending["access"],
        json!({ "kind": "pending", "listener": 7845 })
    );

    let localhost = || json!({ "address": { "kind": "localhost" } });
    let address = || Request::post("/api/v1/setup/address");
    let (status, moved, _) = as_peer(&unix, address(), Some(operator), Some(localhost())).await;
    assert_eq!(status, 200, "{moved}");
    assert_eq!(moved["data"]["url"], "http://localhost:7845");
    assert_eq!(moved["data"]["restart"], true);
    assert!(
        moved["data"]["onboarding_url"]
            .as_str()
            .is_some_and(|url| url.starts_with("http://localhost:7845/dashboard/auth#invite="))
    );
    assert!(state.restart_requested());
    assert_eq!(
        store.addresses().await.expect("read"),
        piqueld_store::Addresses::default()
    );

    execute(
        &database(&temp),
        "UPDATE auth_setup SET initialized=1 WHERE singleton=1",
    )
    .await;
    let (status, done, _) = as_peer(&unix, address(), Some(operator), Some(localhost())).await;
    assert_eq!(
        (status, &done["code"]),
        (409, &json!("setup_completed")),
        "{done}"
    );
    assert_eq!(as_peer(&unix, link(), Some(operator), None).await.0, 409);
}

/// When the configuration file pins `auth.public_url` and
/// `ingress.mcp_hostname`, changing either is refused with 409
/// `integration_pinned`.
#[tokio::test]
async fn pinned_addresses_refuse_changes() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (_tx, rx) = tokio::sync::watch::channel(TailnetStatus {
        enabled: true,
        source: SettingSource::Configured,
        healthy: true,
        state: BackendState::Running,
        dns_name: Some("piqueld.tail.ts.net.".into()),
        url: Some("https://piqueld.tail.ts.net".into()),
        ..TailnetStatus::default()
    });
    let (router, _state, secret, _) =
        onboarding_fixture(&temp, TailnetControl::pinned(rx), CONFIGURED).await;
    let (_, cookie) = start_setup_cookie(&router, &secret).await;
    for request in [
        json!({ "address": { "kind": "tailnet" } }),
        json!({ "address": { "kind": "custom", "hostname": "dashboard.example.com" } }),
        json!({ "address": { "kind": "current" }, "mcp_hostname": "mcp.example.com" }),
    ] {
        let pinned = send_json(
            &router,
            Method::POST,
            "/api/v1/setup/address",
            Some(&cookie),
            Some(SETUP_ORIGIN),
            request,
        )
        .await;
        pinned.assert_error(StatusCode::CONFLICT, "integration_pinned");
    }
}

/// An invalid `Authorization: Bearer` header keeps its precedence and must
/// neither bypass the missing-`Origin` CSRF check nor fall back to
/// `AuthCookie::Setup`, while a stale `piqueld_session_*` cookie from a
/// previous installation on the same origin is cleared by `start_session` and
/// never breaks a live setup session.
#[tokio::test]
async fn bearer_header_does_not_fall_back_to_setup_cookie_or_bypass_csrf() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (router, _state, secret, _) = onboarding_fixture(
        &temp,
        TailnetControl::pinned(tokio::sync::watch::channel(TailnetStatus::default()).1),
        AddressSources::default(),
    )
    .await;
    let (started, cookie) = start_setup_cookie(&router, &secret).await;
    assert_eq!(
        cookie_pair(&started, "piqueld_session_7845=").as_deref(),
        Some("piqueld_session_7845="),
        "start_session clears any stale session cookie"
    );

    let stale_jar = format!("piqueld_session_7845=stale-previous-install; {cookie}");
    assert_eq!(
        get_setup(&router, Some(&stale_jar)).await.status,
        StatusCode::OK
    );
    let register = send_json(
        &router,
        Method::POST,
        "/api/v1/auth/register/start",
        Some(&stale_jar),
        Some(SETUP_ORIGIN),
        json!({ "username": "alice", "display_name": "Alice", "passkey_name": "Laptop" }),
    )
    .await;
    assert_eq!(register.status, StatusCode::OK, "{}", register.text());

    let response = router
        .send(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/setup/address")
                .header("host", "localhost:7845")
                .header("cookie", &cookie)
                .header("authorization", "Bearer bogus")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"address":{"kind":"current"}}"#))
                .expect("request"),
        )
        .await;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
}

/// If writing the rotated `setup-link` file fails, `apply_setup_address` must
/// leave SQLite (`public_url` and `auth_setup.secret_hash`) untouched so the
/// existing setup secret keeps working and no split-brain URL is committed.
#[tokio::test]
async fn setup_link_write_failure_does_not_commit_public_url_or_rotate_secret() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (_tx, rx) = tokio::sync::watch::channel(TailnetStatus {
        enabled: true,
        source: SettingSource::Changed,
        healthy: true,
        state: BackendState::Running,
        dns_name: Some("piqueld.tail.ts.net.".into()),
        url: Some("https://piqueld.tail.ts.net".into()),
        ..TailnetStatus::default()
    });
    let (router, state, secret, link_path) =
        onboarding_fixture(&temp, TailnetControl::pinned(rx), AddressSources::default()).await;
    let (_, cookie) = start_setup_cookie(&router, &secret).await;

    std::fs::remove_file(&link_path).expect("remove setup-link file");
    std::fs::create_dir(&link_path).expect("replace setup-link with directory");

    let failed = send_json(
        &router,
        Method::POST,
        "/api/v1/setup/address",
        Some(&cookie),
        Some(SETUP_ORIGIN),
        json!({ "address": { "kind": "tailnet" } }),
    )
    .await;
    assert_eq!(failed.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!state.restart_requested());
    assert_eq!(
        open_store(&temp).await.addresses().await.expect("read"),
        piqueld_store::Addresses::default()
    );

    let (restarted_session, _) = start_setup_cookie(&router, &secret).await;
    assert_eq!(restarted_session.status, StatusCode::OK);
}

/// While setup is open, the dashboard CSP permits probing the newly chosen
/// origin and `/health` permits cross-origin reads; both tighten immediately
/// once the first account exists.
#[tokio::test]
async fn onboarding_csp_and_health_cors_tighten_once_initialized() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (router, _state, _secret, _) = onboarding_fixture(
        &temp,
        TailnetControl::pinned(tokio::sync::watch::channel(TailnetStatus::default()).1),
        AddressSources::default(),
    )
    .await;

    let shell = router
        .send(
            Request::builder()
                .uri("/dashboard/auth")
                .header("host", "localhost:7845")
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(shell.status, StatusCode::OK);
    let open_csp = shell.header("content-security-policy").expect("CSP header");
    assert!(
        open_csp.contains("connect-src 'self' https: http://localhost:*;"),
        "{open_csp}"
    );
    let open_health = router
        .send(
            Request::builder()
                .uri("/health")
                .header("host", "localhost:7845")
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(open_health.status, StatusCode::OK);
    assert_eq!(open_health.header("access-control-allow-origin"), Some("*"));

    execute(
        &database(&temp),
        "UPDATE auth_setup SET initialized=1 WHERE singleton=1",
    )
    .await;

    let closed_shell = router
        .send(
            Request::builder()
                .uri("/dashboard/auth")
                .header("host", "localhost:7845")
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    let closed_csp = closed_shell
        .header("content-security-policy")
        .expect("CSP header");
    assert!(closed_csp.contains("connect-src 'self';"), "{closed_csp}");
    let closed_health = router
        .send(
            Request::builder()
                .uri("/health")
                .header("host", "localhost:7845")
                .body(Body::empty())
                .expect("request"),
        )
        .await;
    assert_eq!(closed_health.status, StatusCode::OK);
    assert_eq!(closed_health.header("access-control-allow-origin"), None);
}

/// An uninitialized daemon at [`SETUP_ORIGIN`] with `config`, `tailnet` and
/// `sources`, served over its Unix socket, and its state.
async fn socket_fixture(
    temp: &TempDir,
    config: &str,
    tailnet: TailnetControl,
    sources: AddressSources,
) -> (axum::Router, ApiState) {
    let store = open_store(temp).await;
    let config = DaemonConfig::from_toml(config).expect("config parses");
    let state = api_state(temp, Arc::clone(&store), Arc::new(FakeRuntime::new(&store)))
        .await
        .with_public_url(SETUP_ORIGIN)
        .with_configuration(&config)
        .with_address_sources(sources)
        .with_tailnet(tailnet);
    let auth = Auth::new(&store, SETUP_ORIGIN).expect("auth builds");
    auth.prepare_setup(&temp.path().join("setup-link"))
        .await
        .expect("setup link prepares");
    (state.clone().api_router(auth), state)
}

/// Posts `body` to `path` on `router` as the Unix peer `uid`, returning the
/// status and the response's `data`, or its error body.
async fn post_as(
    router: &axum::Router,
    uid: u32,
    path: &str,
    body: serde_json::Value,
) -> (u16, serde_json::Value) {
    let (status, body, _) = as_peer(router, Request::post(path), Some(uid), Some(body)).await;
    let data = body.get("data").cloned().unwrap_or(body);
    (status, data)
}

/// Each step's `[id, state, automatic]`.
fn step_states(plan: &serde_json::Value) -> Vec<serde_json::Value> {
    plan["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .map(|step| json!([step["id"], step["state"], step["automatic"]]))
        .collect()
}

/// The host operator works toward a tailnet address from a fresh install:
/// without a goal, setup infers localhost, which is done but for the first
/// account; asked for Tailscale, it connects a dedicated node and takes
/// nothing more while the node starts; asked again without a goal, it
/// keeps the dashboard where it is. A stranger on the socket is
/// refused.
#[tokio::test]
async fn setup_connects_a_tailnet_node_and_resumes_toward_it() {
    let temp = tempfile::tempdir().expect("tempdir");
    let programs = tailnet::programs(temp.path(), &TailscaleProgram::ALL);
    let (control, _supervisor) = TailnetControl::connectable(programs);
    let (unix, state) = socket_fixture(
        &temp,
        "[server]\nlisten_mode = 'localhost'",
        control,
        AddressSources::default(),
    )
    .await;
    let (operator, stranger) = unix_peers();
    let tailscale = json!({ "goal": { "kind": "tailscale", "hostname": "home" } });
    let (status, _) = post_as(&unix, stranger, "/api/v1/setup/plan", tailscale.clone()).await;
    assert_eq!(status, 401);

    let (status, plan) = post_as(&unix, operator, "/api/v1/setup/plan", json!({})).await;
    assert_eq!(status, 200, "{plan}");
    assert_eq!(plan["goal"], json!({ "kind": "localhost" }));
    assert_eq!(
        step_states(&plan),
        [
            json!(["address", "ready", false]),
            json!(["access", "ready", false]),
            json!(["account", "pending", false]),
        ]
    );

    let (_, plan) = post_as(&unix, operator, "/api/v1/setup/plan", tailscale.clone()).await;
    assert_eq!(
        step_states(&plan),
        [
            json!(["tailnet_node", "pending", true]),
            json!(["address", "pending", false]),
            json!(["access", "pending", false]),
            json!(["account", "pending", false]),
        ]
    );
    let (status, advanced) =
        post_as(&unix, operator, "/api/v1/setup/advance", tailscale.clone()).await;
    assert_eq!(status, 200, "{advanced}");
    assert_eq!(advanced["applied"], "tailnet_node");
    assert_eq!(
        step_states(&advanced["plan"])[0],
        json!(["tailnet_node", "pending", false])
    );
    assert_eq!(
        state.tailnet_status().hostname.map(|name| name.to_string()),
        Some("home".to_owned())
    );
    let (_, waiting) = post_as(&unix, operator, "/api/v1/setup/advance", tailscale).await;
    assert!(waiting.get("applied").is_none(), "{waiting}");
    assert!(!state.restart_requested());

    let (_, resumed) = post_as(&unix, operator, "/api/v1/setup/plan", json!({})).await;
    assert_eq!(resumed["goal"], json!({ "kind": "localhost" }));
}

/// A node the configuration file runs satisfies the tailnet step, so
/// advancing moves the dashboard to it, rotating the link and restarting;
/// the plan then says piqueld is restarting. Once the first account exists,
/// setup is closed.
#[tokio::test]
async fn setup_moves_the_dashboard_to_a_pinned_running_node_then_closes() {
    const TAILNET: &str = "https://piqueld.tail.ts.net";
    let temp = tempfile::tempdir().expect("tempdir");
    let (_tx, rx) = tokio::sync::watch::channel(TailnetStatus {
        enabled: true,
        source: SettingSource::Configured,
        healthy: true,
        state: BackendState::Running,
        dns_name: Some("piqueld.tail.ts.net.".into()),
        url: Some(TAILNET.into()),
        ..TailnetStatus::default()
    });
    let (unix, state) = socket_fixture(
        &temp,
        "[server]\nlisten_mode = 'localhost'",
        TailnetControl::pinned(rx),
        AddressSources::default(),
    )
    .await;
    let (operator, _) = unix_peers();
    let tailscale = json!({ "goal": { "kind": "tailscale" } });
    let (status, advanced) =
        post_as(&unix, operator, "/api/v1/setup/advance", tailscale.clone()).await;
    assert_eq!(status, 200, "{advanced}");
    assert_eq!(advanced["applied"], "address");
    assert_eq!(advanced["plan"]["restarting"], true);
    assert_eq!(
        step_states(&advanced["plan"])[..2],
        [
            json!(["tailnet_node", "ready", false]),
            json!(["address", "pending", false]),
        ]
    );
    assert!(state.restart_requested());
    assert_eq!(
        open_store(&temp)
            .await
            .addresses()
            .await
            .expect("read")
            .public_url,
        Some(TAILNET.into())
    );
    let link = std::fs::read_to_string(temp.path().join("setup-link")).expect("setup-link");
    assert!(link.starts_with(&format!("{TAILNET}/dashboard/auth#invite=")));

    execute(
        &database(&temp),
        "UPDATE auth_setup SET initialized=1 WHERE singleton=1",
    )
    .await;
    for path in ["/api/v1/setup/plan", "/api/v1/setup/advance"] {
        let (status, done) = post_as(&unix, operator, path, tailscale.clone()).await;
        assert_eq!((status, &done["code"]), (409, &json!("setup_completed")));
    }
}

/// A browser reads a plan whose next step is the tailnet node, which then
/// comes up: advancing takes the address step instead, and answers with the
/// rotated link that replaces the browser's session. `/health` names that
/// link only once piqueld restarts with it, so a browser can tell this
/// installation at the new address from another, or from the stopping one.
#[tokio::test]
async fn advancing_a_plan_that_changed_hands_over_the_rotated_link() {
    const TAILNET: &str = "https://piqueld.tail.ts.net";
    let temp = tempfile::tempdir().expect("tempdir");
    let waiting = TailnetStatus {
        enabled: true,
        source: SettingSource::Changed,
        state: BackendState::NeedsLogin,
        ..TailnetStatus::default()
    };
    let (tailnet, rx) = tokio::sync::watch::channel(waiting);
    let (router, state, secret, link_path) =
        onboarding_fixture(&temp, TailnetControl::pinned(rx), AddressSources::default()).await;
    let (_, cookie) = start_setup_cookie(&router, &secret).await;
    let step = async |path| {
        let goal = json!({ "goal": { "kind": "tailscale" } });
        let origin = Some(SETUP_ORIGIN);
        send_json(&router, Method::POST, path, Some(&cookie), origin, goal).await
    };
    let read = step("/api/v1/setup/plan").await.json();
    assert_eq!(
        step_states(&read["data"])[0],
        json!(["tailnet_node", "pending", false])
    );

    tailnet.send_modify(|status| {
        status.healthy = true;
        status.state = BackendState::Running;
        status.url = Some(TAILNET.into());
    });
    let advanced = step("/api/v1/setup/advance").await;
    assert_eq!(advanced.status, StatusCode::OK, "{}", advanced.text());
    assert_eq!(
        cookie_pair(&advanced, "piqueld_setup_7845=").as_deref(),
        Some("piqueld_setup_7845=")
    );
    let data = &advanced.json()["data"];
    assert_eq!(data["applied"], "address");
    let address = &data["address"];
    assert_eq!(
        (&address["url"], &address["restart"]),
        (&json!(TAILNET), &json!(true))
    );
    let link = address["onboarding_url"].as_str().expect("rotated link");
    let rotated = link
        .strip_prefix(&format!("{TAILNET}/dashboard/auth#invite="))
        .expect("the link opens onboarding at the new address");
    assert!(!data["plan"].to_string().contains(rotated));
    assert_eq!(
        std::fs::read_to_string(&link_path)
            .expect("setup-link")
            .trim(),
        link
    );
    assert_eq!(
        get_setup(&router, Some(&cookie)).await.status,
        StatusCode::UNAUTHORIZED
    );

    let setup_id = async |router: &axum::Router| {
        let health = send_json(router, Method::GET, "/health", None, None, json!(null)).await;
        health.json()["setup_id"].clone()
    };
    let expected = &address["setup_id"];
    assert!(expected.is_string());
    assert_ne!(&setup_id(&router).await, expected);

    let store = open_store(&temp).await;
    let auth = Auth::new(&store, TAILNET).expect("auth builds");
    auth.prepare_setup(&link_path).await.expect("setup resumes");
    let restarted = state
        .with_public_url(TAILNET)
        .web_router(UiAssets::Embedded(TEST_BUNDLE), auth);
    assert_eq!(&setup_id(&restarted).await, expected);
    let started = send_json(
        &restarted,
        Method::POST,
        "/api/v1/setup/session",
        None,
        Some(TAILNET),
        json!({ "secret": rotated }),
    )
    .await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.text());

    execute(
        &database(&temp),
        "UPDATE auth_setup SET initialized=1 WHERE singleton=1",
    )
    .await;
    assert!(setup_id(&router).await.is_null());
}

/// Settings setup can't change block their steps with the setting to
/// change, and advancing takes nothing: a localhost listener that is off,
/// a configured address, even on another localhost port, and, for a custom
/// domain, no DNS provider; setup never turns public traffic on.
#[tokio::test]
async fn pinned_and_missing_prerequisites_block_setup_without_changes() {
    let pinned = || TailnetControl::pinned(tokio::sync::watch::channel(TailnetStatus::default()).1);
    let (operator, _) = unix_peers();
    let blocked = |plan: &serde_json::Value| {
        plan["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .filter(|step| step["state"] == "blocked")
            .map(|step| json!([step["id"], step["action"]]))
            .collect::<Vec<_>>()
    };
    let configure = |key: &str| json!({ "kind": "configure", "key": key });

    let temp = tempfile::tempdir().expect("tempdir");
    let (unix, _) = socket_fixture(&temp, "", pinned(), AddressSources::default()).await;
    let (_, localhost) = post_as(
        &unix,
        operator,
        "/api/v1/setup/plan",
        json!({ "goal": { "kind": "localhost" } }),
    )
    .await;
    assert_eq!(
        blocked(&localhost),
        [json!(["address", configure("server.listen_mode")])]
    );

    let temp = tempfile::tempdir().expect("tempdir");
    let (unix, state) = socket_fixture(
        &temp,
        "[server]\nlisten_mode = 'localhost'",
        pinned(),
        CONFIGURED,
    )
    .await;
    let domain = json!({ "goal": { "kind": "domain", "hostname": "dashboard.example.com" } });
    let (status, advanced) = post_as(&unix, operator, "/api/v1/setup/advance", domain).await;
    assert_eq!(status, 200, "{advanced}");
    assert!(advanced.get("applied").is_none(), "{advanced}");
    let plan = &advanced["plan"];
    assert_eq!(
        blocked(plan),
        [
            json!([
                "dns_zone",
                { "kind": "command", "command": "piquelctl dns provider set <name> --cloudflare" }
            ]),
            json!(["address", configure("auth.public_url")]),
        ]
    );
    assert_eq!(
        step_states(plan)[1],
        json!(["private_routes", "pending", true])
    );
    assert!(!state.restart_requested());
    let settings = open_store(&temp).await.settings().ingress;
    assert!(!settings.public && !settings.private);

    let elsewhere = state.clone().with_public_url("http://localhost:9999");
    let plan = elsewhere
        .setup_plan(Some(piqueld_core::api::SetupGoal::Localhost))
        .await
        .expect("plan");
    assert_eq!(
        (plan.steps[0].state, plan.steps[0].action.clone()),
        (
            CheckState::Blocked,
            Some(CheckAction::configure("auth.public_url"))
        )
    );
    let tailscale = json!({ "goal": { "kind": "tailscale" } });
    let (_, advanced) = post_as(&unix, operator, "/api/v1/setup/advance", tailscale).await;
    assert!(advanced.get("applied").is_none(), "{advanced}");
    assert_eq!(
        step_states(&advanced["plan"])[..2],
        [
            json!(["tailnet_node", "pending", true]),
            json!(["address", "blocked", false]),
        ]
    );
    let pinned_domain = state
        .clone()
        .with_public_url("https://dashboard.example.com");
    let plan = pinned_domain
        .setup_plan(Some(piqueld_core::api::SetupGoal::Tailscale {
            hostname: None,
        }))
        .await
        .expect("plan");
    assert_eq!(
        plan.next().map(|step| step.id),
        Some(piqueld_core::api::SetupStepId::Address)
    );
    let plan = pinned_domain
        .setup_plan(Some(piqueld_core::api::SetupGoal::Domain {
            hostname: Hostname::parse("dashboard.example.com").expect("hostname"),
        }))
        .await
        .expect("plan");
    assert!(
        step_states(&serde_json::to_value(plan).expect("plan serializes"))
            .contains(&json!(["address", "blocked", false]))
    );
    let plan = elsewhere.setup_plan(None).await.expect("plan");
    assert_eq!(plan.goal, None);
    assert_eq!(
        step_states(&serde_json::to_value(plan).expect("plan serializes"))[0],
        json!(["address", "ready", false])
    );
}
