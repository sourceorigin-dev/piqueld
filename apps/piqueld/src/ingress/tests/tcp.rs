//! Checks plain TCP and PROXY v2 from routed IPv4 and IPv6 clients.
use super::{
    Actor, DockerApi, EnvironmentId, Mutation, Scenario, dns01::CURL_IMAGE, haproxy, json,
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
        self.grant_tcp(&id, &[1993, 1994]).await;
        self.gateway.refresh().await.expect("apply grant");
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
