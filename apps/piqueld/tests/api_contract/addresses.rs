//! The addresses piqueld serves itself at: the public MCP hostname stored
//! over the API, which a restart applies, unless the configuration file sets
//! it or it collides with another of the installation's hostnames.
use super::*;
use piqueld::api::AddressSources;
use piqueld_client::Hostname;
use piqueld_client::system::{McpHostnameRequest, SettingSource};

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
