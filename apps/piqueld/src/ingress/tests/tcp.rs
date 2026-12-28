//! Checks plain TCP and PROXY v2 from routed IPv4 and IPv6 clients.
use super::{
    Actor, DockerApi, EnvironmentId, Mutation, OperationState, Scenario, dns01::CURL_IMAGE,
    haproxy, json,
};
use piqueld_core::api::{PortState, PortsReport};

const CLIENT_NETWORK: &str = "piqueld-test-routed";

impl Scenario {
    async fn grant_tcp(&self, id: &EnvironmentId, ports: &[u16]) {
        self.store
            .accept(
                Actor::Daemon,
                Mutation::SetPorts {
                    id: id.clone(),
                    ports: ports
                        .iter()
                        .copied()
                        .filter_map(std::num::NonZeroU16::new)
                        .collect(),
                },
                None,
                false,
                None,
            )
            .await
            .expect("grant");
    }

    async fn occupied_port(&self, id: &EnvironmentId) {
        let docker = self.gateway.external();
        let name = "piqueld-test-hold-port";
        let spec = json!({"Image":haproxy::IMAGE,"Cmd":["sleep","300"],
            "ExposedPorts":{"1993/tcp":{}},
            "HostConfig":{"PortBindings":{"1993/tcp":[{"HostPort":"1993"}]}}});
        docker
            .create_container(name, &spec)
            .await
            .expect("create port holder");
        docker.start_container(name).await.expect("hold port");
        let started = async || {
            self.gateway
                .container()
                .await
                .expect("inspect")
                .expect("gateway")["State"]["StartedAt"]
                .clone()
        };
        let before = started().await;
        self.grant_tcp(id, &[1993]).await;
        for _ in 0..2 {
            self.gateway.refresh().await.expect("keep serving HTTP");
            assert_eq!(before, started().await);
        }
        docker.remove_container(name).await.expect("free port");
    }

    async fn verify_tcp(&self) {
        let app = piqueld_core::parse_toml(&format!(
            r#"api_version='piqueld.dev/v1alpha1'
kind='Application'
[metadata]
name='mail'
[[spec.services]]
name='smtp'
replicas=2
ports=[{{published=1993,target=9993,proxy_protocol=true}},{{published=1994,target=9994}}]
command=['sh']
arguments=['-ec', """echo 'defaults
  mode http
  timeout connect 3s
  timeout client 3s
  timeout server 3s
frontend peer
  bind :9993 accept-proxy
  http-request return status 200 content-type text/plain lf-string \"%[src] %[src_port]\"
frontend plain
  bind :9994
  http-request return status 200 content-type text/plain string plain' >/tmp/peer.cfg
exec haproxy -db -f /tmp/peer.cfg"""]
rollout={{monitor_seconds=1}}
[spec.services.source]
type='image'
image='{}'"#,
            haproxy::IMAGE
        ))
        .expect("manifest")
        .normalize(piqueld_core::ApplicationId::parse("input-app").expect("application"));
        let id = self.deploy(app).await;
        assert_eq!(self.store.gateway_ports().await.expect("ports"), []);
        self.occupied_port(&id).await;
        self.grant_tcp(&id, &[1993, 1994]).await;
        let table = self.store.served_table().await.expect("routes");
        let (table, mut networks, _) = self.gateway.prepare_routes(&table).await.expect("networks");
        networks.remove(&piqueld_core::DockerNetworkName::for_ingress(&self.first).to_string());
        self.gateway
            .replace_gateway(&table, &networks, &self.gateway.container_spec())
            .await
            .expect("defer new bindings");
        assert_eq!(self.gateway.tcp.read().desired, []);
        self.gateway.refresh().await.expect("apply grant");
        let restarted = self.replica();
        restarted
            .prepare_routes(&table)
            .await
            .expect("recover listeners");
        let expected = self.store.gateway_ports().await.expect("granted listeners");
        assert_eq!(restarted.tcp.read().applied, expected);
        let target = self.store.get(&id).await.expect("environment").resolved;
        let granted = self.store.granted_ports(&id).await.expect("grants");
        let observed = self.docker.observe(&id).await.expect("services");
        assert!(observed.services[0].runtime_configuration_matches);
        let mut report = PortsReport::new(&granted, target.as_ref());
        self.gateway.report_tcp(&id, &observed, &mut report).await;
        assert_eq!(report.bindings.len(), 2);
        for binding in report.bindings {
            assert_eq!(binding.state, PortState::Serving);
            assert_eq!(binding.proxy_protocol, binding.published == 1993);
        }
        self.pull(CURL_IMAGE).await;
        reqwest::Client::builder()
            .unix_socket(self.socket.clone())
            .build()
            .expect("Docker client")
            .post("http://localhost/v1.48/networks/create")
            .json(
                &json!({"Name":CLIENT_NETWORK,"Driver":"bridge","EnableIPv6":true,"Options":{
                    "com.docker.network.bridge.gateway_mode_ipv4":"routed",
                    "com.docker.network.bridge.gateway_mode_ipv6":"routed"
                }}),
            )
            .send()
            .await
            .expect("create client network")
            .error_for_status()
            .expect("routed bridge");
        let network = self
            .gateway
            .docker
            .inspect_network(CLIENT_NETWORK)
            .await
            .expect("inspect")
            .expect("network");
        let addresses = network["IPAM"]["Config"].as_array().expect("gateways");
        assert_eq!(addresses.len(), 2);
        for gateway in addresses {
            let ip = gateway["Gateway"]
                .as_str()
                .expect("gateway address")
                .parse::<std::net::IpAddr>()
                .expect("address");
            let address = std::net::SocketAddr::new(ip, 1993);
            let (exit, body) = self
                .curl(
                    CLIENT_NETWORK,
                    &[
                        "-fsS".into(),
                        "--retry".into(),
                        "3".into(),
                        "--retry-all-errors".into(),
                        "--max-time".into(),
                        "5".into(),
                        "-w".into(),
                        " %{local_ip} %{local_port}".into(),
                        format!("http://{address}/"),
                    ],
                )
                .await;
            assert_eq!(exit, 0, "{body}");
            let values = body.split_whitespace().collect::<Vec<_>>();
            assert_eq!(values.len(), 4, "{body}");
            assert_eq!(&values[..2], &values[2..], "{address}");
            assert_eq!(
                values[0]
                    .parse::<std::net::IpAddr>()
                    .expect("peer")
                    .is_ipv6(),
                ip.is_ipv6()
            );
            let plain = std::net::SocketAddr::new(ip, 1994);
            let (exit, body) = self
                .curl(
                    CLIENT_NETWORK,
                    &[
                        "-fsS".into(),
                        "--max-time".into(),
                        "5".into(),
                        format!("http://{plain}/"),
                    ],
                )
                .await;
            assert_eq!(exit, 0, "{plain}: {body}");
            assert_eq!(body.trim(), "plain");
        }
        self.grant_tcp(&id, &[]).await;
        let table = self.store.served_table().await.expect("routes");
        let (table, networks, _) = self.gateway.prepare_routes(&table).await.expect("networks");
        let mut broken = self.gateway.container_spec();
        broken["Cmd"] = json!(["/does-not-exist"]);
        let error = self
            .gateway
            .replace_gateway(&table, &networks, &broken)
            .await
            .expect_err("replacement must roll back");
        assert!(
            matches!(error, super::IngressError::ReplacementFailed(_)),
            "{error:?}"
        );
        assert!(
            self.gateway
                .container()
                .await
                .expect("inspect restored gateway")
                .as_ref()
                .is_some_and(super::Ingress::running),
            "rollback must restart the gateway"
        );
        let gateway = addresses
            .iter()
            .find_map(|address| {
                address["Gateway"]
                    .as_str()?
                    .parse::<std::net::Ipv4Addr>()
                    .ok()
            })
            .expect("client gateway");
        for port in [1993, 1994] {
            let (exit, _) = self
                .curl(
                    CLIENT_NETWORK,
                    &[
                        "--max-time".into(),
                        "3".into(),
                        format!("http://{gateway}:{port}/"),
                    ],
                )
                .await;
            assert_eq!(
                exit, 7,
                "expected connection refusal on revoked port {port}"
            );
        }
        self.gateway.refresh().await.expect("release binding");
        let container = self
            .gateway
            .container()
            .await
            .expect("inspect")
            .expect("gateway");
        for key in ["1993/tcp", "1994/tcp"] {
            assert!(container["HostConfig"]["PortBindings"][key].is_null());
        }
        self.grant_tcp(&id, &[1993, 1994]).await;
        self.gateway.refresh().await.expect("republish");
        let rollout = self
            .store
            .request_deploy(&id, None)
            .await
            .expect("redeploy");
        self.store
            .transition_operation(
                &rollout.id,
                OperationState::Requested,
                OperationState::Running,
                None,
            )
            .await
            .expect("start rollout");
        self.grant_tcp(&id, &[1994]).await;
        let restarted = self.replica();
        restarted
            .apply(&rollout, &[], false)
            .await
            .expect("withdraw before readiness");
        let applied = restarted
            .container()
            .await
            .expect("inspect")
            .expect("gateway");
        let bindings = &applied["HostConfig"]["PortBindings"];
        assert!(bindings["1993/tcp"].is_null());
        assert!(bindings["1994/tcp"].is_array());
        self.store.request_delete(&id).await.expect("delete");
        self.controller
            .scan(&super::CancellationToken::new())
            .await
            .expect("scan");
        assert!(matches!(
            self.store.get(&id).await,
            Err(piqueld_store::StoreError::NotFound)
        ));
        assert!(!self.gateway.has_applied_tcp(&id));
    }

    async fn remove_client_network(&self) {
        if self
            .gateway
            .docker
            .inspect_network(CLIENT_NETWORK)
            .await
            .expect("inspect")
            .is_some()
        {
            self.gateway
                .external()
                .remove_network(CLIENT_NETWORK)
                .await
                .expect("remove client network");
        }
    }
}

#[tokio::test]
#[ignore = "requires the isolated Docker harness with loopback test ports"]
async fn ingress_gateway_tcp_client_addresses() {
    Scenario::run(Scenario::verify_tcp, Scenario::remove_client_network).await;
}
