//! Which application networks the gateway keeps, attaches and detaches,
//! and its own edge network, against a stub Docker Engine.
use super::*;
use piqueld_core::resource::{APPLICATION_LABEL, INGRESS_LABEL, INSTANCE_LABEL, MANAGED_LABEL};

/// Disabled ingress removes its edge network once no gateway container is
/// left, but only its own installation's, and is disabled either way.
#[tokio::test]
async fn disabled_ingress_removes_its_own_edge_network() {
    for (owner, removed) in [(None, true), (Some("instance-other"), false)] {
        let deleted = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let engine = Engine::serving(|store| {
            let (deleted, owner) = (
                Arc::clone(&deleted),
                owner.unwrap_or(store.instance_id().as_str()),
            );
            let network = json!({"Id":"edge-id","Labels":{
                "io.piqueld.managed":"true","io.piqueld.instance":owner,"io.piqueld.ingress":"true"
            }});
            axum::Router::new().fallback(move |method: Method, uri: http::Uri| {
                let (deleted, network) = (Arc::clone(&deleted), network.clone());
                async move {
                    match (method, uri.path()) {
                        (Method::GET, path) if path.contains("/networks/") => {
                            axum::response::IntoResponse::into_response(axum::Json(network))
                        }
                        (Method::DELETE, path) => {
                            deleted.lock().push(
                                path.rsplit('/')
                                    .next()
                                    .expect("the next item exists")
                                    .to_owned(),
                            );
                            axum::response::IntoResponse::into_response(
                                hyper::StatusCode::NO_CONTENT,
                            )
                        }
                        _ => axum::response::IntoResponse::into_response(
                            hyper::StatusCode::NOT_FOUND,
                        ),
                    }
                }
            })
        })
        .await;
        engine
            .ingress(false)
            .stop_gateway()
            .await
            .expect("stop gateway succeeds");
        let expected: &[&str] = if removed { &["edge-id"] } else { &[] };
        assert_eq!(*deleted.lock(), expected);
    }
}

/// What the gateway keeps of an environment's acknowledged public route,
/// and why, when its ingress network is a managed overlay on `subnet`, or
/// on none, with or without a private listener.
async fn prepare_on_subnet(
    private: bool,
    subnet: Option<&'static str>,
) -> (Vec<ValidatedRoute>, Option<String>) {
    let environment = Arc::new(std::sync::OnceLock::<String>::new());
    let labelled = Arc::clone(&environment);
    let engine = Engine::serving(|store| {
        let instance = store.instance_id().to_string();
        axum::Router::new().fallback(move || {
            let network = json!({
                "Labels":{
                    MANAGED_LABEL:"true",INSTANCE_LABEL:instance,APPLICATION_LABEL:labelled.get()
                },
                "Driver":"overlay","Attachable":true,
                "IPAM":{"Config":subnet.map_or_default(|subnet| json!([{"Subnet":subnet}]))}
            });
            async move { axum::Json(network) }
        })
    })
    .await;
    let mut ingress = engine.ingress(true);
    if private {
        ingress = ingress.with_private(&private_config());
    }
    let app = application("public", "www.example.com", "body");
    let (id, _) = request_deployment(&engine.store, Actor::Daemon, app).await;
    environment
        .set(id.to_string())
        .expect("the variable is set");
    let store = &engine.store;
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
    let (prepared, _, mut failures) = ingress
        .prepare_routes(&table)
        .await
        .expect("prepare routes succeeds");
    (prepared[&id].clone(), failures.remove(&id))
}

#[tokio::test]
async fn ingress_networks_overlapping_the_tailnet_lose_their_routes_with_a_private_listener() {
    for (private, subnet) in [(true, "10.0.3.0/24"), (false, "100.64.5.0/24")] {
        let (routes, failure) = Box::pin(prepare_on_subnet(private, Some(subnet))).await;
        assert_eq!((routes.len(), failure), (1, None), "{subnet}");
    }
    let (routes, failure) = Box::pin(prepare_on_subnet(true, None)).await;
    assert_eq!(routes.len(), 1);
    assert!(
        failure
            .as_deref()
            .is_some_and(|failure| failure.contains("no subnet")),
        "{failure:?}"
    );
    let (routes, failure) = Box::pin(prepare_on_subnet(true, Some("100.64.5.0/24"))).await;
    assert_eq!(routes, []);
    assert!(
        failure.as_deref().is_some_and(
            |failure| failure.starts_with("ingress network subnet 100.64.5.0/24 overlaps")
        ),
        "{failure:?}"
    );
}

/// Networks that could pass their containers for tailnet clients, on a
/// tailnet subnet or on none, are detached before the gateway loads a
/// configuration, even while an environment's routes are retained; other
/// stale networks only after. When disabling private ingress, new networks
/// attach only after the gateway removes the private listener.
#[tokio::test]
async fn networks_exposing_the_private_listener_stay_detached_until_it_stops() {
    let id = EnvironmentId::parse("env-retained").expect("the environment id parses");
    let overlap = piqueld_core::DockerNetworkName::for_ingress(&id).to_string();
    let requests = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
    let (docker, exposed) = (Arc::clone(&requests), overlap.clone());
    let engine = Engine::serving(|store| {
        let labels = json!({
            MANAGED_LABEL:"true",INSTANCE_LABEL:store.instance_id().as_str(),INGRESS_LABEL:"true"
        });
        axum::Router::new().fallback(move |request: axum::extract::Request| {
            let path = request.uri().path().to_owned();
            docker.lock().push(format!("{} {path}", request.method()));
            let body = if path.contains("/containers/") {
                json!({
                    "Config":{"Labels":labels.clone()},
                    "NetworkSettings":{"Networks":{exposed.as_str():{},"unknown":{},"stale":{}}}
                })
            } else if path.contains(exposed.as_str()) {
                json!({"IPAM":{"Config":[{"Subnet":"100.64.5.0/24"}]}})
            } else if path.contains("unknown") {
                json!({"IPAM":{"Config":[]}})
            } else {
                json!({"IPAM":{"Config":[{"Subnet":"10.0.3.0/24"}]}})
            };
            async move { axum::Json(body) }
        })
    })
    .await;
    let control = engine.directory.path().join("ingress/control");
    std::fs::create_dir_all(&control).expect("the directory is created");
    let directory = engine.directory.path().join("ingress/config/haproxy");
    std::fs::create_dir_all(&directory).expect("config directory");
    let active = control.join("current.cfg");
    std::fs::write(&active, "global\n  description private-old\n").expect("initial configuration");
    let server = engine.gateway_sockets(Arc::clone(&requests), b"Success=1\n");
    let ingress = engine.ingress(true).with_private(&private_config());

    let table = [(id, routes(Visibility::Public, "www.example.com"))].into();
    ingress
        .configure_gateway(&table, &BTreeSet::new())
        .await
        .expect("configure gateway succeeds");

    let log = requests.lock().clone();
    let position = |entry: &str| {
        log.iter()
            .position(|request| request.ends_with(entry))
            .unwrap_or_else(|| panic!("{entry} in {log:#?}"))
    };
    let load = position("reload");
    assert!(position(&format!("/networks/{overlap}/disconnect")) < load);
    assert!(position("/networks/unknown/disconnect") < load);
    assert!(load < position("/networks/stale/disconnect"));

    engine
        .store
        .assume_settings(|settings| settings.ingress.private = false);
    ingress.refresh_listeners();
    requests.lock().clear();
    ingress
        .configure_gateway(&table, &["new".into()].into())
        .await
        .expect("disable private ingress");
    server.abort();
    let log = requests.lock();
    let load = log.iter().position(|r| r == "reload").expect("reload");
    let attach = log
        .iter()
        .position(|r| r.ends_with("/networks/new/connect"))
        .expect("attach");
    assert!(load < attach, "{log:#?}");
}

impl Engine {
    /// Serves the current file as the worker and answers master commands with `reply`.
    fn gateway_sockets(
        &self,
        events: Arc<parking_lot::Mutex<Vec<String>>>,
        reply: &'static [u8],
    ) -> tokio::task::JoinHandle<()> {
        let control = self.directory.path().join("ingress/control");
        let active = control.join("current.cfg");
        let master =
            tokio::net::UnixListener::bind(control.join("master.sock")).expect("master socket");
        let worker =
            tokio::net::UnixListener::bind(control.join("worker.sock")).expect("worker socket");
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
            loop {
                let (mut stream, master) = tokio::select! {
                    result=master.accept()=>(result.expect("master").0,true),
                    result=worker.accept()=>(result.expect("worker").0,false)
                };
                let mut command = String::new();
                stream.read_to_string(&mut command).await.expect("command");
                if master {
                    events.lock().push(command.trim().to_owned());
                    stream.write_all(reply).await.expect("reload");
                } else {
                    let body = tokio::fs::read_to_string(&active).await.expect("active");
                    let id = body
                        .lines()
                        .find_map(|s| s.strip_prefix("  description "))
                        .expect("description");
                    stream
                        .write_all(format!("description: {id}\n").as_bytes())
                        .await
                        .expect("status");
                }
            }
        })
    }
}

/// A lost reload reply must not reopen a withdrawn port on restart.
#[tokio::test]
async fn withdrawal_survives_a_lost_reload_reply() {
    use crate::ingress::{gateway::Withdrawal, tcp::Tcp};

    let engine = Engine::serving(|store| {
        let labels = json!({
            MANAGED_LABEL:"true",INSTANCE_LABEL:store.instance_id().as_str(),INGRESS_LABEL:"true"
        });
        axum::Router::new().fallback(move || async move {
            axum::Json(json!({"Config":{"Labels":labels},"State":{"Running":true}}))
        })
    })
    .await;
    let ingress = engine.ingress(true);
    let config = ingress.directory.join("config/haproxy");
    let control = ingress.directory.join("control");
    std::fs::create_dir_all(&config).expect("configuration directory");
    std::fs::create_dir_all(&control).expect("control directory");
    let port = piqueld_store::ingress::GatewayPort {
        environment: EnvironmentId::parse("env-mail").expect("environment"),
        service: piqueld_core::ServiceName::parse("mail").expect("service"),
        published: std::num::NonZeroU16::new(1993).expect("listener"),
        target: std::num::NonZeroU16::new(993).expect("target"),
        proxy_protocol: false,
    };
    let updated = piqueld_store::ingress::GatewayPort {
        published: std::num::NonZeroU16::new(1994).expect("second listener"),
        ..port.clone()
    };
    let previous = piqueld_store::ingress::GatewayPort {
        proxy_protocol: true,
        ..updated.clone()
    };
    let mut gateway = haproxy::GatewayConfig::default();
    gateway.lines.push("global".into());
    gateway.lines.push(Tcp::section(&previous));
    std::fs::write(config.join("active.cfg"), gateway.render().1).expect("startup configuration");
    gateway.lines[1] = Tcp::section(&updated);
    let (_, clean) = gateway.render();
    gateway.lines.push(Tcp::section(&port));
    let (_, candidate) = gateway.render();
    std::fs::write(config.join("candidate.cfg"), &candidate).expect("staged configuration");
    std::fs::write(control.join("current.cfg"), candidate).expect("worker configuration");
    ingress.tcp.write().applied = vec![port, previous];
    ingress.tcp.write().desired = vec![updated.clone()];
    let reloads = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let server = engine.gateway_sockets(Arc::clone(&reloads), b"");
    let withdraw = || ingress.withdraw_retired_listeners(Withdrawal::Replacement);
    assert!(matches!(
        withdraw().await,
        Err(IngressError::ReloadRejected)
    ));
    assert_eq!(
        ingress.active_configuration().await.expect("startup"),
        Some(clean)
    );
    withdraw()
        .await
        .expect("confirm withdrawal after a lost reply");
    assert_eq!(ingress.tcp.read().applied, [updated]);
    assert_eq!(reloads.lock().as_slice(), ["reload"]);
    server.abort();
}
