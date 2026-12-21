//! The build machine: connected, refused and disconnected over the API
//! unless the configuration file pins it.
use super::*;
use piqueld_client::system::SettingSource;
use piqueld_core::build_machine::{BuildRepository, BuilderEndpoint, RemoteBuild};

/// A build machine on this host's loopback: its `BuildKit` daemon at
/// `buildkit`, pushing to the registry at `registry`.
fn remote(buildkit: std::net::SocketAddr, registry: std::net::SocketAddr) -> RemoteBuild {
    RemoteBuild::new(
        BuilderEndpoint::try_from(format!("tcp://{buildkit}")).expect("the endpoint parses"),
        BuildRepository::try_from(format!("{registry}/piqueld")).expect("the repository parses"),
    )
    .expect("a builder on loopback needs no TLS")
}

/// An address that accepts connections while the listener lives, and one
/// that refuses them.
async fn addresses() -> (TcpListener, std::net::SocketAddr, std::net::SocketAddr) {
    let bind = || TcpListener::bind("127.0.0.1:0");
    let open = bind().await.expect("the listener binds");
    let closed = (bind().await.expect("the listener binds"))
        .local_addr()
        .expect("the listener has an address");
    let address = open.local_addr().expect("the listener has an address");
    (open, address, closed)
}

/// A pair whose `BuildKit` daemon or registry doesn't answer is refused with
/// `build_machine_check_failed`, naming that part, and nothing is stored, so
/// images keep building on this host and `build.unavailable` stays
/// unavailable.
#[tokio::test]
async fn a_build_machine_that_does_not_answer_is_refused_and_nothing_changes() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let config = DaemonConfig::default();
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
    let server = Server::tcp(state.with_configuration(&config).router(FakeAuth)).await;
    let client = server.client();
    let local = client.build_machine().await.expect("the status reads");
    assert_eq!(
        (local.source, local.stored, &local.status),
        (SettingSource::Default, false, &None)
    );

    let (_listener, open, closed) = addresses().await;
    for (pair, part) in [
        (remote(closed, open), "BuildKit daemon"),
        (remote(open, closed), "build registry"),
    ] {
        let refused = client
            .put_build_machine(&pair)
            .await
            .expect_err("a build machine that doesn't answer is refused");
        let ClientError::Api { status, error } = refused else {
            panic!("API error expected, got {refused:?}");
        };
        assert_eq!(
            (status.as_u16(), error.code.as_str()),
            (422, "build_machine_check_failed")
        );
        assert!(error.message.contains(part), "{}", error.message);
    }
    assert_eq!(
        client.build_machine().await.expect("the status reads"),
        local
    );
    assert_eq!(store.build_machine().await.expect("the store reads"), None);
    let unavailable = api_error(
        client
            .put_setting("build.unavailable", serde_json::json!("local"))
            .await
            .expect_err("build.unavailable needs a build machine"),
    );
    assert_eq!(unavailable.status, 409);
}

/// Disconnecting removes the stored build machine, so builds run on this
/// host; with none stored, disconnecting finds nothing.
#[tokio::test]
async fn disconnecting_returns_to_local_builds() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let config = DaemonConfig::default();
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
    let server = Server::tcp(state.with_configuration(&config).router(FakeAuth)).await;
    let client = server.client();
    let (_listener, open, _) = addresses().await;
    store
        .put_build_machine(Daemon, &remote(open, open))
        .await
        .expect("the build machine is stored");
    let stored = client.build_machine().await.expect("the status reads");
    assert_eq!(
        (stored.source, stored.stored),
        (SettingSource::Changed, true)
    );

    let local = client
        .delete_build_machine()
        .await
        .expect("the build machine disconnects");
    assert_eq!(
        (local.source, local.stored, local.status),
        (SettingSource::Default, false, None)
    );
    let again = api_error(
        client
            .delete_build_machine()
            .await
            .expect_err("nothing is left to disconnect"),
    );
    assert_eq!(again.status, 404);
}

/// While `[build]` pins the build machine, the status says so, connecting is
/// refused with `integration_pinned`, and disconnecting removes only the one
/// stored.
#[tokio::test]
async fn a_configured_build_machine_is_pinned() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let config = DaemonConfig::from_toml(
        "[build]\nbuilder = 'tls://build.example.ts.net:1234'\n\
         repository = 'registry.example.ts.net:5000/piqueld'",
    )
    .expect("the configuration parses");
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
    let server = Server::tcp(state.with_configuration(&config).router(FakeAuth)).await;
    let client = server.client();
    let (_listener, open, _) = addresses().await;
    store
        .put_build_machine(Daemon, &remote(open, open))
        .await
        .expect("a build machine stored before the pin");
    let pinned = client.build_machine().await.expect("the status reads");
    assert_eq!(
        (pinned.source, pinned.stored),
        (SettingSource::Configured, true)
    );
    let refused = api_error(
        client
            .put_build_machine(&remote(open, open))
            .await
            .expect_err("the pin refuses a change"),
    );
    assert_eq!(
        (refused.status, refused.code.as_str()),
        (409, "integration_pinned")
    );
    let removed = client
        .delete_build_machine()
        .await
        .expect("the stored build machine is removed");
    assert_eq!(
        (removed.source, removed.stored),
        (SettingSource::Configured, false)
    );
}
