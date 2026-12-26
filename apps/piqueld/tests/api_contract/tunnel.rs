//! The Cloudflare Tunnel that carries public traffic: importing, replacing
//! and forgetting its credentials.
use super::*;
use piqueld_config::DaemonConfig;
use piqueld_core::api::{PublicTraffic, TunnelChange, TunnelSource, TunnelState};

/// Credentials lost with the encryption key are replaced without stopping
/// public traffic or opening the host's ports, a saved tunnel is replaced or
/// removed only when nothing uses it, and no answer holds the secret.
#[tokio::test]
async fn lost_credentials_are_replaced_without_stopping_the_gateway() {
    const ID: &str = "49351d5a-055d-4c8f-bcb0-fc619a822341";
    const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
    let state = state
        .with_configuration(&DaemonConfig::validated_default().expect("the defaults are valid"));
    let server = Server::tcp(state.clone().router(FakeAuth)).await;
    let client = server.client();
    let import = |credentials: String| TunnelChange::Import { credentials };
    let credentials =
        serde_json::json!({"AccountTag": "a".repeat(32), "TunnelID": ID, "TunnelSecret": KEY})
            .to_string();
    let change = async |change: TunnelChange| -> Received {
        let body = serde_json::to_vec(&change).expect("the change serializes");
        let headers = [("content-type", "application/json")];
        let response = server
            .send(Method::POST, "/api/v1/system/tunnel", &headers, body)
            .await;
        assert!(!response.text().contains(KEY), "{}", response.text());
        response
    };
    let changed = async |request: TunnelChange| -> TunnelState {
        let response = change(request).await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
        serde_json::from_value(response.json()["data"].take()).expect("the state parses")
    };
    let imported = async || -> TunnelState {
        let state = changed(import(credentials.clone())).await;
        assert!(state.public.enabled);
        assert_eq!(state.mode, PublicTraffic::Tunnel);
        state
    };

    (change(import(KEY.into())).await)
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "tunnel_change_failed");
    assert!(
        imported()
            .await
            .tunnel
            .is_some_and(|tunnel| tunnel.selected)
    );
    for used in [
        TunnelChange::Forget { id: ID.into() },
        import(credentials.clone()),
    ] {
        (change(used).await).assert_error(StatusCode::CONFLICT, "setting_unavailable");
    }

    std::fs::write(temp.path().join("secrets.key"), [42; 32]).expect("the key is lost");
    (state.recover_secret_key(Daemon).await).expect("the key is replaced");
    let lost = client.tunnel_state().await.expect("the state reads");
    assert_eq!(lost.mode, PublicTraffic::Tunnel, "the ports stay closed");
    let restored = imported().await.tunnel.expect("the tunnel is saved again");
    assert!(restored.selected);
    assert_eq!(restored.source, TunnelSource::Stored);

    (client.put_setting("ingress.public", false.into()).await).expect("public traffic stops");
    (change(TunnelChange::Delete { id: ID.into() }).await)
        .assert_error(StatusCode::CONFLICT, "setting_unavailable");
    let removed = changed(TunnelChange::Forget { id: ID.into() }).await;
    assert!(removed.tunnel.is_none() && !removed.public.enabled);
}
