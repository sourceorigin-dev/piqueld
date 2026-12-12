//! piqueld's tailnet node: connected and disconnected over the API unless
//! the configuration file pins it.
use super::*;
use piqueld::tailnet::{ProgramPath, TailnetControl};
use piqueld_client::system::{SettingSource, TailnetNodeRequest, TailnetStatus, TailscaleProgram};
use piqueld_core::{names::TailnetHostname, tailnet::BackendState};
use std::{fs, os::unix::fs::PermissionsExt as _, path::Path};

/// A request connecting the node as `name`.
fn node(name: &str) -> TailnetNodeRequest {
    TailnetNodeRequest {
        hostname: TailnetHostname::parse(name).expect("the name parses"),
    }
}

/// A `PATH` of `dir` holding `programs` as executable stand-ins.
fn programs(dir: &Path, programs: &[TailscaleProgram]) -> ProgramPath {
    for program in programs {
        let file = dir.join(program.as_str());
        fs::write(&file, "#!/bin/sh\n").expect("the stand-in is written");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755))
            .expect("the stand-in is made executable");
    }
    ProgramPath(vec![dir.to_owned()])
}

/// Connecting stores the name and starts the node, connecting again renames
/// it, and disconnecting forgets it even after Tailscale is removed.
#[tokio::test]
async fn the_node_is_connected_renamed_and_disconnected() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) =
        contract_state(&temp, Arc::clone(&store), &DaemonConfig::default()).await;
    let (control, _supervisor) =
        TailnetControl::connectable(programs(temp.path(), &TailscaleProgram::ALL));
    let server = Server::tcp(state.with_tailnet(control).router(FakeAuth)).await;
    let client = server.client();

    let stopped = client.tailnet().await.expect("the status reads");
    assert_eq!(
        (stopped.enabled, stopped.source, stopped.missing_program),
        (false, SettingSource::Default, None)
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
                Some(node(name).hostname)
            )
        );
        assert_eq!(
            store.tailnet_node().await.expect("the store reads it"),
            Some(node(name).hostname)
        );
    }
    fs::remove_file(temp.path().join(TailscaleProgram::Tailscaled.as_str()))
        .expect("the stand-in is removed");
    let disconnected = client
        .disconnect_tailnet()
        .await
        .expect("the node disconnects");
    assert!(!disconnected.enabled);
    assert_eq!(
        disconnected.missing_program,
        Some(TailscaleProgram::Tailscaled)
    );
    let again = api_error(
        client
            .disconnect_tailnet()
            .await
            .expect_err("a disconnected node can't disconnect"),
    );
    assert_eq!(again.status, 404);
}

/// Without a Tailscale program on the daemon's `PATH`, the status names it
/// and connecting is refused with `tailscale_missing`, storing nothing.
#[tokio::test]
async fn a_node_without_tailscale_is_refused() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) =
        contract_state(&temp, Arc::clone(&store), &DaemonConfig::default()).await;
    let (control, _supervisor) =
        TailnetControl::connectable(programs(temp.path(), &[TailscaleProgram::Tailscaled]));
    let server = Server::tcp(state.with_tailnet(control).router(FakeAuth)).await;
    let client = server.client();

    assert_eq!(
        client
            .tailnet()
            .await
            .expect("the status reads")
            .missing_program,
        Some(TailscaleProgram::Tailscale)
    );
    let refused = api_error(
        client
            .connect_tailnet(&node("piqueld"))
            .await
            .expect_err("the node isn't connected"),
    );
    assert_eq!(
        (refused.status, refused.code.as_str()),
        (409, "tailscale_missing")
    );
    assert_eq!(
        store.tailnet_node().await.expect("the store reads it"),
        None
    );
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
