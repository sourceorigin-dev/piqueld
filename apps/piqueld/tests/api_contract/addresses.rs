//! The addresses piqueld serves itself at: the public MCP and webhook
//! hostnames stored over the API, which a restart applies, unless the
//! configuration file sets them or they collide with another of the
//! installation's hostnames.
use super::*;
use piqueld::api::AddressSources;
use piqueld_client::Hostname;
use piqueld_client::system::{
    GithubAppFollowUp, McpHostnameRequest, SettingSource, WebhookHostnameRequest,
};

/// A request setting the MCP hostname to `hostname`.
fn mcp(hostname: &str) -> McpHostnameRequest {
    McpHostnameRequest {
        hostname: Hostname::parse(hostname).expect("the hostname parses"),
    }
}

/// Setting the hostname stores it and restarts piqueld to apply it;
/// setting one piqueld already serves changes nothing.
#[tokio::test]
async fn the_mcp_hostname_is_stored_and_applied_by_a_restart() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let config = DaemonConfig::default();
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let state = state.with_configuration(&config);
    let server = Server::tcp(state.clone().router(FakeAuth)).await;
    let client = server.client();

    let before = client.addresses().await.expect("the addresses read");
    assert_eq!(
        (before.mcp_hostname, before.mcp_hostname_source),
        (None, SettingSource::Default)
    );
    let unchanged = client
        .remove_mcp_hostname()
        .await
        .expect("removing no hostname succeeds");
    assert!(!unchanged.restart);
    assert!(!state.restart_requested());

    let changed = client
        .set_mcp_hostname(&mcp("mcp.example.com"))
        .await
        .expect("the hostname is stored");
    assert!(changed.restart);
    assert_eq!(
        (
            changed.addresses.mcp_hostname.clone(),
            changed.addresses.mcp_hostname_source
        ),
        (
            Some(mcp("mcp.example.com").hostname),
            SettingSource::Changed
        )
    );
    assert_eq!(
        store
            .addresses()
            .await
            .expect("the store reads")
            .mcp_hostname,
        Some(mcp("mcp.example.com").hostname)
    );
    assert!(state.restart_requested());
}

/// A hostname the configuration file sets can't be changed, and one that is
/// the webhooks' is refused as a conflict.
#[tokio::test]
async fn pinned_and_colliding_mcp_hostnames_are_refused() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let mut config = DaemonConfig::default();
    config.ingress.webhook_hostname = Some(mcp("hooks.example.com").hostname);
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let free = Server::tcp(state.clone().with_configuration(&config).router(FakeAuth)).await;
    let colliding = api_error(
        free.client()
            .set_mcp_hostname(&mcp("hooks.example.com"))
            .await
            .expect_err("the hostname is refused"),
    );
    assert_eq!(
        (colliding.status, colliding.code.as_str()),
        (409, "hostname_conflict")
    );

    config.ingress.mcp_hostname = Some(mcp("mcp.example.com").hostname);
    let pinned = Server::tcp(
        state
            .with_configuration(&config)
            .with_mcp_hostname(config.ingress.mcp_hostname.clone())
            .with_address_sources(AddressSources {
                mcp_hostname: SettingSource::Configured,
                ..AddressSources::default()
            })
            .router(FakeAuth),
    )
    .await;
    let refused = api_error(
        pinned
            .client()
            .remove_mcp_hostname()
            .await
            .expect_err("the hostname is pinned"),
    );
    assert_eq!(
        (refused.status, refused.code.as_str()),
        (409, "integration_pinned")
    );
    assert_eq!(
        store.addresses().await.expect("the store reads"),
        piqueld_store::Addresses::default()
    );
}

/// A hostname an application route uses is refused before anything is
/// stored or a restart is requested, so the route keeps its hostname.
#[tokio::test]
async fn an_mcp_hostname_a_route_uses_is_refused() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let config = DaemonConfig::default();
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let state = state.with_configuration(&config);
    let mut routed = manifest();
    routed.spec.routes = serde_json::from_value(serde_json::json!([
        {"hostname": "notes.example.com", "service": "web", "port": 80}
    ]))
    .expect("the route is valid");
    save(&state, routed).await;
    let server = Server::tcp(state.clone().router(FakeAuth)).await;

    let refused = api_error(
        server
            .client()
            .set_mcp_hostname(&mcp("notes.example.com"))
            .await
            .expect_err("the hostname is refused"),
    );
    assert_eq!(
        (refused.status, refused.code.as_str()),
        (409, "hostname_conflict")
    );
    assert!(!state.restart_requested());
    assert_eq!(
        store.addresses().await.expect("the store reads"),
        piqueld_store::Addresses::default()
    );
    assert_eq!(
        store.reserved_hostnames().await.expect("the store reads"),
        []
    );
}

/// A request setting the webhook hostname to `hostname`.
fn webhooks(hostname: &str) -> WebhookHostnameRequest {
    WebhookHostnameRequest {
        hostname: Hostname::parse(hostname).expect("the hostname parses"),
    }
}

/// Checking a webhook hostname saves nothing; setting it stores it, restarts
/// piqueld, and says the connected GitHub App's webhook URL on GitHub needs
/// changing.
#[tokio::test]
async fn the_webhook_hostname_is_checked_then_stored_and_applied_by_a_restart() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let config = DaemonConfig::default();
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let state = state
        .with_configuration(&config)
        .with_webhook_hostname(Some(webhooks("old-hooks.example.com").hostname));
    store
        .connect_github_app(
            Daemon,
            piqueld_store::NewGithubApp {
                id: 7,
                slug: "piqueld-test".into(),
                name: "piqueld-test".into(),
                owner: piqueld_client::github::GithubLogin::parse("example")
                    .expect("the login is valid"),
                organization: false,
                private_key: "-----BEGIN RSA PRIVATE KEY-----".to_owned().into(),
                webhook_secret: Some("secret".to_owned().into()),
            },
        )
        .await
        .expect("the GitHub App connects");
    let server = Server::tcp(state.clone().router(FakeAuth)).await;
    let client = server.client();

    let checked = client
        .check_webhook_hostname(&webhooks("hooks.example.com"))
        .await
        .expect("the hostname is free");
    assert!(checked.restart && checked.checked);
    assert!(!state.restart_requested());
    assert_eq!(
        store.addresses().await.expect("the store reads"),
        piqueld_store::Addresses::default()
    );

    let changed = client
        .set_webhook_hostname(&webhooks("hooks.example.com"))
        .await
        .expect("the hostname is stored");
    assert!(changed.restart && !changed.checked);
    assert_eq!(
        (
            changed.addresses.webhook_url(),
            changed.addresses.webhook_hostname_source,
            changed.github_app
        ),
        (
            Some("https://hooks.example.com/hooks/github".to_owned()),
            SettingSource::Changed,
            GithubAppFollowUp::UpdateWebhookUrl
        )
    );
    assert_eq!(
        store
            .addresses()
            .await
            .expect("the store reads")
            .webhook_hostname,
        Some(webhooks("hooks.example.com").hostname)
    );
    assert!(state.restart_requested());
}

/// A webhook hostname the configuration file sets can't be changed, and one
/// that is the MCP endpoint's or an application route's is refused, by a
/// check as by saving, before anything is stored.
#[tokio::test]
async fn pinned_and_colliding_webhook_hostnames_are_refused() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let mut config = DaemonConfig::default();
    config.ingress.mcp_hostname = Some(webhooks("mcp.example.com").hostname);
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let mut routed = manifest();
    routed.spec.routes = serde_json::from_value(serde_json::json!([
        {"hostname": "notes.example.com", "service": "web", "port": 80}
    ]))
    .expect("the route is valid");
    save(&state, routed).await;
    let free = Server::tcp(state.clone().with_configuration(&config).router(FakeAuth)).await;
    for hostname in ["mcp.example.com", "notes.example.com"] {
        let checked = api_error(
            free.client()
                .check_webhook_hostname(&webhooks(hostname))
                .await
                .expect_err("the check refuses the hostname"),
        );
        let saved = api_error(
            free.client()
                .set_webhook_hostname(&webhooks(hostname))
                .await
                .expect_err("the hostname is refused"),
        );
        assert_eq!(
            [
                (checked.status, checked.code.as_str()),
                (saved.status, saved.code.as_str())
            ],
            [(409, "hostname_conflict"); 2],
            "{hostname}"
        );
    }
    assert!(!state.restart_requested());

    config.ingress.webhook_hostname = Some(webhooks("hooks.example.com").hostname);
    let pinned = Server::tcp(
        state
            .with_configuration(&config)
            .with_webhook_hostname(config.ingress.webhook_hostname.clone())
            .with_address_sources(AddressSources {
                webhook_hostname: SettingSource::Configured,
                ..AddressSources::default()
            })
            .router(FakeAuth),
    )
    .await;
    let refused = api_error(
        pinned
            .client()
            .remove_webhook_hostname()
            .await
            .expect_err("the hostname is pinned"),
    );
    assert_eq!(
        (refused.status, refused.code.as_str()),
        (409, "integration_pinned")
    );
    assert_eq!(
        store.addresses().await.expect("the store reads"),
        piqueld_store::Addresses::default()
    );
}

/// Signs every request in as `alice` through the browser session `.0`,
/// which a passkey proved when it was stored.
#[derive(Clone, Copy)]
struct Browser(&'static str);

impl Browser {
    /// Stores the session for `alice`, proved now.
    async fn store(self, store: &Store) -> Self {
        let credential = piqueld_store::NewCredential {
            id: self.0.into(),
            secret_hash: self.0.into(),
            kind: piqueld_core::auth::CredentialKind::Browser,
            name: self.0,
            expires_at: None,
            grants: None,
            authenticated_at: Some(piqueld_store::now_secs()),
        };
        store
            .insert_credential("alice", &credential)
            .await
            .expect("the session is stored");
        self
    }
}

impl Authenticator for Browser {
    fn guard<S: Clone + Send + Sync + 'static>(
        self,
        router: axum::Router<S>,
        _document: &utoipa::openapi::OpenApi,
    ) -> axum::Router<S> {
        router.layer(axum::Extension(piqueld::auth::Identity {
            credential: piqueld::auth::Credential::Account {
                user: piqueld_core::auth::User {
                    id: "alice".into(),
                    username: "alice".into(),
                    display_name: String::new(),
                },
                id: self.0.into(),
                proof: piqueld_store::Proof {
                    kind: piqueld_core::auth::CredentialKind::Browser,
                    authenticated_at: Some(piqueld_store::now_secs()),
                },
            },
            grants: piqueld_core::access::Grants::admin(),
            scoped: false,
            tailnet: None,
            resource: None,
        }))
    }
}

/// Moving the dashboard from the tailnet node to localhost saves the new
/// address with an enrollment link there and restarts piqueld; the restarted
/// daemon confirms it with a passkey proved since it started, and refuses to
/// roll back to the tailnet address once no node serves it.
#[tokio::test]
async fn the_dashboard_moves_and_confirms_from_the_new_address() {
    use piqueld_client::system::{
        DashboardAddress, DashboardMoveDependency, DashboardMoveRequest, DashboardMoveState,
    };
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let tailnet = "https://piqueld.tail.ts.net";
    store
        .set_addresses(
            Daemon,
            &piqueld_store::Addresses {
                public_url: Some(tailnet.into()),
                ..piqueld_store::Addresses::default()
            },
            None,
        )
        .await
        .expect("the tailnet address is stored");
    let config =
        DaemonConfig::from_toml("[server]\nlisten_mode = 'localhost'").expect("the config parses");
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    store
        .seed_auth_user(
            &piqueld_core::auth::User {
                id: "alice".into(),
                username: "alice".into(),
                display_name: String::new(),
            },
            &piqueld_core::access::Grants::admin(),
        )
        .await;
    let before = Browser("before").store(&store).await;
    let at_tailnet = state
        .clone()
        .with_configuration(&config)
        .with_public_url(tailnet)
        .with_address_sources(AddressSources {
            public_url: SettingSource::Changed,
            ..AddressSources::default()
        });
    let server = Server::tcp(at_tailnet.clone().router(before)).await;
    let client = server.client();
    let localhost = DashboardMoveRequest {
        address: DashboardAddress::Localhost,
    };

    let plan = client
        .check_dashboard_move(&localhost)
        .await
        .expect("the move checks");
    assert_eq!(
        (plan.prior_origin.as_str(), plan.origin.as_str()),
        (tailnet, "http://localhost:7845")
    );
    assert!(
        plan.accounts
            .iter()
            .any(|account| account.username == "alice")
    );
    assert!(
        plan.dependencies
            .contains(&DashboardMoveDependency::McpAtDashboard)
    );
    assert!(!at_tailnet.restart_requested());

    let started = client
        .move_dashboard(&localhost)
        .await
        .expect("the move starts");
    assert!(
        started
            .enrollment_url
            .starts_with("http://localhost:7845/dashboard/auth#enroll=")
    );
    assert!(at_tailnet.restart_requested());
    assert_eq!(
        store.addresses().await.expect("the store reads").public_url,
        None
    );

    let (_runtime, restarted) = contract_state(&temp, Arc::clone(&store), &config).await;
    let restarted = restarted
        .with_configuration(&config)
        .with_public_url("http://localhost:7845");
    let after = Browser("after").store(&store).await;
    let server = Server::tcp(restarted.clone().router(after)).await;
    let client = server.client();
    let busy = api_error(
        client
            .check_dashboard_move(&localhost)
            .await
            .expect_err("another move is pending"),
    );
    assert_eq!(
        (busy.status, busy.code.as_str()),
        (409, "dashboard_move_unavailable")
    );
    let confirmed = client
        .confirm_dashboard_move()
        .await
        .expect("the move confirms");
    assert!(matches!(
        confirmed.state,
        DashboardMoveState::Confirmed { .. }
    ));
    assert_eq!(
        client
            .dashboard_move()
            .await
            .expect("the status reads")
            .current
            .map(|current| current.state),
        Some(confirmed.state)
    );

    let stranded = api_error(
        client
            .roll_back_dashboard_move()
            .await
            .expect_err("nothing serves the tailnet address any more"),
    );
    assert_eq!(
        (stranded.status, stranded.code.as_str()),
        (409, "setup_address_not_ready")
    );
    assert_eq!(
        store.addresses().await.expect("the store reads").public_url,
        None
    );
    assert!(!restarted.restart_requested());
}
