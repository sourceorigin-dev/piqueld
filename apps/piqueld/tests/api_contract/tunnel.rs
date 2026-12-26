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
    let refused = async |change: TunnelChange, status: u16, code: &str| {
        let error = (client.change_tunnel(&change).await).expect_err("the change is refused");
        assert!(!format!("{error:?}").contains(KEY));
        assert_eq!(api_error(error), ApiError::new(status, code));
    };
    let imported = async || -> TunnelState {
        let state = (client.change_tunnel(&import(credentials.clone())).await)
            .expect("the credentials are imported");
        assert!(!format!("{state:?}").contains(KEY));
        assert!(state.public.enabled);
        assert_eq!(state.mode, PublicTraffic::Tunnel);
        state
    };

    refused(import(KEY.into()), 422, "tunnel_change_failed").await;
    assert!(
        imported()
            .await
            .tunnel
            .is_some_and(|tunnel| tunnel.selected)
    );
    refused(
        TunnelChange::Forget { id: ID.into() },
        409,
        "setting_unavailable",
    )
    .await;
    refused(import(credentials.clone()), 409, "setting_unavailable").await;

    std::fs::write(temp.path().join("secrets.key"), [42; 32]).expect("the key is lost");
    (state.recover_secret_key(Daemon).await).expect("the key is replaced");
    let lost = client.tunnel_state().await.expect("the state reads");
    assert_eq!(lost.mode, PublicTraffic::Tunnel, "the ports stay closed");
    let restored = imported().await.tunnel.expect("the tunnel is saved again");
    assert!(restored.selected);
    assert_eq!(restored.source, TunnelSource::Stored);

    (client.put_setting("ingress.public", false.into()).await).expect("public traffic stops");
    refused(
        TunnelChange::Delete { id: ID.into() },
        409,
        "setting_unavailable",
    )
    .await;
    let removed = (client
        .change_tunnel(&TunnelChange::Forget { id: ID.into() })
        .await)
        .expect("a stopped tunnel is forgotten");
    assert!(removed.tunnel.is_none() && !removed.public.enabled);
}
