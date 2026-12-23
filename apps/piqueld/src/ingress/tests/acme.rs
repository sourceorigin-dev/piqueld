//! HTTP-01 issuance and renewal through the gateway against a local Pebble CA.
use super::super::{certificates::CHALLENGE_SOCKET, haproxy::GatewayConfig};
use super::scenario::{Scenario, has_p384_key, peer_certificate};
use piqueld_store::ingress::RoutingTable;
use std::collections::BTreeSet;
use tokio_util::sync::CancellationToken;

impl Scenario {
    async fn acme_challenges_and_renewal(&self) {
        let gateway = self
            .gateway
            .container()
            .await
            .expect("inspect gateway")
            .expect("running gateway");
        let ip = gateway["NetworkSettings"]["Networks"][&self.gateway.name]["IPAddress"]
            .as_str()
            .expect("edge address");
        let root = self.start_pebble(Some(ip)).await;
        self.gateway
            .external()
            .connect_network(&self.gateway.name, "pebble")
            .await
            .expect("CA reaches the edge listener");
        let path = self.directory.path().join("pebble.pem");
        tokio::fs::write(&path, root).await.expect("store local CA");
        let ingress = self.pebble_ingress(&path);
        let host = "public.example.test";
        let mut table = self.store.routing_table().await.expect("routing table");
        let route = &mut table.get_mut(&self.first).expect("deployed environment")[0];
        route.hostname = piqueld_core::manifest::RouteHostname::parse(host).expect("exact host");
        let public = ingress.public_certificates(&table);
        let load = async |routes: &RoutingTable| {
            let mut config = GatewayConfig::build(&ingress, routes, &[], &public, None, None);
            config
                .lines
                .iter_mut()
                .find(|line| line.starts_with("frontend public_http\n"))
                .expect("public HTTP frontend")
                .push_str("\n  bind :::5002 v4v6");
            self.load_gateway(&config).await;
        };
        load(&table).await;
        let issue = async |now| {
            ingress
                .maintain_certificates(&public, &BTreeSet::new(), now, &CancellationToken::new())
                .await;
        };
        issue(piqueld_store::now_ms()).await;
        let status = ingress.dns_status().await;
        let expires = status
            .certificates
            .iter()
            .find(|c| c.name == host)
            .and_then(|c| c.expires_at_ms)
            .unwrap_or_else(|| panic!("HTTP-01 issuance failed: {status:?}"));
        let initial = self.stored_leaf("public.example.test.pem").await;
        assert!(has_p384_key(&initial));
        load(&RoutingTable::new()).await;
        Self::fresh_pebble_account(&ingress).await;
        let challenge = ingress.directory.join("control").join(CHALLENGE_SOCKET);
        tokio::fs::remove_file(&challenge)
            .await
            .expect("remove the issuance socket");
        issue(expires - 86_400_000).await;
        let renewed = self.stored_leaf("public.example.test.pem").await;
        assert_ne!(renewed, initial);
        assert!(
            challenge.exists(),
            "renewal must answer a fresh HTTP-01 challenge"
        );
        assert!(has_p384_key(&renewed));
        load(&table).await;
        drop(ingress);
        self.restart_gateway().await;
        let response = piqueld_core::wait::poll_until(
            std::time::Duration::from_secs(10),
            std::time::Duration::from_millis(100),
            || async { self.untrusted(host, self.tls_port).await.ok() },
        )
        .await
        .expect("gateway restarts");
        assert_eq!(
            peer_certificate(&response).expect("served certificate"),
            renewed
        );
    }
}

#[tokio::test]
#[ignore = "requires the isolated Docker harness with loopback test ports"]
async fn ingress_gateway_acme_challenges_and_renewal() {
    Scenario::run(Scenario::acme_challenges_and_renewal, Scenario::stop_pebble).await;
}
