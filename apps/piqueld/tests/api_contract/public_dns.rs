//! This server's public addresses, saved over the API and applied without a
//! restart, unless the configuration file sets them.
use super::*;
use piqueld_client::system::{PublicAddressesRequest, SettingSource};
use std::net::IpAddr;

/// A request for `addresses`.
fn request(addresses: &[&str]) -> PublicAddressesRequest {
    PublicAddressesRequest {
        addresses: addresses
            .iter()
            .map(|address| address.parse().expect("the address parses"))
            .collect(),
    }
}

/// Saving addresses stores them once each, refusing one no other machine
/// reaches, saving none is distinct from resetting, and a preview warns
/// about a private address without saving it.
#[tokio::test]
async fn public_addresses_are_saved_previewed_and_reset() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let config = DaemonConfig::default();
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let server = Server::tcp(state.with_configuration(&config).router(FakeAuth)).await;
    let client = server.client();

    let before = client.public_dns().await.expect("the addresses read");
    assert_eq!(
        (before.addresses, before.source),
        (vec![], SettingSource::Default)
    );

    let preview = client
        .check_public_addresses(&request(&["192.168.1.10", "192.168.1.10"]))
        .await
        .expect("the preview runs");
    assert_eq!(preview.addresses.len(), 1, "duplicates count once");
    assert!(preview.warnings[0].starts_with("192.168.1.10: A private address"));
    assert_eq!(
        store.public_addresses().await.expect("the store reads"),
        None
    );

    let local = client
        .set_public_addresses(&request(&["203.0.113.10", "0.0.0.0"]))
        .await;
    let error = api_error(local.expect_err("an unreachable address is refused"));
    assert_eq!(
        (error.status, error.code.as_str()),
        (400, "public_address_invalid")
    );

    let saved = client
        .set_public_addresses(&request(&["203.0.113.10", "2001:db8::10", "203.0.113.10"]))
        .await
        .expect("the addresses are saved");
    let expected: Vec<IpAddr> = request(&["203.0.113.10", "2001:db8::10"]).addresses;
    assert_eq!(
        (saved.addresses, saved.source),
        (expected, SettingSource::Changed)
    );

    let none = client
        .set_public_addresses(&request(&[]))
        .await
        .expect("no addresses are saved");
    assert_eq!(
        (none.addresses, none.source),
        (vec![], SettingSource::Changed)
    );
    assert_eq!(
        store.public_addresses().await.expect("the store reads"),
        Some(vec![])
    );

    let reset = client
        .reset_public_addresses()
        .await
        .expect("the addresses reset");
    assert_eq!(reset.source, SettingSource::Default);
    assert_eq!(
        store.public_addresses().await.expect("the store reads"),
        None
    );
}

/// Addresses the configuration file sets, even to none, can't be changed,
/// and saved ones it overrides are reported.
#[tokio::test]
async fn pinned_public_addresses_are_refused() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    store
        .set_public_addresses(Daemon.into(), Some(&request(&["198.51.100.1"]).addresses))
        .await
        .expect("the addresses are stored");
    let mut config = DaemonConfig::default();
    config.ingress.public_addresses = Some(Vec::new());
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let server = Server::tcp(state.with_configuration(&config).router(FakeAuth)).await;
    let client = server.client();

    let pinned = client.public_dns().await.expect("the addresses read");
    assert_eq!(
        (pinned.addresses, pinned.source, pinned.overridden),
        (
            vec![],
            SettingSource::Configured,
            Some(request(&["198.51.100.1"]).addresses)
        )
    );
    for refused in [
        client
            .set_public_addresses(&request(&["203.0.113.10"]))
            .await,
        client.reset_public_addresses().await,
    ] {
        let error = api_error(refused.expect_err("the addresses are pinned"));
        assert_eq!(
            (error.status, error.code.as_str()),
            (409, "integration_pinned")
        );
    }
}
