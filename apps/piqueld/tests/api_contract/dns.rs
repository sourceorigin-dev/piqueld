//! DNS provider accounts: stored over the API unless the configuration file
//! pins its own.
use super::*;
use piqueld_client::system::{DnsCredentials, DnsProviderKind, DnsProviderRequest};
use piqueld_core::api::DnsProviderName;

/// A Cloudflare account with `token` as its API token, leaving
/// `manage_records` as it is.
fn cloudflare(token: &str) -> DnsProviderRequest {
    DnsProviderRequest {
        credentials: Some(DnsCredentials::Cloudflare {
            api_token: token.to_owned(),
        }),
        manage_records: None,
    }
}

/// An account is stored, listed without its credentials, and deleted; one
/// without credentials, or deleting a missing one, is refused.
#[tokio::test]
async fn an_account_is_stored_listed_and_deleted() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) = contract_state(&temp, store, &DaemonConfig::default()).await;
    let server = Server::tcp(state.router(FakeAuth)).await;
    let client = server.client();

    let created = client
        .put_dns_provider("main", &cloudflare("token"))
        .await
        .expect("the account is stored");
    assert_eq!(
        (created.kind, created.manage_records),
        (DnsProviderKind::Cloudflare, false)
    );
    let listed = client.dns_providers().await.expect("the accounts list");
    assert!(!listed.pinned);
    assert_eq!(listed.accounts, vec![created]);

    let error = api_error(
        client
            .put_dns_provider(
                "other",
                &DnsProviderRequest {
                    credentials: None,
                    manage_records: None,
                },
            )
            .await
            .expect_err("an account without credentials is refused"),
    );
    assert_eq!(
        (error.status, error.code.as_str()),
        (400, "dns_provider_credentials_required")
    );

    client
        .delete_dns_provider("main")
        .await
        .expect("the account is deleted");
    let missing = api_error(
        client
            .delete_dns_provider("main")
            .await
            .expect_err("a missing account is refused"),
    );
    assert_eq!(missing.status, 404);
}

/// New credentials without `manage_records` keep the account's setting.
#[tokio::test]
async fn new_credentials_keep_whether_records_are_managed() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let (_runtime, state) = contract_state(&temp, store, &DaemonConfig::default()).await;
    let server = Server::tcp(state.router(FakeAuth)).await;
    let client = server.client();
    let managed = DnsProviderRequest {
        manage_records: Some(true),
        ..cloudflare("old")
    };
    client
        .put_dns_provider("main", &managed)
        .await
        .expect("the account is stored");

    let rotated = client
        .put_dns_provider("main", &cloudflare("new"))
        .await
        .expect("the credentials are replaced");

    assert!(rotated.manage_records);
    let listed = client.dns_providers().await.expect("the accounts list");
    assert_eq!(listed.accounts, vec![rotated]);
}

/// While the configuration file lists DNS providers, the listing says so,
/// changes are refused with `integration_pinned`, and stored accounts can
/// still be deleted.
#[tokio::test]
async fn configured_providers_pin_the_stored_accounts() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let token = temp.path().join("cloudflare-token");
    std::fs::write(&token, "token").expect("the token file is written");
    let config = DaemonConfig::from_toml(&format!(
        "[[dns.providers]]\nkind = 'cloudflare'\napi_token_file = '{}'",
        token.display()
    ))
    .expect("the configuration parses");
    let store = open_store(&temp).await;
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let server = Server::tcp(state.with_configuration(&config).router(FakeAuth)).await;
    let client = server.client();

    assert!(
        client
            .dns_providers()
            .await
            .expect("the accounts list")
            .pinned
    );
    let put = api_error(
        client
            .put_dns_provider("main", &cloudflare("token"))
            .await
            .expect_err("the change is refused"),
    );
    assert_eq!((put.status, put.code.as_str()), (409, "integration_pinned"));

    let name = DnsProviderName::parse("old").expect("the name parses");
    store
        .put_dns_provider(Daemon, &name, cloudflare("token"))
        .await
        .expect("an account is stored");
    client
        .delete_dns_provider("old")
        .await
        .expect("the stored account is deleted");
}
