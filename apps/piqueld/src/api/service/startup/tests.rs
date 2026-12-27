use super::*;
use piqueld_store::Actor;

#[tokio::test]
async fn stale_buildx_files_do_not_block_local_startup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut config = DaemonConfig::validated_default().expect("default");
    config.server.data_dir = dir.path().to_owned();
    config.docker.socket = dir.path().join("docker.sock");
    std::fs::write(
        dir.path().join(piqueld_docker::RemoteBuilder::DIRECTORY),
        "stale",
    )
    .expect("file instead of a directory");
    let client = ApplicationService::connect_docker(&config)
        .await
        .expect("local startup");
    assert!(
        client
            .build_machine()
            .current()
            .expect("no failure")
            .is_none()
    );
}

#[tokio::test]
async fn a_stored_dashboard_binds_the_private_gateway_unless_the_file_overrides_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open_unsynced(dir.path().join("state.db"))
        .await
        .expect("open store");
    let hostname = Hostname::parse("dashboard.example.com").expect("hostname");
    let stored = piqueld_store::Addresses {
        dashboard_hostname: Some(hostname.clone()),
        ..piqueld_store::Addresses::default()
    };
    store
        .set_addresses(Actor::Setup, &stored, None)
        .await
        .expect("store");
    let mut config = DaemonConfig::validated_default().expect("default");
    store.assume_settings(|settings| {
        settings.ingress.private = true;
    });
    let sources = AddressSources::resolve(&store, &mut config)
        .await
        .expect("resolve");
    assert_eq!(sources.public_url, SettingSource::Changed);
    assert_eq!(config.public_url(), "https://dashboard.example.com");
    assert_eq!(config.ingress.private.dashboard_hostname, Some(hostname));

    let mut override_config =
        DaemonConfig::from_toml("[auth]\npublic_url = 'https://other.example.com'")
            .expect("override");
    AddressSources::resolve(&store, &mut override_config)
        .await
        .expect("resolve override");
    assert_eq!(override_config.public_url(), "https://other.example.com");
    assert_eq!(override_config.ingress.private.dashboard_hostname, None);
}

#[tokio::test]
async fn a_stored_dashboard_the_gateway_cant_serve_is_forgotten_until_an_account_exists() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open_unsynced(dir.path().join("state.db"))
        .await
        .expect("open store");
    let mcp_only = piqueld_store::Addresses {
        mcp_hostname: Some(Hostname::parse("mcp.example.com").expect("hostname")),
        ..piqueld_store::Addresses::default()
    };
    let stored = piqueld_store::Addresses {
        dashboard_hostname: Some(Hostname::parse("dashboard.example.com").expect("hostname")),
        ..mcp_only.clone()
    };
    store
        .set_addresses(Actor::Setup, &stored, None)
        .await
        .expect("store");
    let mut config = DaemonConfig::validated_default().expect("default");
    let sources = AddressSources::resolve(&store, &mut config)
        .await
        .expect("resolve");
    assert_eq!(sources.public_url, SettingSource::Default);
    assert_eq!(config.public_url(), "http://localhost:7845");
    assert_eq!(config.ingress.private.dashboard_hostname, None);
    assert_eq!(store.addresses().await.expect("read"), mcp_only);

    store
        .set_addresses(Actor::Setup, &stored, None)
        .await
        .expect("store");
    let user = piqueld_core::auth::User {
        id: "alice".into(),
        username: "alice".into(),
        display_name: String::new(),
    };
    store
        .seed_auth_user(&user, &piqueld_core::access::Grants::admin())
        .await;
    let mut claimed = DaemonConfig::validated_default().expect("default");
    AddressSources::resolve(&store, &mut claimed)
        .await
        .expect_err("an installation with accounts keeps its address");
}

/// Moves `store`'s dashboard to the origin `destination`, on localhost, a
/// tailnet node or the private gateway, from the tailnet address [`OLD`], as
/// an administrator would.
async fn move_to(store: &Store, destination: &str) {
    let user = piqueld_core::auth::User {
        id: "alice".into(),
        username: "alice".into(),
        display_name: String::new(),
    };
    store
        .seed_auth_user(&user, &piqueld_core::access::Grants::admin())
        .await;
    let session = piqueld_store::NewCredential {
        id: "session".into(),
        secret_hash: "session".into(),
        kind: piqueld_core::auth::CredentialKind::Browser,
        name: "Browser",
        expires_at: None,
        grants: None,
        authenticated_at: Some(piqueld_store::now_secs()),
    };
    store
        .insert_credential("alice", &session)
        .await
        .expect("store the session");
    let old = piqueld_store::Addresses {
        public_url: Some(OLD.into()),
        ..piqueld_store::Addresses::default()
    };
    store
        .set_addresses(Actor::Daemon, &old, None)
        .await
        .expect("store the old address");
    let mut new = piqueld_store::Addresses::default();
    match destination.strip_prefix("https://") {
        Some(host) if host.ends_with(".ts.net") => new.public_url = Some(destination.into()),
        Some(host) => new.dashboard_hostname = Some(Hostname::parse(host).expect("hostname")),
        None => {}
    }
    let caller = piqueld_store::Caller {
        user_id: "alice",
        credential_id: "session",
    };
    let link = piqueld_store::NewInvitation {
        id: "link".into(),
        secret_hash: "link".into(),
        expires_at: piqueld_store::now_secs() + 3600,
    };
    store
        .move_dashboard(caller, &new, destination, &link)
        .await
        .expect("move the dashboard");
}

/// The dashboard's address before [`move_to`].
const OLD: &str = "https://piqueld.tail.ts.net";

#[tokio::test]
async fn a_pending_move_survives_restarts_until_the_file_sets_another_address() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open_unsynced(dir.path().join("state.db"))
        .await
        .expect("open store");
    store.assume_settings(|settings| settings.ingress.private = true);
    move_to(&store, "https://new.example.com").await;
    let started = async |file: &str| {
        let mut config = DaemonConfig::from_toml(file).expect("config");
        let sources = AddressSources::resolve(&store, &mut config)
            .await
            .expect("resolve");
        let pending = store.dashboard_move().await.expect("read").is_some();
        (
            config.public_url().into_owned(),
            sources.public_url,
            pending,
        )
    };
    let new = "https://new.example.com";
    assert_eq!(
        started("").await,
        (new.into(), SettingSource::Changed, true)
    );
    assert_eq!(
        started(&format!("[auth]\npublic_url = '{new}:443/'")).await,
        (format!("{new}:443/"), SettingSource::Configured, true)
    );
    let pinned = "http://localhost:7845";
    assert_eq!(
        started(&format!("[auth]\npublic_url = '{pinned}'")).await,
        (pinned.into(), SettingSource::Configured, false)
    );
    assert_eq!(
        started("").await,
        (OLD.into(), SettingSource::Changed, false),
        "unpinned, the dashboard returns to the address that worked"
    );
}

#[tokio::test]
async fn a_pending_move_nothing_can_serve_is_rolled_back_at_startup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open_unsynced(dir.path().join("state.db"))
        .await
        .expect("open store");
    move_to(&store, "https://new.example.com").await;
    let node = piqueld_core::api::TailnetNodeRequest {
        hostname: piqueld_core::names::TailnetHostname::piqueld(),
    };
    (store.put_tailnet_node(Actor::Daemon, &node).await).expect("store the node");
    let mut node_off = DaemonConfig::from_toml("[tailscale]\nenabled = false").expect("config");
    AddressSources::resolve(&store, &mut node_off)
        .await
        .expect_err("nothing serves the previous address either");
    assert!(store.dashboard_move().await.expect("read").is_some());
    let mut config = DaemonConfig::validated_default().expect("default");
    AddressSources::resolve(&store, &mut config)
        .await
        .expect("private traffic is off, so the previous address applies");
    assert_eq!(config.public_url(), OLD);
    assert_eq!(config.ingress.private.dashboard_hostname, None);
    assert_eq!(store.dashboard_move().await.expect("read"), None);
}

#[tokio::test]
async fn a_failed_start_rolls_the_pending_move_back_unless_the_node_it_needs_is_off() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut config = DaemonConfig::validated_default().expect("default");
    config.server.data_dir = dir.path().to_owned();
    let store = Store::open(config.server.database_path())
        .await
        .expect("open store");
    move_to(&store, "https://new.example.com").await;
    let mut node_off = config.clone();
    node_off.tailscale.enabled = Some(false);
    std::fs::create_dir(config.server.tailscale_dir()).expect("the directory is created");
    std::fs::write(config.server.tailscale_dir().join("tailscaled.state"), "{}")
        .expect("the file is written");
    ApplicationService::abandon_dashboard_move(&node_off, "the socket is taken")
        .await
        .expect("keep the move");
    assert!(store.dashboard_move().await.expect("read").is_some());
    ApplicationService::abandon_dashboard_move(&config, "the socket is taken")
        .await
        .expect("roll back");
    assert_eq!(
        store.addresses().await.expect("read").origin().as_deref(),
        Some(OLD)
    );
}

/// Rolls back a move to `destination` as the host operator, in a daemon
/// started with the configuration `file`, whose node's status is `node`.
/// Returns the rollback's outcome, and where the next start then serves the
/// dashboard when the move was rolled back. With `node_saved`, the
/// installation has a tailnet node by then.
async fn roll_back(
    file: &str,
    destination: &str,
    node: piqueld_core::api::TailnetStatus,
    node_saved: bool,
) -> Result<String, crate::api::ApplicationError> {
    let dir = tempfile::tempdir().expect("tempdir");
    let (service, _ingress) = super::super::dns::tests::service(dir.path(), false).await;
    let store = Arc::clone(&service.store);
    let mut config = DaemonConfig::from_toml(file).expect("config");
    store.configure_settings(config.settings.clone(), config.requirements());
    config.server.data_dir = dir.path().to_owned();
    move_to(&store, destination).await;
    if node_saved {
        let saved = piqueld_core::api::TailnetNodeRequest {
            hostname: piqueld_core::names::TailnetHostname::piqueld(),
        };
        (store.put_tailnet_node(Actor::Daemon, &saved).await).expect("store the node");
    }
    let mut effective = config.clone();
    let sources = (AddressSources::resolve(&store, &mut effective).await).expect("the start");
    let (_status, receiver) = tokio::sync::watch::channel(node);
    let service = service
        .with_configuration(&effective)
        .with_public_url(&effective.public_url())
        .with_address_sources(sources)
        .with_tailnet(crate::tailnet::TailnetControl::pinned(receiver));
    let rolled_back = service.roll_back_dashboard_move(Actor::Daemon).await;
    let pending = store.dashboard_move().await.expect("read").is_some();
    assert_eq!(pending, rolled_back.is_err(), "{file}: {rolled_back:?}");
    assert_eq!(
        rolled_back?.restart,
        !service.addresses().public_url_pinned()
    );
    (AddressSources::resolve(&store, &mut config).await).expect("the next start");
    Ok(config.public_url().into_owned())
}

#[tokio::test]
async fn a_rollback_ignores_an_unusable_previous_address_only_while_the_file_sets_a_served_one() {
    use crate::api::ApplicationError;
    let no_node = piqueld_core::api::TailnetStatus::default;
    let localhost = "http://localhost:7845";
    let node_off = "[server]\nlisten_mode = 'localhost'\n[tailscale]\nenabled = false\n";
    let pinned = format!("{node_off}[auth]\npublic_url = '{localhost}'");
    let served = roll_back(&pinned, localhost, no_node(), true).await;
    assert_eq!(served.expect("the file's address is served"), localhost);
    let unpinned = roll_back(node_off, localhost, no_node(), true).await;
    assert!(
        matches!(unpinned, Err(ApplicationError::RollbackAddress(_))),
        "{unpinned:?}"
    );

    let custom = "https://new.example.com";
    let tailnet = "https://new.tail.ts.net";
    let stopped = piqueld_core::api::TailnetStatus {
        enabled: true,
        url: Some(tailnet.into()),
        ..no_node()
    };
    let gateway = "[settings.ingress]\nprivate = true\n\
                   [ingress.private]\ndashboard_hostname = 'new.example.com'";
    let pin = |url| format!("[auth]\npublic_url = '{url}'");
    for (file, destination, node) in [
        (pin(custom), custom, no_node()),
        (gateway.to_owned(), custom, no_node()),
        (pin(tailnet), tailnet, stopped),
        (format!("{node_off}{}", pin(tailnet)), tailnet, no_node()),
    ] {
        let refused = roll_back(&file, destination, node, false).await;
        assert!(
            matches!(&refused, Err(ApplicationError::PinnedRollback { address, .. }) if address == destination),
            "{file}: {refused:?}"
        );
    }
}

/// Turning off the node is refused while nothing else serves the dashboard,
/// whether its address is stored, set in the file or the node's own, and
/// forgets nothing. A node only the file sets counts once it has run here.
#[tokio::test]
async fn turning_off_the_node_serving_the_dashboard_refuses_to_start() {
    const URL: &str = "https://piqueld.tail.ts.net";
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open_unsynced(dir.path().join("state.db"))
        .await
        .expect("open store");
    let node = piqueld_core::api::TailnetNodeRequest {
        hostname: piqueld_core::names::TailnetHostname::piqueld(),
    };
    (store.put_tailnet_node(Actor::Daemon, &node).await).expect("store the node");
    let stored = piqueld_store::Addresses {
        public_url: Some(URL.into()),
        ..piqueld_store::Addresses::default()
    };
    (store.set_addresses(Actor::Setup, &stored, None).await).expect("store the address");
    let user = piqueld_core::auth::User {
        id: "alice".into(),
        username: "alice".into(),
        display_name: String::new(),
    };
    store
        .seed_auth_user(&user, &piqueld_core::access::Grants::admin())
        .await;

    let off = "[tailscale]\nenabled = false\n";
    let gateway = |hostname, url| {
        format!(
            "{off}[auth]\npublic_url = '{url}'\n\
             [settings.ingress]\nprivate = true\n\
             [ingress.private]\ndashboard_hostname = '{hostname}'"
        )
    };
    for (file, served) in [
        (String::new(), true),
        (off.to_owned(), false),
        (format!("{off}[auth]\npublic_url = '{URL}'"), false),
        (
            format!("{off}[auth]\npublic_url = 'https://other.example.com'"),
            true,
        ),
        (gateway("dashboard.example.com", URL), false),
        (gateway("piqueld.tail.ts.net", URL), true),
        (
            gateway("piqueld.tail.ts.net", &format!("{URL}:9443")),
            false,
        ),
    ] {
        let mut config = DaemonConfig::from_toml(&file).expect("the configuration parses");
        let resolved = AddressSources::resolve(&store, &mut config).await;
        if served {
            resolved.expect(&file);
        } else {
            assert!(
                matches!(&resolved, Err(StartupError::DashboardNodeOff(url)) if url.starts_with(URL)),
                "{file}: {resolved:?}"
            );
        }
    }
    assert_eq!(store.addresses().await.expect("read"), stored);
    assert_eq!(store.tailnet_node().await.expect("read"), Some(node));

    (store.delete_tailnet_node(Actor::Daemon).await).expect("forget the node");
    (store
        .set_addresses(Actor::Daemon, &piqueld_store::Addresses::default(), None)
        .await)
        .expect("forget the address");
    let resolve = async |file: &str| {
        let mut config =
            DaemonConfig::from_toml(&format!("{off}{file}")).expect("the configuration parses");
        config.server.data_dir = dir.path().to_owned();
        AddressSources::resolve(&store, &mut config).await
    };
    let pinned = format!("[auth]\npublic_url = '{URL}'\n");
    let localhost = "[server]\nlisten_mode = 'localhost'\n";
    for file in ["", &pinned] {
        resolve(file).await.expect("no node has run here");
    }
    let state = dir.path().join("tailscale");
    std::fs::create_dir(&state).expect("the directory is created");
    std::fs::write(state.join("tailscaled.state"), "{}").expect("the file is written");
    for file in ["", &pinned, &format!("{pinned}{localhost}")] {
        let resolved = resolve(file).await;
        assert!(
            matches!(resolved, Err(StartupError::DashboardNodeOff(_))),
            "{file}: {resolved:?}"
        );
    }
    let proxied = format!("{pinned}{localhost}allowed_hosts = ['piqueld.tail.ts.net']");
    for file in [localhost, &proxied] {
        resolve(file)
            .await
            .expect("the localhost listener serves it");
    }
}

#[tokio::test]
async fn stored_addresses_apply_only_where_the_file_sets_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open_unsynced(dir.path().join("state.db"))
        .await
        .expect("open store");
    let mcp = Hostname::parse("mcp.example.com").expect("hostname");
    let hooks = Hostname::parse("hooks.example.com").expect("hostname");
    let stored = piqueld_store::Addresses {
        dashboard_hostname: None,
        public_url: Some("https://piqueld.tail.ts.net/".into()),
        mcp_hostname: Some(mcp.clone()),
        webhook_hostname: Some(hooks.clone()),
    };
    store
        .set_addresses(Actor::Setup, &stored, None)
        .await
        .expect("store addresses");

    let mut unpinned = DaemonConfig::validated_default().expect("default config");
    let sources = AddressSources::resolve(&store, &mut unpinned)
        .await
        .expect("resolve unpinned");
    assert_eq!(
        sources,
        AddressSources {
            public_url: SettingSource::Changed,
            mcp_hostname: SettingSource::Changed,
            webhook_hostname: SettingSource::Changed,
        }
    );
    assert_eq!(unpinned.public_url(), "https://piqueld.tail.ts.net");
    assert_eq!(unpinned.ingress.mcp_hostname, Some(mcp));
    assert_eq!(unpinned.ingress.webhook_hostname, Some(hooks));

    let mut collision = DaemonConfig::validated_default().expect("default config");
    collision.ingress.mcp_hostname =
        Some(Hostname::parse("piqueld.tail.ts.net").expect("hostname"));
    AddressSources::resolve(&store, &mut collision)
        .await
        .expect_err("stored URL conflicts with configured MCP hostname");

    let mut configured = DaemonConfig::validated_default().expect("default config");
    configured.auth.public_url = Some("https://pinned.example.com".into());
    configured.ingress.webhook_hostname =
        Some(Hostname::parse("mcp.example.com").expect("hostname"));
    let sources = AddressSources::resolve(&store, &mut configured)
        .await
        .expect("resolve pinned");
    assert_eq!(
        sources,
        AddressSources {
            public_url: SettingSource::Configured,
            mcp_hostname: SettingSource::Default,
            webhook_hostname: SettingSource::Configured,
        }
    );
    assert_eq!(configured.public_url(), "https://pinned.example.com");
    assert_eq!(configured.ingress.mcp_hostname, None);
}
