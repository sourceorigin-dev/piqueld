//! Tunnel mode: `cloudflared`'s configuration and container, and the gateway's
//! tunnel listener. The harness test emulates `cloudflared` with a container
//! on the edge network, since a real tunnel needs Cloudflare.
use super::{
    Engine, Scenario, application, dns01::CURL_IMAGE, listener_table, private_config,
    request_deployment, routes,
};
use crate::ingress::{Ingress, NotRunning, Selected};
use piqueld_config::{Credential, TunnelConfig, TunnelCredentials};
use piqueld_core::ErrorChain as _;
use piqueld_core::{
    EnvironmentId,
    api::{PublicIngressStatus, PublicTraffic},
    manifest::{ValidatedRoute, Visibility},
};
use piqueld_store::Store;
use serde_json::{Value, json};
use std::sync::Arc;

const ID: &str = "6ff42ae2-765d-4adf-8112-31c55c1551ef";

/// `[ingress.tunnel]` with credentials holding `secret`.
pub(super) fn tunnel(secret: &str) -> TunnelConfig {
    TunnelConfig::Configured(TunnelCredentials {
        id: ID.parse().expect("the value parses"),
        file: Credential::from(format!(
            r#"{{"AccountTag":"account","TunnelSecret":"{secret}","TunnelID":"{ID}"}}"#
        )),
    })
}

/// An ingress in tunnel mode whose Docker Engine is never called.
async fn tunnel_ingress() -> (Engine, Ingress) {
    let engine = Engine::unused().await;
    let ingress = engine.ingress(true).with_tunnel(&tunnel("c2VjcmV0"));
    (engine, ingress)
}

/// A gateway container of `store`'s installation, inspected as `fields`
/// besides its labels.
fn owned_container(store: &Store, mut fields: Value) -> Value {
    fields["Config"] = json!({"Labels":{
        "io.piqueld.managed":"true","io.piqueld.instance":store.instance_id(),"io.piqueld.ingress":"true"
    }});
    fields
}

#[tokio::test]
async fn only_an_explicit_switch_to_ports_publishes_the_gateway_of_a_stopped_tunnel() {
    let (_engine, ingress) = tunnel_ingress().await;
    for reason in [NotRunning::CredentialsLost, NotRunning::Off] {
        let stopped = Selected::stopped(ID.parse().expect("tunnel ID"), reason);
        ingress.select_tunnel(Some(stopped)).await;
        assert!(
            ingress.container_spec()["HostConfig"]
                .get("PortBindings")
                .is_none()
        );
        assert_eq!(
            ingress.status().await.public,
            PublicIngressStatus::Tunnel {
                id: ID.into(),
                connected: false,
                message: reason.message().into(),
            }
        );
    }
    ingress.select_tunnel(None).await;
    assert!(
        ingress.container_spec()["HostConfig"]
            .get("PortBindings")
            .is_some()
    );
}

#[tokio::test]
async fn cloudflared_forwards_everything_to_the_tunnel_listener_without_privileges() {
    let (engine, ingress) = tunnel_ingress().await;
    let gateway = &ingress.name;
    let selected = ingress.tunnel().expect("tunnel selected");
    let credentials = selected.credentials().expect("the tunnel is configured");
    assert_eq!(
        ingress.tunnel_configuration(credentials),
        json!({
            "tunnel":ID,
            "credentials-file":"/etc/cloudflared/credentials.json",
            "metrics":"127.0.0.1:2000",
            "ingress":[{"service":format!("http://{gateway}:8080")}]
        })
    );
    let spec = ingress.tunnel_spec(credentials);
    assert_eq!(spec["Image"], super::super::CLOUDFLARED_IMAGE);
    assert_eq!(
        spec["Cmd"],
        json!([
            "tunnel",
            "--config",
            "/etc/cloudflared/config.json",
            "run",
            "--post-quantum"
        ])
    );
    let host = &spec["HostConfig"];
    assert_eq!(host["NetworkMode"], json!(gateway));
    assert_eq!(host["CapDrop"], json!(["ALL"]));
    assert!(host.get("CapAdd").is_none());
    assert_eq!(host["ReadonlyRootfs"], true);
    assert_eq!(host["RestartPolicy"]["Name"], "unless-stopped");
    assert!(host.get("PortBindings").is_none());
    assert_eq!(
        spec["Healthcheck"]["Test"],
        json!([
            "CMD",
            "cloudflared",
            "tunnel",
            "--metrics",
            "127.0.0.1:2000",
            "ready"
        ])
    );
    assert_eq!(
        host["Binds"],
        json!([format!(
            "{}:/etc/cloudflared:ro",
            engine.directory.path().join("ingress/tunnel").display()
        )])
    );
    let hash = |secret: &str| {
        let config = tunnel(secret);
        ingress.tunnel_spec(config.credentials().expect("the tunnel is configured"))["Labels"]
            [crate::ingress::gateway::CONFIGURATION_LABEL]
            .clone()
    };
    assert_eq!(
        hash("c2VjcmV0"),
        spec["Labels"][crate::ingress::gateway::CONFIGURATION_LABEL]
    );
    assert_ne!(hash("c2VjcmV0"), hash("bmV3"));
    let gateway = ingress.container_spec();
    assert!(gateway.get("ExposedPorts").is_none());
    assert!(gateway["HostConfig"].get("PortBindings").is_none());
}

#[tokio::test]
async fn the_tunnel_listener_serves_only_public_routes_to_edge_peers() {
    let (_engine, ingress) = tunnel_ingress().await;
    let ingress = ingress.with_private(&private_config());
    let table = listener_table();
    let edge = super::edge();
    let configuration = ingress.build_configuration(
        &table,
        &ingress
            .exact_hostnames(&table)
            .await
            .expect("the exact hostnames load"),
        Some(&edge),
        Some(&edge),
    );
    let servers = &configuration["apps"]["http"]["servers"];
    assert_eq!(
        servers
            .as_object()
            .expect("the value is an object")
            .keys()
            .collect::<Vec<_>>(),
        ["private", "private_http", "tunnel"]
    );
    let tunnel = &servers["tunnel"];
    assert_eq!(tunnel["listen"], json!([":8080"]));
    assert_eq!(tunnel["automatic_https"], json!({"disable":true}));
    let routes = tunnel["routes"].as_array().expect("the value is an array");
    assert_eq!(
        routes[0],
        json!({"match":[{"not":[{"remote_ip":{"ranges":edge}}]}],"handle":[{"handler":"static_response","abort":true}],"terminal":true})
    );
    let hosts: Vec<&Value> = routes
        .iter()
        .filter_map(|route| route["match"][0].get("host"))
        .collect();
    assert_eq!(hosts, [&json!(["www.example.com"]); 2]);
    assert_eq!(
        tunnel["trusted_proxies"],
        json!({"source":"static","ranges":edge})
    );
    assert_eq!(tunnel["client_ip_headers"], json!(["Cf-Connecting-IP"]));
    let proxy = routes
        .iter()
        .find_map(|route| {
            route["handle"]
                .as_array()?
                .iter()
                .find(|handle| handle["handler"] == "reverse_proxy")
        })
        .expect("the match exists");
    assert_eq!(
        proxy["headers"]["request"]["set"],
        json!({
            "X-Forwarded-For":["{http.vars.client_ip}"],
            "X-Forwarded-Proto":["https"],
            "X-Forwarded-Host":["{http.request.hostport}"]
        })
    );
    let private = servers["private"]["routes"]
        .as_array()
        .expect("the value is an array")
        .iter()
        .find_map(|route| {
            route["handle"]
                .as_array()?
                .iter()
                .find(|handle| handle["handler"] == "reverse_proxy")
        })
        .expect("the match exists");
    assert!(private.get("headers").is_none());
}

/// The tunnel status reported while Docker inspects `cloudflared` as `state`,
/// and whether it is starting.
async fn tunnel_status(container: Value) -> (PublicIngressStatus, bool) {
    let engine = Engine::serving(|store| {
        let container = owned_container(store, container);
        axum::Router::new().fallback(move || async move { axum::Json(container) })
    })
    .await;
    let ingress = engine.ingress(true).with_tunnel(&tunnel("c2VjcmV0"));
    ingress.public_status().await
}

#[tokio::test]
async fn the_tunnel_is_connected_only_while_its_healthcheck_passes() {
    let connection = |(status, starting)| match status {
        PublicIngressStatus::Tunnel { connected, .. } => (connected, starting),
        status => panic!("expected a tunnel, got {status:?}"),
    };
    let running = |health: &str, restarts: u64| json!({"State":{"Running":true,"Health":{"Status":health}},"RestartCount":restarts});
    for (container, connected, starting) in [
        (running("healthy", 3), true, false),
        (running("starting", 0), false, true),
        (running("starting", 3), false, false),
        (running("unhealthy", 0), false, false),
        (
            json!({"State":{"Running":false,"Health":{"Status":"healthy"}}}),
            false,
            false,
        ),
    ] {
        let found = connection(tunnel_status(container.clone()).await);
        assert_eq!(found, (connected, starting), "{container}");
    }
}

/// Whether `ingress` may replace a running direct-mode gateway while an
/// application's retained routes lack a verified network.
async fn defers_replacing_a_direct_gateway(
    tunnel: Option<&TunnelConfig>,
) -> Result<(), crate::ingress::IngressError> {
    let engine = Engine::serving(|store| {
        let container = owned_container(
            store,
            json!({
                "State":{"Running":true},
                "HostConfig":{"PortBindings":{"443/tcp":[{"HostIp":"","HostPort":"443"}]}}
            }),
        );
        axum::Router::new().fallback(move || async move { axum::Json(container) })
    })
    .await;
    let mut ingress = engine.ingress(true);
    if let Some(tunnel) = tunnel {
        ingress = ingress.with_tunnel(tunnel);
    }
    let table = [(
        EnvironmentId::parse("env-broken").expect("the environment id parses"),
        routes(Visibility::Public, "www.example.com"),
    )]
    .into();
    ingress
        .replace_gateway(
            &table,
            &std::collections::BTreeSet::new(),
            &ingress.container_spec(),
        )
        .await
}

#[tokio::test]
async fn a_deferred_replacement_never_switches_modes() {
    defers_replacing_a_direct_gateway(None)
        .await
        .expect("the replacement is deferred");
    let error = defers_replacing_a_direct_gateway(Some(&tunnel("c2VjcmV0")))
        .await
        .expect_err("the direct gateway stays in place");
    assert!(
        error
            .to_string()
            .contains("cannot open or close the host's ports"),
        "{}",
        error.chain()
    );
}

/// What `ingress` keeps of an application's acknowledged public route beside
/// a direct-mode gateway, `running` or stopped, while the application's
/// ingress network is gone.
async fn kept_beside_a_direct_gateway(
    tunnel: Option<&TunnelConfig>,
    running: bool,
) -> Vec<ValidatedRoute> {
    use axum::response::IntoResponse;
    let engine = Engine::serving(|store| {
        let container = owned_container(
            store,
            json!({
                "State":{"Running":running},
                "HostConfig":{"PortBindings":{"443/tcp":[{"HostIp":"","HostPort":"443"}]}}
            }),
        );
        axum::Router::new().fallback(move |uri: http::Uri| async move {
            if uri.path().contains("/networks/") {
                hyper::StatusCode::NOT_FOUND.into_response()
            } else {
                axum::Json(container).into_response()
            }
        })
    })
    .await;
    let mut ingress = engine.ingress(true);
    if let Some(tunnel) = tunnel {
        ingress = ingress.with_tunnel(tunnel);
    }
    let store = &engine.store;
    let app = application("broken", "www.example.com", "body");
    let (id, _) = request_deployment(store, crate::api::Actor::Daemon, app).await;
    let route = routes(Visibility::Public, "www.example.com");
    store
        .stage_routes(&id, &route, true, None)
        .await
        .expect("stage routes succeeds");
    let table = store
        .routing_table()
        .await
        .expect("the routing table loads");
    store
        .acknowledge_routes(&table)
        .await
        .expect("acknowledge routes succeeds");
    let (mut prepared, _, failures) = ingress
        .prepare_routes(&table)
        .await
        .expect("prepare routes succeeds");
    assert!(failures.contains_key(&id), "{failures:?}");
    prepared.remove(&id).expect("the entry exists")
}

/// A switch to tunnel mode goes ahead when one application's network is
/// broken, from a running or a stopped gateway: that application's routes
/// are withdrawn instead of blocking it.
#[tokio::test]
async fn a_mode_switch_withdraws_the_routes_of_an_application_with_a_broken_network() {
    let tunnel = tunnel("c2VjcmV0");
    for running in [true, false] {
        let kept = Box::pin(kept_beside_a_direct_gateway(None, running)).await;
        assert_eq!(kept.len(), 1, "running: {running}");
        let kept = Box::pin(kept_beside_a_direct_gateway(Some(&tunnel), running)).await;
        assert_eq!(kept, [], "running: {running}");
    }
}

#[tokio::test]
async fn disabled_ingress_removes_the_tunnel_credentials_even_if_docker_fails() {
    let engine = Engine::failing().await;
    let credentials = engine
        .directory
        .path()
        .join("ingress/tunnel/credentials.json");
    std::fs::create_dir_all(credentials.parent().expect("the path has a parent"))
        .expect("the directory is created");
    std::fs::write(&credentials, "{}").expect("the file is written");
    let disabled = engine.ingress(false).with_tunnel(&tunnel("c2VjcmV0"));
    disabled
        .synchronize()
        .await
        .expect_err("synchronizing fails");
    assert!(!credentials.exists());
    let status = disabled.status().await;
    assert_eq!(status.public, PublicIngressStatus::Off);
    assert!(!status.healthy, "{}", status.message);
}

/// A connector the configuration file turns off stops even while the gateway
/// fails, whether or not a saved tunnel is selected and public traffic is on.
#[tokio::test]
async fn a_stopped_tunnel_is_removed_even_if_the_gateway_fails() {
    use axum::response::IntoResponse as _;
    let (removed, mut removals) = tokio::sync::mpsc::unbounded_channel();
    let engine = Engine::serving(|store| {
        let container = owned_container(store, json!({"Id":"old","State":{"Running":true}}));
        axum::Router::new().fallback(move |method: http::Method, uri: http::Uri| {
            let response = if uri.path().contains("cloudflared") {
                axum::Json(container.clone()).into_response()
            } else if method == http::Method::DELETE && uri.path().ends_with("/containers/old") {
                removed.send(()).expect("the test listens");
                http::StatusCode::NO_CONTENT.into_response()
            } else {
                http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
            };
            async move { response }
        })
    })
    .await;
    let credentials = engine
        .directory
        .path()
        .join("ingress/tunnel/credentials.json");
    std::fs::create_dir_all(credentials.parent().expect("the path has a parent"))
        .expect("the directory is created");
    for (public, selected) in [(true, true), (true, false), (false, false)] {
        std::fs::write(&credentials, "{}").expect("the file is written");
        let ingress = engine
            .ingress(public)
            .with_private(&private_config())
            .with_tunnel(&TunnelConfig::Off);
        let off = Selected::stopped(ID.parse().expect("tunnel ID"), NotRunning::Off);
        ingress.select_tunnel(selected.then_some(off)).await;
        ingress.synchronize().await.expect_err("the gateway fails");
        removals.try_recv().expect("cloudflared is removed");
        assert!(!credentials.exists());
    }
}

/// Public traffic off, on the host's ports or through the tunnel, each with
/// private traffic off or on: the gateway runs while either is on, publishes
/// the ports only for direct public traffic, and serves only the listeners
/// that are on.
#[tokio::test]
async fn each_traffic_combination_opens_only_its_own_listeners() {
    let (engine, ingress) = tunnel_ingress().await;
    let ingress = ingress.with_private(&private_config());
    let table = listener_table();
    let exact = ingress
        .exact_hostnames(&table)
        .await
        .expect("the exact hostnames load");
    let edge = super::edge();
    for (mode, private, servers) in [
        (PublicTraffic::Off, false, &[][..]),
        (PublicTraffic::Off, true, &["private", "private_http"][..]),
        (PublicTraffic::Direct, false, &["public", "public_http"][..]),
        (
            PublicTraffic::Direct,
            true,
            &["private", "private_http", "public", "public_http"][..],
        ),
        (PublicTraffic::Tunnel, false, &["tunnel"][..]),
        (
            PublicTraffic::Tunnel,
            true,
            &["private", "private_http", "tunnel"][..],
        ),
    ] {
        engine.store.assume_settings(|settings| {
            settings.ingress.public = mode != PublicTraffic::Off;
            settings.ingress.private = private;
        });
        let selected = (mode != PublicTraffic::Direct).then(|| {
            let config = tunnel("c2VjcmV0");
            Selected::from(config.credentials().expect("credentials").clone())
        });
        ingress.select_tunnel(selected).await;
        ingress.refresh_listeners();
        let case = format!("{mode:?}, private {private}");
        assert_eq!(ingress.public_traffic(), mode, "{case}");
        assert_eq!(
            ingress.enabled(),
            mode != PublicTraffic::Off || private,
            "{case}"
        );
        let spec = ingress.container_spec();
        assert_eq!(
            spec["HostConfig"].get("PortBindings").is_some(),
            mode == PublicTraffic::Direct,
            "{case}"
        );
        let configuration = ingress.build_configuration(
            &table,
            &exact,
            private.then_some(&edge[..]),
            (mode == PublicTraffic::Tunnel).then_some(&edge[..]),
        );
        let served = &configuration["apps"]["http"]["servers"];
        let names: Vec<&String> = served.as_object().expect("an object").keys().collect();
        assert_eq!(names, servers, "{case}");
    }
}

#[tokio::test]
async fn disabled_ingress_stops_containers_even_if_the_credentials_remain() {
    let inspected = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let engine = Engine::serving(|_| {
        let inspected = Arc::clone(&inspected);
        axum::Router::new().fallback(move |uri: http::Uri| async move {
            inspected.lock().push(uri.path().to_owned());
            http::StatusCode::NOT_FOUND
        })
    })
    .await;
    std::fs::create_dir_all(
        engine
            .directory
            .path()
            .join("ingress/tunnel/credentials.json/x"),
    )
    .expect("the directory is created");
    let disabled = engine.ingress(false).with_tunnel(&tunnel("c2VjcmV0"));
    let error = disabled
        .synchronize()
        .await
        .expect_err("synchronizing fails");
    assert!(
        error
            .chain()
            .contains("remove the Cloudflare Tunnel credentials"),
        "{}",
        error.chain()
    );
    let gateway = format!("/containers/{}/json", disabled.name);
    assert!(inspected.lock().iter().any(|path| path.ends_with(&gateway)));
}

#[tokio::test]
#[ignore = "requires the isolated Docker harness with loopback test ports"]
async fn ingress_caddy_tunnel() {
    Scenario::run(Scenario::tunnel_mode, async |_| {}).await;
}

impl Scenario {
    /// Switches the scenario's gateway to tunnel mode and back.
    async fn tunnel_mode(&self) {
        let echo = self
            .deploy(application(
                "echo",
                "echo.example.test",
                "{http.request.header.X-Forwarded-For} {http.request.header.X-Forwarded-Proto} {http.request.header.X-Forwarded-Host}",
            ))
            .await;
        let mut admin = application("admin", "admin.example.test", "admin").to_manifest();
        admin.spec.routes[0].visibility = Visibility::Private;
        let admin = admin.validate().expect("the manifest validates").normalize(
            piqueld_core::ApplicationId::parse("admin-input").expect("the application id parses"),
        );
        self.deploy(admin).await;
        let ingress = self.ingress(true).with_tunnel(&tunnel("c2VjcmV0"));
        ingress
            .synchronize()
            .await
            .expect("the ingress synchronizes");
        self.tunnel_publishes_no_ports(&ingress).await;
        self.only_cloudflared_reaches_the_tunnel_listener(&ingress, &echo)
            .await;

        self.gateway
            .synchronize()
            .await
            .expect("the ingress synchronizes");
        assert!(
            self.gateway
                .named_container(&ingress.tunnel_name())
                .await
                .expect("the named container lookup succeeds")
                .is_none()
        );
        assert!(
            !self
                .directory
                .path()
                .join("ingress/tunnel/credentials.json")
                .exists()
        );
        assert_eq!(self.body("one.example.test").await, "first backend");
    }

    /// Neither the gateway nor `cloudflared` publishes a port, so the
    /// harness's published ports 80/443 lead nowhere.
    async fn tunnel_publishes_no_ports(&self, ingress: &Ingress) {
        for name in [ingress.name.clone(), ingress.tunnel_name()] {
            let container = ingress
                .named_container(&name)
                .await
                .expect("the named container lookup succeeds")
                .expect("the container exists");
            let bindings = &container["HostConfig"]["PortBindings"];
            assert!(
                bindings.is_null() || bindings.as_object().is_some_and(serde_json::Map::is_empty),
                "{name} publishes {bindings}"
            );
        }
        let cloudflared = ingress
            .named_container(&ingress.tunnel_name())
            .await
            .expect("the named container lookup succeeds")
            .expect("the container exists");
        assert_eq!(cloudflared["HostConfig"]["ReadonlyRootfs"], true);
        self.client
            .get(self.url("one.example.test"))
            .send()
            .await
            .expect_err("`` should be rejected");
        assert!(!ingress.status().await.healthy);
    }

    /// From the edge network, as `cloudflared`, public routes answer with
    /// `Cf-Connecting-IP` as the client address and the requested host, not
    /// the client's, in `X-Forwarded-Host`; private routes do not exist.
    /// From an application's network, the listener refuses even public
    /// routes, so no forged `Cf-Connecting-IP` reaches a backend.
    async fn only_cloudflared_reaches_the_tunnel_listener(
        &self,
        ingress: &Ingress,
        echo: &EnvironmentId,
    ) {
        self.pull(CURL_IMAGE).await;
        let request = |gateway: &str, host: &str| {
            [
                "-s",
                "--max-time",
                "5",
                "-w",
                " %{http_code}",
                "-H",
                &format!("Host: {host}"),
                "-H",
                "Cf-Connecting-IP: 203.0.113.7",
                "-H",
                "X-Forwarded-For: 198.51.100.1",
                "-H",
                "X-Forwarded-Host: forged.example.test",
                &format!("http://{gateway}:8080/"),
            ]
            .map(str::to_owned)
            .to_vec()
        };
        let (code, output) = self
            .curl(&ingress.name, &request(&ingress.name, "echo.example.test"))
            .await;
        assert_eq!(
            (code, output.as_str()),
            (0, "203.0.113.7 https echo.example.test 200")
        );
        let (code, output) = self
            .curl(&ingress.name, &request(&ingress.name, "admin.example.test"))
            .await;
        assert_eq!((code, output.as_str()), (0, " 404"));

        let network = piqueld_core::DockerNetworkName::for_ingress(echo).to_string();
        let gateway = ingress
            .container()
            .await
            .expect("the container lookup succeeds")
            .expect("the container exists");
        let address = gateway["NetworkSettings"]["Networks"][&network]["IPAddress"]
            .as_str()
            .expect("the value is a string")
            .to_owned();
        let (code, output) = self
            .curl(&network, &request(&address, "echo.example.test"))
            .await;
        assert_ne!(
            code, 0,
            "an application reached the tunnel listener: {output}"
        );
    }
}
