//! piqueld's tailnet node: connected and disconnected over the API unless
//! the configuration file pins it.
use super::*;
use piqueld::tailnet::TailnetControl;
use piqueld_client::system::{
    SettingSource, TailnetNodeRequest, TailnetServicesRequest, TailnetStatus, TailnetTag,
};
use piqueld_core::{names::TailnetHostname, tailnet::BackendState};

/// A request connecting the node as `name`.
fn node(name: &str) -> TailnetNodeRequest {
    TailnetNodeRequest::Dedicated {
        hostname: TailnetHostname::parse(name).expect("the name parses"),
    }
}

/// Connecting stores the name and starts the node, connecting again renames
/// it, and disconnecting forgets it, once.
#[tokio::test]
async fn the_node_is_connected_renamed_and_disconnected() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) =
        contract_state(&temp, Arc::clone(&store), &DaemonConfig::default()).await;
    let (control, _supervisor) = TailnetControl::connectable();
    let server = Server::tcp(
        state
            .with_configuration(&DaemonConfig::default())
            .with_tailnet(control)
            .router(FakeAuth),
    )
    .await;
    let client = server.client();
    let conflict = api_error(
        client
            .connect_tailnet(&node("piqueld-apps"))
            .await
            .expect_err("the apps name is reserved even before enabling private ingress"),
    );
    assert_eq!(conflict.status, 400);

    let stopped = client.tailnet().await.expect("the status reads");
    assert_eq!(
        (stopped.enabled, stopped.source),
        (false, SettingSource::Default)
    );
    for name in ["piqueld", "home"] {
        let TailnetStatus {
            enabled,
            state,
            source,
            hostname,
            ..
        } = client
            .connect_tailnet(&node(name))
            .await
            .expect("the node connects");
        assert_eq!(
            (enabled, state, source, hostname),
            (
                true,
                BackendState::Starting,
                SettingSource::Changed,
                Some(TailnetHostname::parse(name).expect("valid name"))
            )
        );
        assert_eq!(
            store.tailnet_node().await.expect("the store reads it"),
            Some(node(name))
        );
    }
    let shared_port = 7846_u16.try_into().expect("nonzero port");
    let shared = TailnetNodeRequest::Shared { shared_port };
    let status = client
        .connect_tailnet(&shared)
        .await
        .expect("shared connection accepted");
    assert_eq!(
        (status.hostname, status.shared_port),
        (None, Some(shared_port))
    );
    assert_eq!(
        store.tailnet_node().await.expect("stored connection"),
        Some(shared)
    );
    let disconnected = client
        .disconnect_tailnet()
        .await
        .expect("the node disconnects");
    assert!(!disconnected.enabled);
    let again = api_error(
        client
            .disconnect_tailnet()
            .await
            .expect_err("a disconnected node can't disconnect"),
    );
    assert_eq!(again.status, 404);
}

/// While `[tailscale]` sets the node, the status says so and changes are
/// refused with `integration_pinned`.
#[tokio::test]
async fn a_configured_node_is_pinned() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) =
        contract_state(&temp, Arc::clone(&store), &DaemonConfig::default()).await;
    let (_status, receiver) = tokio::sync::watch::channel(TailnetStatus::default());
    let control = TailnetControl::pinned(receiver);
    let server = Server::tcp(state.with_tailnet(control).router(FakeAuth)).await;
    let client = server.client();

    assert_eq!(
        client.tailnet().await.expect("the status reads").source,
        SettingSource::Configured
    );
    let connect = api_error(
        client
            .connect_tailnet(&node("piqueld"))
            .await
            .expect_err("the change is refused"),
    );
    let disconnect = api_error(
        client
            .disconnect_tailnet()
            .await
            .expect_err("the change is refused"),
    );
    for error in [connect, disconnect] {
        assert_eq!(
            (error.status, error.code.as_str()),
            (409, "integration_pinned")
        );
    }
}

/// Tailscale Services OAuth credentials are stored encrypted, updated
/// without re-sending the secret, and removed once.
#[tokio::test]
async fn tailnet_services_credentials_round_trip() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) =
        contract_state(&temp, Arc::clone(&store), &DaemonConfig::default()).await;
    let server = Server::tcp(state.router(FakeAuth)).await;
    let client = server.client();

    let empty = client.tailnet_services().await.expect("the status reads");
    assert_eq!(
        (empty.configured, empty.source, empty.stored),
        (false, SettingSource::Default, false)
    );

    let missing_secret = api_error(
        client
            .put_tailnet_services(&TailnetServicesRequest {
                oauth_client_id: "k12345CNTRL".into(),
                oauth_client_secret: None,
                tag: None,
            })
            .await
            .expect_err("first save needs secret"),
    );
    assert_eq!(
        (missing_secret.status, missing_secret.code.as_str()),
        (400, "tailnet_services_credentials_required")
    );

    let tag = TailnetTag::parse("tag:piqueld").expect("the tag parses");
    let connected = client
        .put_tailnet_services(&TailnetServicesRequest {
            oauth_client_id: "k12345CNTRL".into(),
            oauth_client_secret: Some("tskey-client-secret-1".into()),
            tag: Some(tag.clone()),
        })
        .await
        .expect("credentials save");
    assert_eq!(
        (
            connected.configured,
            connected.source,
            connected.stored,
            connected.oauth_client_id.as_deref(),
            connected.tag.as_ref()
        ),
        (
            true,
            SettingSource::Changed,
            true,
            Some("k12345CNTRL"),
            Some(&tag)
        )
    );

    let updated = client
        .put_tailnet_services(&TailnetServicesRequest {
            oauth_client_id: "k99999CNTRL".into(),
            oauth_client_secret: None,
            tag: None,
        })
        .await
        .expect("update keeps stored secret");
    assert_eq!(updated.oauth_client_id.as_deref(), Some("k99999CNTRL"));
    assert_eq!(updated.tag, None);
    let decrypted = store
        .tailnet_services_api_credentials()
        .await
        .expect("credentials decrypt")
        .expect("credentials exist");
    assert_eq!(
        decrypted.oauth_client_secret.as_str(),
        "tskey-client-secret-1"
    );

    let removed = client
        .delete_tailnet_services()
        .await
        .expect("credentials delete");
    assert!(!removed.configured);
    assert!(!removed.stored);
    let again = api_error(
        client
            .delete_tailnet_services()
            .await
            .expect_err("second delete returns 404"),
    );
    assert_eq!(again.status, 404);
}

/// While `[ingress.private.services]` pins credentials in the configuration
/// file, the status says so and `PUT` is refused with `integration_pinned`.
#[tokio::test]
async fn configured_tailnet_services_are_pinned() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let tag = TailnetTag::parse("tag:piqueld").expect("the tag parses");
    let mut pinned_config = DaemonConfig::default();
    pinned_config.ingress.private.services.api = Some(piqueld_config::TailscaleApiConfig {
        oauth_client_id: "kPinnedCNTRL".into(),
        oauth_client_secret: piqueld_config::Credential::from("tskey-client-pinned"),
        tag: Some(tag),
    });
    let (_runtime, pinned_state) = contract_state(&temp, Arc::clone(&store), &pinned_config).await;
    let pinned_server = Server::tcp(
        pinned_state
            .with_configuration(&pinned_config)
            .router(FakeAuth),
    )
    .await;
    let pinned_client = pinned_server.client();
    let status = pinned_client
        .tailnet_services()
        .await
        .expect("pinned status reads");
    assert_eq!(
        (
            status.configured,
            status.source,
            status.oauth_client_id.as_deref()
        ),
        (true, SettingSource::Configured, Some("kPinnedCNTRL"))
    );
    let refused = api_error(
        pinned_client
            .put_tailnet_services(&TailnetServicesRequest {
                oauth_client_id: "kOther".into(),
                oauth_client_secret: Some("tskey-other".into()),
                tag: None,
            })
            .await
            .expect_err("pinned rejects PUT"),
    );
    assert_eq!(
        (refused.status, refused.code.as_str()),
        (409, "integration_pinned")
    );
}
