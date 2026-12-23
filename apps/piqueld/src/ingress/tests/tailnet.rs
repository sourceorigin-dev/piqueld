//! Routes on Tailscale Services' `ts.net` hostnames, whose certificates come
//! from the apps node instead of DNS-01.
use super::*;
use piqueld_config::tailscale::FakeLocalApi;

/// The hostname of `svc:notes` in the apps node's tailnet.
const NOTES: &str = "notes.tail1234.ts.net";

/// A private ingress whose apps node is `fake`, reached through a link at the
/// node's socket.
fn ingress_with_node(engine: &Engine, fake: &FakeLocalApi) -> Ingress {
    let ingress = engine.ingress(true).with_private(&private_config());
    let socket = node::Node::socket(&ingress.directory);
    std::fs::create_dir_all(socket.parent().expect("the socket has a directory"))
        .expect("the run directory is created");
    std::os::unix::fs::symlink(fake.socket(), &socket).expect("the socket is linked");
    ingress
}

#[tokio::test]
async fn the_first_pass_keeps_services_the_running_node_already_advertises() {
    let engine = Engine::unused().await;
    let notes = private_ts_route(NOTES);
    let service = notes.hostname.tailnet_service().expect("Service");
    let mut mail = private_ts_route("mail.example.com");
    mail.tcp_ports.insert("993".parse().expect("TCP port"));
    let vip = engine
        .ingress(true)
        .service_for(&mail, service.tailnet())
        .expect("dedicated Service");
    engine
        .store
        .track_tailnet_service(&vip)
        .await
        .expect("tracked");
    let prefs = json!({"AdvertiseServices":[service.to_string(),vip.to_string()]}).to_string();
    let fake = FakeLocalApi::serve(&[
        ("/localapi/v0/status?peers=false", 200,
         r#"{"BackendState":"Running","Self":{"DNSName":"apps.tail1234.ts.net.","TailscaleIPs":["100.64.0.2"]}}"#),
        ("/localapi/v0/prefs", 200, &prefs),
    ]).expect("fake serves");
    let ingress = ingress_with_node(&engine, &fake);
    let node = ingress.node().expect("apps node");
    let mut legacy = private_ts_route("legacy.tail1234.ts.net");
    legacy.visibility = Visibility::Public;
    let table = [(
        EnvironmentId::parse("env-notes").expect("id"),
        vec![notes, mail, legacy],
    )]
    .into();
    let file = ingress.directory.join("tailscale/config/serve.json");
    std::fs::create_dir_all(file.parent().expect("directory")).expect("config directory");
    let before = serde_json::to_vec(&ingress.serve_configuration(&[service, vip].into(), &table))
        .expect("config");
    std::fs::write(&file, &before).expect("existing config");
    let current = ingress.node_status(node).await.expect("running");
    ingress
        .configure_node(node, &current, &table)
        .await
        .expect("configure");
    assert_eq!(std::fs::read(file).expect("serve configuration"), before);
    assert_eq!(
        fake.requests(),
        ["/localapi/v0/status?peers=false", "/localapi/v0/prefs"]
    );
}

/// The apps node is ready to issue certificates for the fixture's tailnet.
async fn running_apps_node(ingress: &Ingress) {
    let private = &mut ingress.health.write().await.private;
    private.healthy = true;
    private.dns_name = Some("apps.tail1234.ts.net".into());
}

#[tokio::test]
async fn a_tailscale_service_gets_its_certificate_from_the_apps_node() {
    let key = rcgen::KeyPair::generate().expect("the key is generated");
    let certificate = rcgen::CertificateParams::new(vec![NOTES.to_owned()])
        .expect("the parameters are valid")
        .self_signed(&key)
        .expect("the certificate is signed");
    let sec1 = openssl::pkey::PKey::private_key_from_pem(key.serialize_pem().as_bytes())
        .and_then(|key| key.ec_key()?.private_key_to_pem())
        .expect("the key converts to SEC 1, as tailscaled writes it");
    let pair = format!(
        "{}{}",
        String::from_utf8(sec1).expect("PEM is ASCII"),
        certificate.pem()
    );
    let path = format!("/localapi/v0/cert/{NOTES}?type=pair&min_validity=0s");
    let fake = FakeLocalApi::serve(&[(&path, 200, &pair)]).expect("the fake serves");
    let engine = Engine::unused().await;
    let ingress = ingress_with_node(&engine, &fake);
    running_apps_node(&ingress).await;
    let table = [(
        EnvironmentId::parse("env-notes").expect("id"),
        vec![private_ts_route(NOTES)],
    )]
    .into();
    let desired = ingress.dns_and_tailnet_hostnames(&table);

    ingress
        .maintain_certificates(
            &BTreeSet::new(),
            &desired,
            now_ms(),
            &CancellationToken::new(),
        )
        .await;

    let loaded = ingress.certificates.loaded(&desired, &BTreeSet::new());
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].0, certificate.pem());
    drop(fake);
    let restarted = engine.ingress(true).with_private(&private_config());
    let desired = restarted.dns_and_tailnet_hostnames(&table);
    assert_eq!(
        restarted.certificates.loaded(&desired, &BTreeSet::new()),
        loaded
    );
    restarted
        .maintain_certificates(
            &BTreeSet::new(),
            &desired,
            now_ms(),
            &CancellationToken::new(),
        )
        .await;
    assert_eq!(
        restarted.certificates.loaded(&desired, &BTreeSet::new()),
        loaded
    );
    assert_eq!(
        restarted
            .certificates
            .problem(&desired.first().cloned().expect("one hostname")),
        None
    );
}

#[tokio::test]
async fn an_unapproved_tailscale_service_says_what_to_approve() {
    let fake = FakeLocalApi::serve(&[]).expect("the fake serves");
    let engine = Engine::unused().await;
    let ingress = ingress_with_node(&engine, &fake);
    running_apps_node(&ingress).await;
    let hostname = RouteHostname::parse(NOTES).expect("the hostname parses");

    ingress
        .maintain_certificates(
            &BTreeSet::new(),
            &[hostname.clone()].into(),
            now_ms(),
            &CancellationToken::new(),
        )
        .await;

    let problem = ingress
        .certificates
        .problem(&hostname)
        .expect("the certificate failed");
    assert!(
        problem.contains("svc:notes must be defined in the Tailscale admin console"),
        "{problem}"
    );
}

/// Stand-in Tailscale API server for automatic Service lifecycle tests.
struct FakeServicesApi {
    /// Services currently stored in the fake tailnet, keyed by `svc:<name>`.
    services: Mutex<BTreeMap<String, piqueld_config::tailscale::VipService>>,
    /// Device approvals recorded via `POST /api/v2/tailnet/-/services/{name}/device/{id}/approved`.
    approvals: Mutex<BTreeMap<(String, String), bool>>,
    /// Tag lists requested via `POST /api/v2/tailnet/-/keys`.
    auth_keys: Mutex<Vec<Vec<String>>>,
    /// Rejects OAuth token requests when true.
    reject_oauth: std::sync::atomic::AtomicBool,
}

impl FakeServicesApi {
    /// Starts the fake Tailscale API on an ephemeral loopback port.
    async fn start() -> (String, Arc<Self>) {
        use axum::{
            Router,
            routing::{get, post},
        };
        let state = Arc::new(Self {
            services: Mutex::new(BTreeMap::new()),
            approvals: Mutex::new(BTreeMap::new()),
            auth_keys: Mutex::new(Vec::new()),
            reject_oauth: std::sync::atomic::AtomicBool::new(false),
        });
        let router = Router::new()
            .route("/api/v2/oauth/token", post(Self::oauth_token))
            .route("/api/v2/tailnet/-/vip-services", get(Self::list_services))
            .route(
                "/api/v2/tailnet/-/vip-services/{name}",
                get(Self::get_service)
                    .put(Self::put_service)
                    .delete(Self::delete_service),
            )
            .route(
                "/api/v2/tailnet/-/services/{name}/device/{device_id}/approved",
                post(Self::approve_device),
            )
            .route("/api/v2/tailnet/-/keys", post(Self::create_auth_key))
            .with_state(Arc::clone(&state));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("fake Tailscale API binds");
        let address = listener.local_addr().expect("listener has address");
        tokio::spawn(async move {
            drop(axum::serve(listener, router).await);
        });
        (format!("http://{address}"), state)
    }

    /// Issues or rejects an OAuth bearer token.
    fn oauth_token(
        axum::extract::State(state): axum::extract::State<Arc<Self>>,
    ) -> impl Future<Output = (http::StatusCode, String)> {
        if state.reject_oauth.load(std::sync::atomic::Ordering::SeqCst) {
            return std::future::ready((
                http::StatusCode::UNAUTHORIZED,
                r#"{"message":"invalid client secret"}"#.to_owned(),
            ));
        }
        std::future::ready((
            http::StatusCode::OK,
            r#"{"access_token":"tskey-api-test","token_type":"Bearer","expires_in":3600}"#
                .to_owned(),
        ))
    }

    /// Lists stored fake Tailscale Services.
    async fn list_services(
        axum::extract::State(state): axum::extract::State<Arc<Self>>,
    ) -> (http::StatusCode, String) {
        let list: Vec<_> = state.services.lock().await.values().cloned().collect();
        (
            http::StatusCode::OK,
            serde_json::json!({ "vipServices": list }).to_string(),
        )
    }

    /// Reads one stored fake Tailscale Service.
    async fn get_service(
        axum::extract::State(state): axum::extract::State<Arc<Self>>,
        axum::extract::Path(name): axum::extract::Path<String>,
    ) -> (http::StatusCode, String) {
        match state.services.lock().await.get(&name) {
            Some(service) => (
                http::StatusCode::OK,
                serde_json::to_string(service).expect("serializes"),
            ),
            None => (
                http::StatusCode::NOT_FOUND,
                r#"{"message":"not found"}"#.into(),
            ),
        }
    }

    /// Creates or updates one fake Tailscale Service.
    async fn put_service(
        axum::extract::State(state): axum::extract::State<Arc<Self>>,
        axum::extract::Path(name): axum::extract::Path<String>,
        body: axum::body::Bytes,
    ) -> (http::StatusCode, String) {
        let mut service: piqueld_config::tailscale::VipService =
            serde_json::from_slice(&body).expect("valid service JSON");
        if service.addrs.is_empty() {
            service.addrs = vec!["100.100.0.1".into()];
        }
        state.services.lock().await.insert(name, service);
        (http::StatusCode::OK, "{}".to_owned())
    }

    /// Deletes one fake Tailscale Service.
    async fn delete_service(
        axum::extract::State(state): axum::extract::State<Arc<Self>>,
        axum::extract::Path(name): axum::extract::Path<String>,
    ) -> (http::StatusCode, String) {
        match state.services.lock().await.remove(&name) {
            Some(_) => (http::StatusCode::OK, "{}".to_owned()),
            None => (
                http::StatusCode::NOT_FOUND,
                r#"{"message":"not found"}"#.to_owned(),
            ),
        }
    }

    /// Records a Service host device approval.
    async fn approve_device(
        axum::extract::State(state): axum::extract::State<Arc<Self>>,
        axum::extract::Path((name, device_id)): axum::extract::Path<(String, String)>,
        body: axum::body::Bytes,
    ) -> (http::StatusCode, String) {
        let value: serde_json::Value = serde_json::from_slice(&body).expect("valid approval JSON");
        let approved = value["approved"].as_bool().expect("approved bool");
        state
            .approvals
            .lock()
            .await
            .insert((name, device_id), approved);
        (http::StatusCode::OK, "{}".to_owned())
    }

    /// Records a minted auth key request.
    async fn create_auth_key(
        axum::extract::State(state): axum::extract::State<Arc<Self>>,
        body: axum::body::Bytes,
    ) -> (http::StatusCode, String) {
        let value: serde_json::Value = serde_json::from_slice(&body).expect("valid key JSON");
        let tags: Vec<String> = value["capabilities"]["devices"]["create"]["tags"]
            .as_array()
            .expect("tags array")
            .iter()
            .map(|tag| tag.as_str().expect("string tag").to_owned())
            .collect();
        state.auth_keys.lock().await.push(tags);
        (
            http::StatusCode::OK,
            r#"{"key":"tskey-auth-minted-test"}"#.to_owned(),
        )
    }
}

/// Builds a private `ts.net` route for `hostname`.
fn private_ts_route(hostname: &str) -> ValidatedRoute {
    let manifest = piqueld_core::parse_toml(&format!(
        "api_version='piqueld.dev/v1alpha1'\nkind='Application'\n[metadata]\nname='notes'\n\
         [[spec.services]]\nname='web'\n[spec.services.source]\ntype='image'\nimage='{CADDY_IMAGE}'\n\
         [[spec.routes]]\nhostname='{hostname}'\nvisibility='private'\nservice='web'\nport=8080"
    ))
    .expect("manifest parses");
    manifest.spec().routes[0].clone()
}

/// Stages and acknowledges private `ts.net` routes for `hostnames` on `env_id`.
async fn apply_ts_routes(store: &Store, env_id: &EnvironmentId, hostnames: &[&str]) {
    let routes: Vec<_> = hostnames
        .iter()
        .map(|host| private_ts_route(host))
        .collect();
    store
        .stage_routes(env_id, &routes, true, None)
        .await
        .expect("routes stage");
    store
        .acknowledge_routes(&BTreeMap::from([(env_id.clone(), routes)]))
        .await
        .expect("routes acknowledge");
}

#[tokio::test]
async fn tailnet_services_create_leave_manual_alone_and_delete_owned() {
    let (base_url, state) = FakeServicesApi::start().await;
    state.services.lock().await.insert(
        "svc:manual".into(),
        piqueld_config::tailscale::VipService {
            name: "svc:manual".into(),
            addrs: vec!["100.100.0.9".into()],
            comment: "Created by admin".into(),
            annotations: BTreeMap::new(),
            ports: vec!["tcp:443".into()],
            tags: vec!["tag:hand-managed".into()],
        },
    );

    let engine = Engine::unused().await;
    let api = piqueld_config::tailscale::TailscaleApi::with_base_url(
        "cid".into(),
        "secret".into(),
        base_url,
    )
    .expect("client builds");
    let tag = piqueld_config::tailscale::TailnetTag::parse("tag:piqueld-service").expect("tag");
    let ingress = engine
        .ingress(true)
        .with_private(&private_config())
        .with_tailnet_services_api(api, Some(tag));
    ingress.health.write().await.private.dns_name = Some("piqueld-apps.tail1234.ts.net".into());

    let app = application("notes", "notes.example.com", "ok");
    let (env_id, _) = save(&engine.store, Actor::Daemon, &app, false).await;
    apply_ts_routes(
        &engine.store,
        &env_id,
        &["notes.tail1234.ts.net", "manual.tail1234.ts.net"],
    )
    .await;

    let start = std::time::Instant::now();
    ingress.maintain_tailnet_services(start, now_ms()).await;

    assert!(state.services.lock().await.contains_key("svc:notes"));
    assert!(state.approvals.lock().await.is_empty());
    ingress
        .node()
        .expect("apps node")
        .set_node_id("n12345CNTRL");
    ingress
        .maintain_tailnet_services(start + Duration::from_secs(10), now_ms())
        .await;
    let api_status = ingress.status().await.private.services_api.expect("status");
    assert!(api_status.healthy, "{api_status:?}");

    {
        let services = state.services.lock().await;
        let created = services.get("svc:notes").expect("svc:notes created");
        assert_eq!(created.ports, vec!["tcp:443", "tcp:80"]);
        assert_eq!(created.tags, vec!["tag:piqueld-service"]);
        assert_eq!(
            created.annotations.get("piqueld.dev/installation"),
            Some(&engine.store.instance_id().to_string())
        );
        let manual = services.get("svc:manual").expect("svc:manual kept");
        assert_eq!(
            (&manual.comment[..], &manual.tags),
            ("Created by admin", &vec!["tag:hand-managed".into()])
        );
    }
    let owned_only = BTreeMap::from([(("svc:notes".into(), "n12345CNTRL".into()), true)]);
    assert_eq!(*state.approvals.lock().await, owned_only);
    let tracked = engine.store.tailnet_services().await.expect("tracked");
    assert_eq!(tracked.len(), 1);

    let mut domain = private_ts_route("mail.example.com");
    domain.tcp_ports.insert("993".parse().expect("TCP port"));
    let custom = BTreeMap::from([(env_id.clone(), vec![domain.clone()])]);
    engine
        .store
        .stage_routes(&env_id, std::slice::from_ref(&domain), true, None)
        .await
        .expect("stage domain");
    engine
        .store
        .acknowledge_routes(&custom)
        .await
        .expect("apply domain");
    assert!(ingress.tailnet_services(&custom).await.is_empty());
    ingress
        .maintain_tailnet_services(start + Duration::from_secs(15), now_ms())
        .await;
    let services = ingress.tailnet_services(&custom).await;
    let vip = services.first().expect("owned service");
    assert!(vip.name().starts_with("pqd-vip-"));
    assert_eq!(
        ingress.private_addresses(&domain, &ingress.health.read().await.private),
        ["100.100.0.1"]
    );
    let config = ingress.serve_configuration(&services, &custom);
    assert!(config["Services"][vip.to_string()]["TCP"]["993"]["TCPForward"].is_string());
    let mut notes = private_ts_route(NOTES);
    notes.tcp_ports.insert("993".parse().expect("valid port"));
    let table = BTreeMap::from([(env_id.clone(), vec![notes.clone()])]);
    engine
        .store
        .stage_routes(&env_id, &[notes], true, None)
        .await
        .expect("stage");
    engine
        .store
        .acknowledge_routes(&table)
        .await
        .expect("apply");
    ingress
        .maintain_tailnet_services(start + Duration::from_secs(20), now_ms())
        .await;
    assert_eq!(
        state.services.lock().await["svc:notes"].ports,
        ["tcp:443", "tcp:80", "tcp:993"]
    );
    assert!(!state.services.lock().await.contains_key(&vip.to_string()));
    let serve = ingress.serve_configuration(&ingress.tailnet_services(&table).await, &table);
    let web = piqueld_core::ServiceName::parse("web").expect("service");
    let backend = piqueld_core::DockerServiceName::for_service(&env_id, &web);
    assert_eq!(
        serve["Services"]["svc:notes"]["TCP"]["993"],
        serde_json::json!({"TCPForward":format!("{backend}:993")})
    );
    assert!(serve["TCP"]["993"].is_null());
    let mut only = table[&env_id][0].clone();
    only.tcp_ports = ["993:1993+proxy".parse().expect("mapped port")].into();
    only.target = piqueld_core::manifest::RouteTarget::Tcp { tcp_service: web };
    let only_table = BTreeMap::from([(env_id.clone(), vec![only.clone()])]);
    engine
        .store
        .stage_routes(&env_id, &[only], true, None)
        .await
        .expect("stage TCP only");
    engine
        .store
        .acknowledge_routes(&only_table)
        .await
        .expect("apply TCP only");
    ingress
        .maintain_tailnet_services(start + Duration::from_secs(25), now_ms())
        .await;
    assert_eq!(state.services.lock().await["svc:notes"].ports, ["tcp:993"]);
    let config =
        ingress.serve_configuration(&ingress.tailnet_services(&only_table).await, &only_table);
    assert_eq!(
        config["Services"]["svc:notes"]["TCP"],
        serde_json::json!({"993":{"TCPForward":format!("{backend}:1993"),"ProxyProtocol":2}})
    );
    assert!(
        ingress
            .dns_and_tailnet_hostnames(&only_table)
            .iter()
            .all(|host| host.as_str() != NOTES)
    );
    apply_ts_routes(&engine.store, &env_id, &[NOTES]).await;
    ingress
        .maintain_tailnet_services(start + Duration::from_secs(30), now_ms())
        .await;
    assert_eq!(
        state.services.lock().await["svc:notes"].ports,
        ["tcp:443", "tcp:80"]
    );

    state.services.lock().await.remove("svc:notes");
    state.approvals.lock().await.clear();
    let repair = start + Duration::from_mins(6);
    ingress.maintain_tailnet_services(repair, now_ms()).await;
    assert_eq!(
        *state.approvals.lock().await,
        owned_only,
        "recreating a removed Service must approve the host again"
    );

    apply_ts_routes(&engine.store, &env_id, &[]).await;
    ingress
        .maintain_tailnet_services(repair + Duration::from_secs(15), now_ms())
        .await;

    let services = state.services.lock().await;
    assert_eq!(services.get("svc:notes"), None, "owned service deleted");
    assert!(services.contains_key("svc:manual"), "hand-defined kept");
    assert_eq!(
        engine.store.tailnet_services().await.expect("tracked"),
        BTreeSet::new()
    );
    let history = engine.history().await;
    assert!(
        history
            .iter()
            .any(|e| e.phase == Some(piqueld_core::Phase::IngressTailnetServiceCreate))
    );
    assert!(
        history
            .iter()
            .any(|e| e.phase == Some(piqueld_core::Phase::IngressTailnetServiceDelete))
    );
}

#[tokio::test]
async fn tailnet_services_api_failure_reports_unhealthy_status() {
    let (base_url, state) = FakeServicesApi::start().await;
    state
        .reject_oauth
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let engine = Engine::unused().await;
    let api = piqueld_config::tailscale::TailscaleApi::with_base_url(
        "cid".into(),
        "bad-secret".into(),
        base_url,
    )
    .expect("client builds");
    let ingress = engine
        .ingress(true)
        .with_private(&private_config())
        .with_tailnet_services_api(api, None);

    ingress
        .maintain_tailnet_services(std::time::Instant::now(), now_ms())
        .await;

    let api_status = ingress
        .status()
        .await
        .private
        .services_api
        .expect("services API status reported");
    assert!(!api_status.healthy);
    assert!(
        api_status.message.contains("invalid client secret"),
        "{}",
        api_status.message
    );
}

#[tokio::test]
async fn tailnet_services_mints_auth_key_for_waiting_apps_node() {
    let (base_url, state) = FakeServicesApi::start().await;
    let fake_node = FakeLocalApi::serve(&[
        ("/localapi/v0/start", 204, ""),
        ("/localapi/v0/login-interactive", 204, ""),
        (
            "/localapi/v0/status?peers=false",
            200,
            r#"{"BackendState":"NeedsLogin","AuthURL":"https://login.example.com/apps"}"#,
        ),
    ])
    .expect("fake serves");
    let engine = Engine::unused().await;
    let api = piqueld_config::tailscale::TailscaleApi::with_base_url(
        "cid".into(),
        "secret".into(),
        base_url,
    )
    .expect("client builds");
    let tag = piqueld_config::tailscale::TailnetTag::parse("tag:piqueld").expect("tag parses");
    let ingress = ingress_with_node(&engine, &fake_node).with_tailnet_services_api(api, Some(tag));
    let waiting = ingress
        .node_status(&ingress.node)
        .await
        .expect("login pending");
    assert_eq!(
        ingress.apps_login_url().as_deref(),
        Some("https://login.example.com/apps")
    );
    assert!(!waiting.message.contains("login.example.com"));
    ingress.health.write().await.private = waiting;

    ingress
        .maintain_tailnet_services(std::time::Instant::now(), now_ms())
        .await;

    assert_eq!(
        *state.auth_keys.lock().await,
        vec![vec!["tag:piqueld".to_owned()]]
    );
    assert!(fake_node.requests().ends_with(&[
        "/localapi/v0/start".to_owned(),
        "/localapi/v0/login-interactive".to_owned(),
    ]));
}

#[tokio::test]
async fn a_missing_network_withdraws_tcp_and_a_failed_inspection_keeps_only_unchanged_forwards() {
    for (engine, tcp) in [
        (Engine::failing().await, true),
        (Engine::serving(|_| axum::Router::new()).await, false),
    ] {
        let ingress = engine.ingress(true).with_private(&private_config());
        let store = &engine.store;
        let (id, _) = request_deployment(
            store,
            Actor::Daemon,
            application("notes", "notes.example.com", "body"),
        )
        .await;
        let mut notes = private_ts_route(NOTES);
        notes.tcp_ports.insert("993".parse().expect("TCP port"));
        let plain = "995".parse().expect("plain TCP");
        notes.tcp_ports.insert(plain);
        store
            .stage_routes(&id, std::slice::from_ref(&notes), true, None)
            .await
            .expect("stage");
        let table = store.served_table().await.expect("routes");
        store.acknowledge_routes(&table).await.expect("acknowledge");
        notes.tcp_ports.remove(&plain);
        notes
            .tcp_ports
            .insert("995+proxy".parse().expect("changed TCP mode"));
        notes.tcp_ports.insert("997".parse().expect("new TCP port"));
        let desired = RoutingTable::from([(id.clone(), vec![notes])]);
        let (accepted, networks, failures) =
            ingress.prepare_routes(&desired).await.expect("prepare");
        assert!(networks.is_empty() && failures.contains_key(&id));
        let services = ingress.services_in(&accepted, &"tail1234.ts.net".parse().expect("tailnet"));
        let serve = ingress.serve_configuration(&services, &accepted);
        let ports = &serve["Services"]["svc:notes"]["TCP"];
        assert!(ports["443"].is_object() && ports["80"].is_object());
        assert_eq!(ports["993"].is_object(), tcp);
        assert!(ports["995"].is_null() && ports["997"].is_null());
    }
}
