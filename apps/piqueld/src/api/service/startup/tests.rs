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

/// Moves `store`'s dashboard to `hostname`, from the tailnet address
/// [`OLD`], as an administrator would.
async fn move_to(store: &Store, hostname: &str) {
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
    let new = piqueld_store::Addresses {
        dashboard_hostname: Some(Hostname::parse(hostname).expect("hostname")),
        ..piqueld_store::Addresses::default()
    };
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
        .move_dashboard(caller, &new, &format!("https://{hostname}"), &link)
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
    move_to(&store, "new.example.com").await;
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
    move_to(&store, "new.example.com").await;
    let mut config = DaemonConfig::validated_default().expect("default");
    AddressSources::resolve(&store, &mut config)
        .await
        .expect("private traffic is off, so the previous address applies");
    assert_eq!(config.public_url(), OLD);
    assert_eq!(config.ingress.private.dashboard_hostname, None);
    assert_eq!(store.dashboard_move().await.expect("read"), None);
}

#[tokio::test]
async fn a_failed_start_rolls_the_pending_move_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut config = DaemonConfig::validated_default().expect("default");
    config.server.data_dir = dir.path().to_owned();
    let store = Store::open(config.server.database_path())
        .await
        .expect("open store");
    move_to(&store, "new.example.com").await;
    ApplicationService::abandon_dashboard_move(&config, "the socket is taken")
        .await
        .expect("roll back");
    assert_eq!(
        store.addresses().await.expect("read").origin().as_deref(),
        Some(OLD)
    );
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
