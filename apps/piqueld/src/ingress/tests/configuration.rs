//! Listener isolation and the daemon's own hostnames.
use super::super::haproxy::GatewayConfig;
use super::*;

#[tokio::test]
async fn each_listener_serves_only_its_own_routes() {
    let (_engine, ingress) = private_ingress().await;
    let mut table = listener_table();
    table.insert(
        EnvironmentId::parse("env-wildcard").expect("environment"),
        routes(Visibility::Public, "*.example.com"),
    );
    let exact = ingress
        .exact_hostnames(&table)
        .await
        .expect("reserved names");
    let (_, config) = GatewayConfig::build(
        &ingress,
        &table,
        &exact,
        &ingress.public_certificates(&table),
        Some(&edge()),
        None,
    )
    .render();
    let (public, private) = config
        .split_once("frontend private_http")
        .expect("private listener");
    assert!(public.contains("acl reserved var(txn.host) -m str admin.example.com"));
    assert!(public.contains("!reserved"));
    assert!(public.contains("path_beg /.well-known/acme-challenge/"));
    assert!(public.contains("server daemon /control/acme.sock"));
    assert!(!public.contains("expect-proxy"));
    assert!(private.contains("ssl-min-ver TLSv1.3 curves X25519MLKEM768"));
    assert!(private.contains("expect-proxy layer4"));
    assert!(
        private.contains(
            "tcp-request session reject unless { src 100.64.0.0/10 fd7a:115c:a1e0::/48 }"
        )
    );
    assert!(!private.contains("acme.sock"));
    assert!(!private.contains("use_backend public"));
}

#[tokio::test]
async fn the_apps_node_forwards_to_the_private_listener_without_privileges() {
    let (_engine, ingress) = private_ingress().await;
    let gateway = &ingress.name;
    let forward = json!({
        "443":{"TCPForward":format!("{gateway}:8443"),"ProxyProtocol":2},
        "80":{"TCPForward":format!("{gateway}:8081"),"ProxyProtocol":2}
    });
    let mut table = listener_table();
    for (environment, hostname) in [
        ("env-notes", "notes.tail1234.ts.net"),
        ("env-elsewhere", "notes.other.ts.net"),
    ] {
        let mut service = routes(Visibility::Private, "admin.example.com");
        service[0].hostname = RouteHostname::parse(hostname).expect("the hostname parses");
        table.insert(
            EnvironmentId::parse(environment).expect("the environment id parses"),
            service,
        );
    }
    assert!(ingress.tailnet_services(&table).await.is_empty());
    ingress.health.write().await.private.dns_name = Some("piqueld-apps.tail1234.ts.net".into());
    let services = ingress.tailnet_services(&table).await;
    assert_eq!(
        services.iter().map(ToString::to_string).collect::<Vec<_>>(),
        ["svc:notes"]
    );
    assert_eq!(
        ingress.serve_configuration(&BTreeSet::new(), &table),
        json!({"TCP":forward})
    );
    assert_eq!(
        ingress.serve_configuration(&services, &table),
        json!({"TCP":forward,"Services":{"svc:notes":{"TCP":forward}}})
    );
    let spec = ingress.node_spec(&ingress.node, &BTreeSet::new());
    assert_eq!(spec["HostConfig"]["NetworkMode"], json!(gateway));
    assert_eq!(spec["HostConfig"]["CapDrop"], json!(["ALL"]));
    assert_eq!(spec["HostConfig"]["ReadonlyRootfs"], true);
    assert!(spec["HostConfig"].get("PortBindings").is_none());
    let environment = spec["Env"].as_array().expect("the value is an array");
    assert!(environment.contains(&json!("TS_USERSPACE=true")));
    assert!(environment.contains(&json!("TS_HOSTNAME=piqueld-apps")));
    assert!(!environment.iter().any(|value| {
        value
            .as_str()
            .expect("the value is a string")
            .starts_with("TS_AUTHKEY")
    }));
    let hash = |key: &str| {
        let config = PrivateIngressConfig {
            enabled: Some(true),
            auth_key: Some(key.into()),
            ..Default::default()
        };
        let node = node::Node::new(&config, &ingress.directory);
        ingress.node_spec(&node, &BTreeSet::new())["Labels"][gateway::CONFIGURATION_LABEL].clone()
    };
    assert_ne!(hash("tskey-auth-old"), hash("tskey-auth-new"));
    assert_ne!(
        hash("tskey-auth-old"),
        spec["Labels"][gateway::CONFIGURATION_LABEL]
    );
    ingress.store.assume_settings(|settings| {
        settings.ingress.apps_hostname =
            piqueld_core::names::AppsHostname::parse("team-apps").expect("the name parses");
    });
    ingress.refresh_listeners();
    let renamed = ingress.node_spec(&ingress.node, &BTreeSet::new());
    assert!(
        (renamed["Env"].as_array())
            .is_some_and(|environment| environment.contains(&json!("TS_HOSTNAME=team-apps")))
    );
    assert_ne!(
        renamed["Labels"][gateway::CONFIGURATION_LABEL],
        spec["Labels"][gateway::CONFIGURATION_LABEL],
        "a rename replaces the node's container"
    );
}

#[tokio::test]
async fn traffic_is_opt_in() {
    let (engine, ingress) = private_ingress().await;
    for enabled in [true, false] {
        ingress
            .store
            .assume_settings(|settings| settings.ingress.traffic = enabled);
        let (_, config) = GatewayConfig::build(
            &ingress,
            &listener_table(),
            &[],
            &BTreeSet::new(),
            Some(&edge()),
            None,
        )
        .render();
        assert_eq!(config.contains("/control/traffic.sock"), enabled);
        assert_eq!(config.contains("set-var(txn.service)"), enabled);
    }
    let _traffic = ingress.bind_traffic().await.expect("traffic reader");
    assert!(
        engine
            .directory
            .path()
            .join("ingress/control/traffic.sock")
            .exists()
    );
}

#[tokio::test]
async fn the_webhook_hostname_forwards_only_its_webhook_path_to_the_daemon() {
    use std::os::unix::fs::PermissionsExt;
    let hooks = Hostname::parse("hooks.example.com").expect("the hostname parses");
    let (engine, ingress) = private_ingress().await;
    let ingress = ingress.with_webhooks(Some(hooks.clone()));

    let (_, config) = GatewayConfig::build(
        &ingress,
        &RoutingTable::new(),
        &[],
        &BTreeSet::new(),
        None,
        None,
    )
    .render();
    assert!(config.contains(&format!(
        "unless {{ path {} }}",
        crate::github::WEBHOOK_PATH
    )));
    assert!(config.contains("/control/webhooks.sock"));
    let listener = ingress
        .bind_webhooks()
        .await
        .expect("bind webhooks succeeds")
        .expect("the listener is enabled");
    let path = engine
        .directory
        .path()
        .join("ingress/control/webhooks.sock");
    assert_eq!(
        listener
            .local_addr()
            .expect("the listener has an address")
            .as_pathname(),
        Some(path.as_path())
    );
    assert_eq!(
        std::fs::metadata(&path)
            .expect("the file has metadata")
            .permissions()
            .mode()
            & 0o077,
        0
    );
    drop(listener);
    let disabled = engine.ingress(false).with_webhooks(Some(hooks));
    assert!(
        disabled
            .bind_webhooks()
            .await
            .expect("bind webhooks succeeds")
            .is_some()
    );
    assert_eq!(disabled.webhook_hostname(), None);
    let none = engine.ingress(true);
    assert!(
        none.bind_webhooks()
            .await
            .expect("bind webhooks succeeds")
            .is_none()
    );
}

#[tokio::test]
async fn the_mcp_hostname_forwards_only_mcp_paths_to_the_daemon() {
    let mcp = Hostname::parse("mcp.example.com").expect("the hostname parses");
    let (_engine, ingress) = private_ingress().await;
    let ingress = ingress.with_mcp(Some(mcp.clone()));

    let (_, config) = GatewayConfig::build(
        &ingress,
        &RoutingTable::new(),
        &[],
        &BTreeSet::new(),
        None,
        None,
    )
    .render();
    assert!(config.contains(&format!(
        "unless {{ path {} }}",
        crate::api::http::MCP_HOST_PATHS.join(" ")
    )));
    assert!(config.contains("/control/mcp.sock"));
}

#[tokio::test]
async fn the_dashboard_hostname_is_a_private_host_forwarded_to_the_daemon() {
    use std::os::unix::fs::PermissionsExt;
    let dashboard = Hostname::parse("dashboard.example.com").expect("the hostname parses");
    let (engine, ingress) = private_ingress().await;
    let ingress = ingress.with_private(&PrivateIngressConfig {
        dashboard_hostname: Some(dashboard.clone()),
        ..private_config()
    });
    let edge = edge();

    let (_, config) = GatewayConfig::build(
        &ingress,
        &RoutingTable::new(),
        &[],
        &BTreeSet::new(),
        Some(&edge),
        None,
    )
    .render();
    let (public, private) = config
        .split_once("frontend private_http")
        .expect("private listener");
    assert!(!public.contains("dashboard.sock"));
    assert!(private.contains("server daemon /control/dashboard.sock"));
    assert!(private.contains("file /config/restarting.html"));
    let (_, disabled) = GatewayConfig::build(
        &ingress,
        &RoutingTable::new(),
        &[],
        &BTreeSet::new(),
        None,
        None,
    )
    .render();
    assert!(!disabled.contains("dashboard.sock"));
    let mut config = piqueld_config::DaemonConfig::default();
    config.server.data_dir = engine.directory.path().into();
    config.ingress.private.dashboard_hostname = Some(dashboard.clone());
    let socket = Ingress::bind_dashboard(&config)
        .await
        .expect("bind dashboard succeeds")
        .expect("the listener is enabled");
    let path = engine
        .directory
        .path()
        .join("ingress/control/dashboard.sock");
    assert_eq!(
        socket
            .listener
            .local_addr()
            .expect("the listener has an address")
            .as_pathname(),
        Some(path.as_path())
    );
    assert_eq!(
        std::fs::metadata(&path)
            .expect("the file has metadata")
            .permissions()
            .mode()
            & 0o077,
        0
    );
    assert_eq!(socket.hostname, dashboard);
}
