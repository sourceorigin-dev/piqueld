//! piqueld's tailnet node: connected and disconnected over the API unless
//! the configuration file pins it.
use super::*;
use piqueld::tailnet::{ProgramPath, TailnetControl};
use piqueld_client::system::{
    CheckState, SettingSource, TailnetNodeRequest, TailnetServicesRequest, TailnetStatus,
    TailnetTag, TailscaleCapabilityId, TailscaleProgram, TailscaleRequest,
};
use piqueld_core::{
    api::{SetupGoal, SetupStepId},
    names::TailnetHostname,
    tailnet::BackendState,
};
use std::{fs, os::unix::fs::PermissionsExt as _, path::Path};

/// A request connecting the node as `name`.
fn node(name: &str) -> TailnetNodeRequest {
    TailnetNodeRequest {
        hostname: TailnetHostname::parse(name).expect("the name parses"),
    }
}

/// A `PATH` of `dir` holding `programs` as executable stand-ins.
pub(super) fn programs(dir: &Path, programs: &[TailscaleProgram]) -> ProgramPath {
    for program in programs {
        let file = dir.join(program.as_str());
        fs::write(&file, "#!/bin/sh\n").expect("the stand-in is written");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755))
            .expect("the stand-in is made executable");
    }
    ProgramPath(vec![dir.to_owned()])
}

/// The saved dashboard address still needs its node while it reconnects.
/// Removing the OAuth client leaves that node connected.
#[tokio::test]
async fn the_dashboard_node_can_be_retried_but_not_removed_or_replaced() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = open_store(&temp).await;
    let config = DaemonConfig::default();
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
    let (control, _supervisor) =
        TailnetControl::connectable(programs(temp.path(), &TailscaleProgram::ALL));
    let url = "https://home.tail.ts.net";
    let saved = piqueld_store::Addresses {
        public_url: Some(url.into()),
        ..Default::default()
    };
    store
        .put_tailnet_node(Daemon, &node("home"))
        .await
        .expect("save node");
    store
        .set_addresses(Daemon, &saved, None)
        .await
        .expect("save address");
    let state = state
        .with_configuration(&config)
        .with_tailnet(control)
        .with_public_url(url)
        .with_address_sources(piqueld::api::AddressSources {
            public_url: SettingSource::Changed,
            ..Default::default()
        });
    let server = Server::tcp(state.router(FakeAuth)).await;
    let client = server.client();
    client.connect_tailnet(&node("home")).await.expect("retry");
    for result in [
        client.connect_tailnet(&node("away")).await.map(drop),
        client.disconnect_tailnet().await.map(drop),
        client.disconnect_tailscale().await.map(drop),
        client
            .connect_tailscale(&TailscaleRequest {
                hostname: Some(TailnetHostname::parse("away").expect("the name parses")),
                oauth: Some(TailnetServicesRequest {
                    oauth_client_id: "k12345CNTRL".into(),
                    oauth_client_secret: Some("tskey-client-secret-1".into()),
                    tag: None,
                }),
            })
            .await
            .map(drop),
    ] {
        assert_eq!(
            api_error(result.expect_err("the node is in use")).status,
            409
        );
    }
    assert_eq!(
        store.tailnet_node().await.expect("node"),
        Some(node("home"))
    );
    assert!(
        (store.tailnet_services_api().await.expect("client")).is_none(),
        "a refused node keeps the OAuth client out too"
    );
    client
        .put_tailnet_services(&TailnetServicesRequest {
            oauth_client_id: "k12345CNTRL".into(),
            oauth_client_secret: Some("tskey-client-secret-1".into()),
            tag: None,
        })
        .await
        .expect("save the OAuth client");
    client
        .delete_tailnet_services()
        .await
        .expect("the OAuth client is removed while the node is in use");
    let dashboard = client.tailscale().await.expect("overview").dashboard;
    assert_eq!(
        (dashboard.enabled, dashboard.hostname),
        (true, Some(node("home").hostname))
    );
}

/// Connecting stores the name and starts the node, connecting again renames
/// it, and disconnecting forgets it even after Tailscale is removed.
#[tokio::test]
async fn the_node_is_connected_renamed_and_disconnected() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
    let (control, _supervisor) =
        TailnetControl::connectable(programs(temp.path(), &TailscaleProgram::ALL));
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
        (stopped.enabled, stopped.source, stopped.missing_program),
        (false, SettingSource::Default, None)
    );
    for name in ["piqueld", "home"] {
        let TailnetStatus {
            enabled,
            readiness,
            state,
            source,
            hostname,
            ..
        } = client
            .connect_tailnet(&node(name))
            .await
            .expect("the node connects");
        assert_eq!(
            (enabled, readiness, state, source, hostname),
            (
                true,
                Some(CheckState::Pending),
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
    fs::remove_file(temp.path().join(TailscaleProgram::Tailscaled.as_str()))
        .expect("the stand-in is removed");
    let refused = api_error(
        client
            .connect_tailnet(&node("away"))
            .await
            .expect_err("a node needs tailscaled"),
    );
    assert_eq!(refused.code.as_str(), "tailscale_missing");
    assert_eq!(
        store.tailnet_node().await.expect("stored connection"),
        Some(node("home"))
    );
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

/// The apps node is renamed and reset at once, and piqueld refuses a name
/// the dashboard node or a private route's Tailscale Service has, its default
/// included. Neither the dashboard node nor another route's Service can take
/// the apps node's name either, nor the one a pin overrides.
#[tokio::test]
async fn the_apps_node_is_renamed_unless_its_name_is_taken() {
    const KEY: &str = "ingress.apps_hostname";
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
    let (control, _supervisor) =
        TailnetControl::connectable(programs(temp.path(), &TailscaleProgram::ALL));
    let server = Server::tcp(
        state
            .with_configuration(&DaemonConfig::default())
            .with_tailnet(control)
            .router(FakeAuth),
    )
    .await;
    let client = server.client();
    let routed = |name: &str, service: &str| {
        let mut application = new_application();
        let mut manifest =
            serde_json::to_value(&application.manifest).expect("the manifest serializes");
        manifest["metadata"]["name"] = name.into();
        manifest["spec"]["routes"] = serde_json::json!([
            {"hostname": format!("{service}.tail1234.ts.net"), "service": "web", "port": 3000}
        ]);
        application.manifest = serde_json::from_value(manifest).expect("the manifest parses");
        application
    };
    client
        .apply_and_deploy(&routed("notes", "notes"))
        .await
        .expect("the route deploys");

    let renamed = client
        .put_setting(KEY, "team-apps".into())
        .await
        .expect("the apps node is renamed");
    assert_eq!(
        (renamed.value, renamed.source, renamed.default),
        (
            "team-apps".into(),
            SettingSource::Changed,
            "piqueld-apps".into()
        )
    );
    let reserved = client.connect_tailnet(&node("team-apps")).await;
    assert_eq!(
        api_error(reserved.expect_err("the apps node has the name")).status,
        400
    );
    client
        .connect_tailnet(&node("piqueld-apps"))
        .await
        .expect("the former name is free");
    for refused in [
        client.put_setting(KEY, "Piqueld-Apps".into()).await,
        client.put_setting(KEY, "notes".into()).await,
        client.reset_setting(KEY).await,
    ] {
        let error = api_error(refused.expect_err("the name is taken"));
        assert_eq!((error.status, error.code.as_str()), (400, "name_invalid"));
    }
    assert_eq!(store.settings().ingress.apps_hostname.as_str(), "team-apps");
    let deployed = client.apply_and_deploy(&routed("other", "team-apps")).await;
    let error = api_error(deployed.expect_err("the apps node has the Service's name"));
    assert_eq!(
        (error.status, error.code.as_str()),
        (409, "hostname_conflict")
    );

    client
        .disconnect_tailnet()
        .await
        .expect("the dashboard node disconnects");
    let reset = client.reset_setting(KEY).await.expect("the name resets");
    assert_eq!(reset.source, SettingSource::Default);

    let pinned = DaemonConfig::from_toml("[settings.ingress]\napps_hostname = \"team-apps\"")
        .expect("the configuration parses");
    store.configure_settings(pinned.settings.clone(), pinned.requirements());
    let hidden = client.connect_tailnet(&node("piqueld-apps")).await;
    assert_eq!(
        api_error(hidden.expect_err("the apps node takes the name back without its pin")).status,
        400
    );
    let hidden = client
        .apply_and_deploy(&routed("other", "piqueld-apps"))
        .await;
    assert_eq!(
        api_error(hidden.expect_err("the Service can't take it either")).status,
        409
    );
}

/// Without a Tailscale program on the daemon's `PATH`, the status names it
/// and connecting is refused with `tailscale_missing`, storing nothing.
#[tokio::test]
async fn a_node_without_tailscale_is_refused() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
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
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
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

/// While `[tailscale] enabled = false`, a saved node stays saved but every
/// surface reports it off, and neither the API nor setup connects one. The
/// API can still forget it.
#[tokio::test]
async fn a_node_the_file_turns_off_stays_saved_and_stopped() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    (store.put_tailnet_node(Daemon, &node("piqueld")).await).expect("save node");
    let runtime = Arc::new(FakeRuntime::new(&store));
    let state = api_state(&temp, Arc::clone(&store), runtime)
        .await
        .with_tailnet(TailnetControl::off());
    state.apply_tailnet_node().await;
    assert!(!state.tailnet_status().enabled);
    let goal = SetupGoal::Tailscale { hostname: None };
    let plan = state.setup_plan(Some(goal)).await.expect("the plan reads");
    let step = plan.next().expect("a step remains");
    assert_eq!((step.id, step.automatic), (SetupStepId::TailnetNode, false));
    assert_eq!(step.state, CheckState::Blocked);

    seed_account(&database(&temp), "contract-admin", &[("admin", None)]).await;
    let server = Server::tcp(state.router(FakeAuth)).await;
    let client = server.client();
    let overview = client.tailscale().await.expect("the overview reads");
    assert!(overview.dashboard.turned_off());
    assert_eq!(overview.dashboard.hostname, Some(node("piqueld").hostname));
    let capability = |id| {
        let mut capabilities = overview.capabilities.iter();
        capabilities
            .find(|capability| capability.id == id)
            .map(|capability| capability.state)
    };
    assert_eq!(
        capability(TailscaleCapabilityId::DashboardNode),
        Some(CheckState::Disabled)
    );
    assert_eq!(
        capability(TailscaleCapabilityId::TokenBindings),
        Some(CheckState::Unconfigured)
    );
    let refused = client.connect_tailnet(&node("home")).await;
    let error = api_error(refused.expect_err("the file decides"));
    assert_eq!(
        (error.status, error.code.as_str()),
        (409, "integration_pinned")
    );
    assert_eq!(
        store.tailnet_node().await.expect("read"),
        Some(node("piqueld"))
    );
    let status = client.disconnect_tailnet().await.expect("it is forgotten");
    assert!(status.turned_off() && status.hostname.is_none());
    assert_eq!(store.tailnet_node().await.expect("read"), None);
}

/// Tailscale Services OAuth credentials are stored encrypted, updated
/// without re-sending the secret, and removed once.
#[tokio::test]
async fn tailnet_services_credentials_round_trip() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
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
    let (_runtime, pinned_state) = contract_state(&temp, Arc::clone(&store)).await;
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

/// Connect Tailscale reports each capability, connects the dashboard node
/// and lets tailnet bindings wait for it to serve, then disconnects it;
/// with nothing left, disconnecting again finds nothing.
#[tokio::test]
async fn tailscale_reports_each_capability_and_connects_in_one_step() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
    let (control, _supervisor) =
        TailnetControl::connectable(programs(temp.path(), &TailscaleProgram::ALL));
    let server = Server::tcp(
        state
            .with_configuration(&DaemonConfig::default())
            .with_tailnet(control)
            .router(FakeAuth),
    )
    .await;
    let client = server.client();
    let states = |overview: &piqueld_client::system::TailscaleOverview| {
        (overview.capabilities.iter())
            .map(|capability| (capability.id, capability.state))
            .collect::<Vec<_>>()
    };

    let empty = client.tailscale().await.expect("the overview reads");
    assert_eq!(
        states(&empty),
        [
            (
                TailscaleCapabilityId::DashboardNode,
                CheckState::Unconfigured
            ),
            (TailscaleCapabilityId::AppsNode, CheckState::Disabled),
            (TailscaleCapabilityId::Services, CheckState::Unconfigured),
            (
                TailscaleCapabilityId::TokenBindings,
                CheckState::Unconfigured
            ),
        ]
    );
    let request = TailscaleRequest {
        hostname: Some(TailnetHostname::parse("home").expect("the name parses")),
        oauth: None,
    };
    let connected = client
        .connect_tailscale(&request)
        .await
        .expect("Tailscale connects");
    assert_eq!(
        (&connected.dashboard.state, connected.dashboard.source),
        (&BackendState::Starting, SettingSource::Changed)
    );
    assert_eq!(
        states(&connected)[3],
        (TailscaleCapabilityId::TokenBindings, CheckState::Pending),
        "a node that doesn't serve yet can't identify peers"
    );
    assert_eq!(
        store.tailnet_node().await.expect("node"),
        Some(node("home"))
    );

    let disconnected = client
        .disconnect_tailscale()
        .await
        .expect("Tailscale disconnects");
    assert!(!disconnected.dashboard.enabled);
    assert_eq!(store.tailnet_node().await.expect("node"), None);
    let again = api_error(
        client
            .disconnect_tailscale()
            .await
            .expect_err("nothing is connected"),
    );
    assert_eq!(again.status, 404);
}
