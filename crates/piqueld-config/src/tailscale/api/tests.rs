use super::*;
use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use piqueld_core::manifest::RouteHostname;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

/// In-memory stand-in for Tailscale's OAuth and `vip-services` endpoints.
struct FakeTailscale {
    /// Stored services keyed by `svc:<name>`.
    services: Mutex<BTreeMap<String, VipService>>,
    /// Device approvals keyed by `(svc:<name>, device_id)`.
    approvals: Mutex<BTreeMap<(String, String), bool>>,
    /// Tags requested by `POST /api/v2/tailnet/-/keys`.
    auth_key_tags: Mutex<Vec<Vec<String>>>,
    /// Number of OAuth token exchanges served.
    token_requests: AtomicUsize,
    /// Token value currently accepted by API routes.
    valid_token: Mutex<String>,
}

impl FakeTailscale {
    /// Starts the fake server on an ephemeral loopback port.
    async fn start() -> (String, Arc<Self>) {
        let state = Arc::new(Self {
            services: Mutex::new(BTreeMap::new()),
            approvals: Mutex::new(BTreeMap::new()),
            auth_key_tags: Mutex::new(Vec::new()),
            token_requests: AtomicUsize::new(0),
            valid_token: Mutex::new(String::new()),
        });
        let router = Router::new()
            .route("/api/v2/oauth/token", post(oauth_token))
            .route("/api/v2/tailnet/-/vip-services", get(list_services))
            .route(
                "/api/v2/tailnet/-/vip-services/{name}",
                get(get_service).put(put_service).delete(delete_service),
            )
            .route(
                "/api/v2/tailnet/-/services/{name}/device/{device_id}/approved",
                post(approve_device),
            )
            .route("/api/v2/tailnet/-/keys", post(create_auth_key))
            .with_state(Arc::clone(&state));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("the fake server binds");
        let address = listener.local_addr().expect("the listener has an address");
        tokio::spawn(async move {
            drop(axum::serve(listener, router).await);
        });
        (format!("http://{address}"), state)
    }

    /// Checks that `headers` carries the currently valid bearer token.
    async fn authorized(&self, headers: &HeaderMap) -> bool {
        let expected = format!("Bearer {}", *self.valid_token.lock().await);
        headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            == Some(expected.as_str())
    }
}

async fn oauth_token(State(state): State<Arc<FakeTailscale>>, body: Bytes) -> (StatusCode, String) {
    let params: BTreeMap<String, String> =
        url::form_urlencoded::parse(&body).into_owned().collect();
    if params.get("grant_type").map(String::as_str) != Some("client_credentials")
        || params.get("client_id").map(String::as_str) != Some("cid-123")
        || params.get("client_secret").map(String::as_str) != Some("tskey-client-secret")
    {
        return (
            StatusCode::UNAUTHORIZED,
            r#"{"message":"invalid client credentials"}"#.into(),
        );
    }
    let count = state.token_requests.fetch_add(1, Ordering::SeqCst) + 1;
    let token = format!("tskey-api-{count}");
    *state.valid_token.lock().await = token.clone();
    (
        StatusCode::OK,
        serde_json::json!({
            "access_token": token,
            "token_type": "Bearer",
            "expires_in": 3600
        })
        .to_string(),
    )
}

async fn list_services(
    State(state): State<Arc<FakeTailscale>>,
    headers: HeaderMap,
) -> (StatusCode, String) {
    if !state.authorized(&headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            r#"{"message":"expired token"}"#.into(),
        );
    }
    let services: Vec<VipService> = state.services.lock().await.values().cloned().collect();
    (
        StatusCode::OK,
        serde_json::json!({ "vipServices": services }).to_string(),
    )
}

async fn get_service(
    State(state): State<Arc<FakeTailscale>>,
    headers: HeaderMap,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> (StatusCode, String) {
    if !state.authorized(&headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            r#"{"message":"expired token"}"#.into(),
        );
    }
    match state.services.lock().await.get(&name) {
        Some(service) => (
            StatusCode::OK,
            serde_json::to_string(service).expect("service serializes"),
        ),
        None => (
            StatusCode::NOT_FOUND,
            r#"{"message":"vip service not found"}"#.into(),
        ),
    }
}

async fn put_service(
    State(state): State<Arc<FakeTailscale>>,
    headers: HeaderMap,
    axum::extract::Path(name): axum::extract::Path<String>,
    body: Bytes,
) -> (StatusCode, String) {
    if !state.authorized(&headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            r#"{"message":"expired token"}"#.into(),
        );
    }
    let mut service: VipService = serde_json::from_slice(&body).expect("valid service JSON");
    assert_eq!(service.name, name);
    let mut map = state.services.lock().await;
    if let Some(existing) = map.get(&name) {
        assert_eq!(
            service.addrs, existing.addrs,
            "updating an existing service must preserve its assigned addrs"
        );
    } else if service.addrs.is_empty() {
        service.addrs = vec!["100.100.0.1".into(), "fd7a:115c:a1e0::1".into()];
    }
    map.insert(name, service);
    (StatusCode::OK, "{}".into())
}

async fn delete_service(
    State(state): State<Arc<FakeTailscale>>,
    headers: HeaderMap,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> (StatusCode, String) {
    if !state.authorized(&headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            r#"{"message":"expired token"}"#.into(),
        );
    }
    match state.services.lock().await.remove(&name) {
        Some(_) => (StatusCode::OK, "{}".into()),
        None => (
            StatusCode::NOT_FOUND,
            r#"{"message":"vip service not found"}"#.into(),
        ),
    }
}

async fn approve_device(
    State(state): State<Arc<FakeTailscale>>,
    headers: HeaderMap,
    axum::extract::Path((name, device_id)): axum::extract::Path<(String, String)>,
    body: Bytes,
) -> (StatusCode, String) {
    if !state.authorized(&headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            r#"{"message":"expired token"}"#.into(),
        );
    }
    let body: serde_json::Value = serde_json::from_slice(&body).expect("valid approval JSON");
    let approved = body
        .get("approved")
        .and_then(serde_json::Value::as_bool)
        .expect("approved boolean");
    state
        .approvals
        .lock()
        .await
        .insert((name, device_id), approved);
    (StatusCode::OK, "{}".into())
}

async fn create_auth_key(
    State(state): State<Arc<FakeTailscale>>,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, String) {
    if !state.authorized(&headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            r#"{"message":"expired token"}"#.into(),
        );
    }
    let body: serde_json::Value = serde_json::from_slice(&body).expect("valid key JSON");
    let create = &body["capabilities"]["devices"]["create"];
    assert_eq!(create["reusable"], false);
    assert_eq!(create["ephemeral"], false);
    assert_eq!(create["preauthorized"], true);
    let tags: Vec<String> = create["tags"]
        .as_array()
        .expect("tags array")
        .iter()
        .map(|value| value.as_str().expect("string tag").to_owned())
        .collect();
    state.auth_key_tags.lock().await.push(tags);
    (
        StatusCode::OK,
        r#"{"key":"tskey-auth-minted-1"}"#.to_owned(),
    )
}

fn service(hostname: &str) -> TailnetService {
    RouteHostname::parse(hostname)
        .expect("hostname parses")
        .tailnet_service()
        .expect("tailnet service")
}

#[test]
fn tailnet_tag_validation() {
    assert_eq!(
        TailnetTag::parse("tag:piqueld-service")
            .expect("valid tag")
            .as_str(),
        "tag:piqueld-service"
    );
    for invalid in [
        "piqueld-service",
        "tag:",
        "tag:1bad",
        "tag:bad_tag",
        "tag:bad tag",
    ] {
        TailnetTag::parse(invalid).expect_err("invalid tag must be rejected");
    }
}

#[tokio::test]
async fn oauth_caching_retry_and_vip_service_round_trip() {
    let (base_url, state) = FakeTailscale::start().await;
    let api = TailscaleApi::with_base_url("cid-123".into(), "tskey-client-secret".into(), base_url)
        .expect("client builds");

    let notes = service("notes.tail1234.ts.net");
    assert_eq!(api.get_service(&notes).await.expect("get succeeds"), None);
    assert_eq!(state.token_requests.load(Ordering::SeqCst), 1);

    let created = VipService {
        name: notes.to_string(),
        addrs: Vec::new(),
        comment: "Managed by piqueld".into(),
        annotations: BTreeMap::from([("piqueld.dev/installation".into(), "inst-1".into())]),
        ports: vec!["tcp:443".into(), "tcp:80".into()],
        tags: vec!["tag:piqueld-service".into()],
    };
    api.upsert_service(&created).await.expect("create succeeds");
    assert_eq!(
        state.token_requests.load(Ordering::SeqCst),
        1,
        "cached token is reused"
    );

    let fetched = api
        .get_service(&notes)
        .await
        .expect("get succeeds")
        .expect("service exists");
    assert_eq!(fetched.addrs, vec!["100.100.0.1", "fd7a:115c:a1e0::1"]);
    assert_eq!(fetched.tags, vec!["tag:piqueld-service"]);

    let listed = api.list_services().await.expect("list succeeds");
    assert_eq!(listed, vec![fetched.clone()]);

    *state.valid_token.lock().await = "revoked-by-server".into();
    let mut updated = fetched;
    updated.tags = vec!["tag:piqueld-v2".into()];
    api.upsert_service(&updated)
        .await
        .expect("401 refreshes token and retries");
    assert_eq!(state.token_requests.load(Ordering::SeqCst), 2);

    api.set_service_device_approval(&notes, "n12345CNTRL", true)
        .await
        .expect("device approval succeeds");
    assert_eq!(
        state
            .approvals
            .lock()
            .await
            .get(&(notes.to_string(), "n12345CNTRL".into())),
        Some(&true)
    );

    let tag = TailnetTag::parse("tag:piqueld").expect("valid tag");
    let key = api
        .create_auth_key(&tag, "piqueld apps node")
        .await
        .expect("auth key creation succeeds");
    assert_eq!(key.as_str(), "tskey-auth-minted-1");
    assert_eq!(
        *state.auth_key_tags.lock().await,
        vec![vec!["tag:piqueld".to_owned()]]
    );

    api.delete_service(&notes).await.expect("delete succeeds");
    api.delete_service(&notes)
        .await
        .expect("deleting missing service is idempotent");
    assert_eq!(
        api.list_services().await.expect("list succeeds"),
        Vec::new()
    );
}
