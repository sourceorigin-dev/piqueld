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

/// A GitHub App asked to report pushes needs a webhook hostname, and one
/// for repository access alone reports none, even with one. Once
/// connected, push delivery can't be pointed anywhere without a hostname,
/// and turning it off makes piqueld forget the webhook's secret.
#[tokio::test]
async fn push_delivery_follows_the_chosen_mode_and_the_webhook_hostname() {
    use piqueld_client::github::{GithubAppMode, GithubAppStart, GithubPush};
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let config = DaemonConfig::default();
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let state = state.with_configuration(&config);
    let start = |mode| GithubAppStart {
        mode: Some(mode),
        ..GithubAppStart::default()
    };
    let bare = Server::tcp(state.clone().router(FakeAuth)).await;
    let refused = api_error(
        bare.client()
            .start_github_app(&start(GithubAppMode::Push))
            .await
            .expect_err("push needs a webhook hostname"),
    );
    assert_eq!(
        (refused.status, refused.code.as_str()),
        (409, "github_webhook_hostname_missing")
    );
    let hooked = Server::tcp(
        state
            .clone()
            .with_webhook_hostname(Some(webhooks("hooks.example.com").hostname))
            .router(FakeAuth),
    )
    .await;
    for (mode, webhook) in [
        (GithubAppMode::Repositories, false),
        (GithubAppMode::Push, true),
    ] {
        let form = hooked
            .client()
            .start_github_app(&start(mode))
            .await
            .expect("the flow starts");
        let manifest: serde_json::Value =
            serde_json::from_str(&form.manifest).expect("the manifest is JSON");
        assert_eq!(
            manifest.get("hook_attributes").is_some(),
            webhook,
            "{mode:?}"
        );
    }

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
    let client = bare.client();
    let refused = api_error(
        client
            .enable_github_webhook()
            .await
            .expect_err("there is no webhook hostname to point at"),
    );
    assert_eq!(
        (refused.status, refused.code.as_str()),
        (409, "github_webhook_hostname_missing")
    );
    let push = async || client.github().await.expect("the status reads").push();
    assert_eq!(push().await, Some(GithubPush::NoHostname));
    let app = client
        .disable_github_webhook()
        .await
        .expect("push delivery turns off");
    assert!(!app.webhook);
    assert_eq!(push().await, Some(GithubPush::Off));
    assert!(
        store
            .github_webhook_secret()
            .await
            .expect("the store reads")
            .is_none()
    );
}
