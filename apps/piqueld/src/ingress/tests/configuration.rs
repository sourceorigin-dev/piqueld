//! The Caddy configuration and apps node spec built for each listener and
//! the daemon's own hostnames.
use super::*;

#[tokio::test]
async fn each_listener_serves_only_its_own_routes() {
    let (_engine, ingress) = private_ingress().await;
    let table = listener_table();
    let hosts = |server: &serde_json::Value| {
        server["routes"]
            .as_array()
            .expect("the value is an array")
            .iter()
            .filter_map(|route| route["match"][0]["host"][0].as_str().map(str::to_owned))
            .collect::<BTreeSet<_>>()
    };
    let edge = edge();
    let configuration = ingress.build_configuration(
        &table,
        &ingress
            .exact_hostnames(&table)
            .await
            .expect("the exact hostnames load"),
        Some(&edge),
        None,
    );
    let servers = &configuration["apps"]["http"]["servers"];
    for (https, http, host) in [
        ("public", "public_http", "www.example.com"),
        ("private", "private_http", "admin.example.com"),
    ] {
        assert_eq!(hosts(&servers[https]), [host.to_owned()].into(), "{https}");
        assert_eq!(hosts(&servers[http]), [host.to_owned()].into(), "{http}");
        assert_eq!(
            servers[https]["tls_connection_policies"][0]["match"]["sni"],
            json!([host])
        );
    }
    let tailnet = json!({"ranges":["100.64.0.0/10", "fd7a:115c:a1e0::/48"]});
    assert_eq!(
        servers["private"]["tls_connection_policies"][0]["match"]["remote_ip"],
        tailnet
    );
    assert_eq!(
        servers["private_http"]["routes"][0]["match"],
        json!([{"not":[{"remote_ip":tailnet}]}])
    );
    assert!(
        servers["public"]["tls_connection_policies"][0]["match"]
            .get("remote_ip")
            .is_none()
    );
    assert_eq!(servers["public"]["listen"], json!([":443"]));
    assert_eq!(servers["private"]["listen"], json!([":8443"]));
    let wrapper = json!({"wrapper":"proxy_protocol","allow":edge,"fallback_policy":"ignore"});
    assert_eq!(
        servers["private"]["listener_wrappers"],
        json!([wrapper, {"wrapper":"tls"}])
    );
    assert_eq!(
        servers["private_http"]["listener_wrappers"],
        json!([wrapper])
    );
    assert_eq!(
        servers["private"]["automatic_https"],
        json!({"disable":true})
    );

    let configuration = ingress.build_configuration(
        &table,
        &ingress
            .exact_hostnames(&table)
            .await
            .expect("the exact hostnames load"),
        None,
        None,
    );
    let servers = configuration["apps"]["http"]["servers"]
        .as_object()
        .expect("the value is an object");
    assert_eq!(
        servers.keys().map(String::as_str).collect::<Vec<_>>(),
        ["public", "public_http"]
    );
    assert_eq!(
        hosts(&servers["public"]),
        ["www.example.com".to_owned()].into()
    );
}

#[tokio::test]
async fn caddy_orders_every_certificate_with_a_p384_key() {
    let (_engine, ingress) = private_ingress().await;
    let configuration = ingress.build_configuration(&listener_table(), &[], None, None);
    assert_eq!(
        configuration["apps"]["tls"]["automation"]["policies"],
        json!([{"key_type":"p384"}])
    );
}

#[tokio::test]
async fn exact_hostnames_win_over_wildcards_covering_them() {
    let (engine, ingress) = private_ingress().await;
    let hooks = Hostname::parse("hooks.example.com").expect("the hostname parses");
    let website = Hostname::parse("piqueld.example.com").expect("the hostname parses");
    let reserved = [hooks.clone(), website];
    engine
        .store
        .reserve_installation_hostnames(&reserved)
        .await
        .expect("reserve installation hostnames succeeds");
    let ingress = ingress.with_webhooks(Some(hooks));
    let table: RoutingTable = [
        (
            "env-deeper",
            routes(Visibility::Public, "api.eu.example.com"),
        ),
        ("env-exact", routes(Visibility::Public, "www.example.com")),
        (
            "env-private",
            routes(Visibility::Private, "admin.example.com"),
        ),
        ("env-wildcard", routes(Visibility::Public, "*.example.com")),
    ]
    .map(|(id, routes)| {
        (
            EnvironmentId::parse(id).expect("the environment id parses"),
            routes,
        )
    })
    .into();
    let edge = edge();
    let configuration = ingress.build_configuration(
        &table,
        &ingress
            .exact_hostnames(&table)
            .await
            .expect("the exact hostnames load"),
        Some(&edge),
        None,
    );
    let servers = &configuration["apps"]["http"]["servers"];
    let matchers = |server: &str, host: &str| {
        servers[server]["routes"]
            .as_array()
            .expect("the value is an array")
            .iter()
            .filter(|route| route["match"][0]["host"][0] == host)
            .map(|route| route["match"][0].clone())
            .collect::<Vec<_>>()
    };
    let excluded = json!([{"host":[
        "hooks.example.com", "piqueld.example.com", "www.example.com", "admin.example.com"
    ]}]);
    let wildcard = matchers("public", "*.example.com");
    assert_eq!(wildcard.len(), 2);
    for matcher in wildcard
        .iter()
        .chain(&matchers("public_http", "*.example.com"))
    {
        assert_eq!(matcher["not"], excluded, "{matcher}");
    }
    assert!(
        matchers("public", "www.example.com")
            .iter()
            .all(|matcher| matcher.get("not").is_none())
    );
    let public = &servers["public"];
    assert_eq!(
        public["tls_connection_policies"][0]["match"]["sni"],
        json!([
            "api.eu.example.com",
            "www.example.com",
            "*.example.com",
            "hooks.example.com"
        ])
    );
    assert_eq!(
        public["automatic_https"],
        json!({
            "disable_redirects":true,"skip_certificates":["*.example.com"],
            "ignore_loaded_certificates":true
        })
    );
    let wildcard = RouteHostname::parse("*.example.com").expect("the route hostname parses");
    assert!(ingress.certified_hostnames(&table).contains(&wildcard));
    let (_engine, tunneled) = private_ingress().await;
    let tunneled = tunneled.with_tunnel(&tunnel::tunnel("c2VjcmV0"));
    assert!(!tunneled.certified_hostnames(&table).contains(&wildcard));
}

#[tokio::test]
async fn only_the_private_listener_requires_tls_1_3_with_the_hybrid_key_exchange() {
    let dashboard = Hostname::parse("dashboard.example.com").expect("the hostname parses");
    let (_engine, ingress) = private_ingress().await;
    let ingress = ingress.with_private(&PrivateIngressConfig {
        dashboard_hostname: Some(dashboard),
        ..private_config()
    });
    let configuration = ingress.build_configuration(&listener_table(), &[], Some(&edge()), None);
    let servers = &configuration["apps"]["http"]["servers"];
    assert_eq!(
        servers["private"]["tls_connection_policies"],
        json!([{
            "match":{
                "sni":["admin.example.com", "dashboard.example.com"],
                "remote_ip":{"ranges":["100.64.0.0/10", "fd7a:115c:a1e0::/48"]}
            },
            "protocol_min":"tls1.3",
            "curves":["x25519mlkem768"]
        }])
    );
    assert_eq!(
        servers["public"]["tls_connection_policies"],
        json!([{"match":{"sni":["www.example.com"]}}])
    );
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
        ingress.serve_configuration(&BTreeSet::new()),
        json!({"TCP":forward})
    );
    assert_eq!(
        ingress.serve_configuration(&services),
        json!({"TCP":forward,"Services":{"svc:notes":{"TCP":forward}}})
    );
    let spec = ingress.node_spec(&ingress.node);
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
        ingress.node_spec(&node)["Labels"][gateway::CONFIGURATION_LABEL].clone()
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
    let renamed = ingress.node_spec(&ingress.node);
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
async fn counted_routes_tag_their_requests_and_log_them_to_the_daemon() {
    let (engine, ingress) = private_ingress().await;
    let table = listener_table();
    let edge = edge();
    let build = |ingress: &Ingress| ingress.build_configuration(&table, &[], Some(&edge), None);

    let traffic = |traffic| {
        ingress
            .store
            .assume_settings(|settings| settings.ingress.traffic = traffic);
    };
    traffic(false);
    let configuration = build(&ingress);
    assert!(configuration.get("logging").is_none());
    let servers = &configuration["apps"]["http"]["servers"];
    assert!(servers["public"].get("logs").is_none());

    traffic(true);
    let configuration = build(&ingress);
    let servers = &configuration["apps"]["http"]["servers"];
    for (server, environment, host) in [
        ("public", "env-public", "www.example.com"),
        ("private", "env-private", "admin.example.com"),
    ] {
        assert_eq!(
            servers[server]["logs"],
            json!({"default_logger_name":"traffic"})
        );
        let routes = servers[server]["routes"]
            .as_array()
            .expect("the value is an array");
        assert_eq!(routes[0]["handle"][0]["handler"], "static_response");
        let handle = routes[1]["handle"]
            .as_array()
            .expect("the value is an array");
        assert_eq!(
            handle[..3],
            [
                json!({"handler":"log_append","key":"piqueld_environment","value":environment}),
                json!({"handler":"log_append","key":"piqueld_service","value":"web"}),
                json!({"handler":"log_append","key":"piqueld_hostname","value":host}),
            ]
        );
        assert_eq!(handle[3]["handler"], "reverse_proxy");
    }
    assert!(servers["public_http"].get("logs").is_none());
    let logs = &configuration["logging"]["logs"];
    assert_eq!(
        logs["default"]["exclude"],
        json!(["http.log.access.traffic"])
    );
    assert_eq!(
        logs["traffic"]["writer"],
        json!({"output":"net","address":"unix//control/traffic.sock","soft_start":true})
    );

    ingress.bind_traffic().await.expect("bind traffic succeeds");
    let socket = engine.directory.path().join("ingress/control/traffic.sock");
    assert!(socket.exists());
}

#[tokio::test]
async fn the_webhook_hostname_forwards_only_its_webhook_path_to_the_daemon() {
    use std::os::unix::fs::PermissionsExt;
    let hooks = Hostname::parse("hooks.example.com").expect("the hostname parses");
    let (engine, ingress) = private_ingress().await;
    let ingress = ingress.with_webhooks(Some(hooks.clone()));
    let configuration = ingress.build_configuration(&RoutingTable::new(), &[], None, None);
    let public = &configuration["apps"]["http"]["servers"]["public"];
    assert_eq!(
        public["tls_connection_policies"][0]["match"]["sni"],
        json!([hooks.as_str()])
    );
    let routes = public["routes"].as_array().expect("the value is an array");
    assert_eq!(routes.len(), 2);
    assert_eq!(
        routes[0]["match"],
        json!([{"host":[hooks.as_str()],"path":["/hooks/github"]}])
    );
    assert_eq!(
        routes[0]["handle"],
        json!([
            {"handler":"request_body","max_size":crate::api::WEBHOOK_BODY_LIMIT},
            {"handler":"reverse_proxy","upstreams":[{"dial":"unix//control/webhooks.sock"}]}
        ])
    );
    assert_eq!(routes[1]["handle"][0]["status_code"], 404);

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
    let configuration = ingress.build_configuration(&RoutingTable::new(), &[], None, None);
    let public = &configuration["apps"]["http"]["servers"]["public"];
    let routes = public["routes"].as_array().expect("the value is an array");
    assert_eq!(routes.len(), 2);
    assert_eq!(
        routes[0]["match"],
        json!([{"host":[mcp.as_str()],"path":crate::api::http::MCP_HOST_PATHS}])
    );
    assert_eq!(
        routes[0]["handle"][1]["upstreams"],
        json!([{"dial":"unix//control/mcp.sock"}])
    );
    assert_eq!(routes[1]["handle"][0]["status_code"], 404);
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
    let configuration = ingress.build_configuration(&RoutingTable::new(), &[], Some(&edge), None);
    let servers = &configuration["apps"]["http"]["servers"];
    assert_eq!(
        servers["private"]["tls_connection_policies"][0]["match"]["sni"],
        json!([dashboard.as_str()])
    );
    assert_eq!(
        servers["public"]["tls_connection_policies"][0]["match"]["sni"],
        json!([])
    );
    let route = &servers["private"]["routes"][0];
    assert_eq!(route["match"], json!([{"host":[dashboard.as_str()]}]));
    assert_eq!(
        route["handle"][0]["upstreams"],
        json!([{"dial":"unix//control/dashboard.sock"}])
    );
    assert_eq!(
        route["handle"][0]["headers"]["request"]["set"]["X-Forwarded-For"],
        json!(["{http.request.remote.host}"])
    );
    let error_route = &servers["private"]["errors"]["routes"][0];
    assert_eq!(error_route["match"][0]["host"], json!([dashboard.as_str()]));
    assert_eq!(error_route["handle"][0]["status_code"], json!(503));
    assert_eq!(
        ingress.certified_hostnames(&RoutingTable::new()),
        [dashboard.clone().into()].into()
    );
    let configuration = ingress.build_configuration(&RoutingTable::new(), &[], None, None);
    assert!(configuration["apps"]["http"]["servers"]["private"].is_null());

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
