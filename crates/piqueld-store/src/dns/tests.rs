use super::*;
use crate::Actor::Daemon;

fn name(name: &str) -> DnsProviderName {
    DnsProviderName::parse(name).expect("the name parses")
}

fn cloudflare(api_token: &str) -> DnsCredentials {
    DnsCredentials::Cloudflare {
        api_token: api_token.into(),
    }
}

/// Credentials are stored trimmed and kept when a change omits them, as is
/// `manage_records`, and listing never returns them.
#[tokio::test]
async fn accounts_keep_their_credentials_until_replaced() {
    let (_directory, store) = Store::temporary().await;
    let account = name("cloudflare");
    let put = async |credentials, manage_records| {
        let request = DnsProviderRequest {
            credentials,
            manage_records,
        };
        store.put_dns_provider(Daemon, &account, request).await
    };
    assert!(matches!(
        put(None, None).await,
        Err(StoreError::DnsProvider(
            DnsProviderError::CredentialsRequired
        ))
    ));
    assert!(matches!(
        put(Some(cloudflare(" \n")), None).await,
        Err(StoreError::DnsProvider(DnsProviderError::CredentialEmpty))
    ));

    put(Some(cloudflare(" token\n")), Some(false))
        .await
        .expect("the account is created");
    let changed = put(None, Some(true)).await.expect("the account is changed");

    assert_eq!(changed.kind, DnsProviderKind::Cloudflare);
    assert_eq!(
        store.dns_providers().await.expect("the store lists them"),
        [changed]
    );
    let stored = store
        .dns_provider_credentials(|_| true)
        .await
        .expect("the store decrypts them");
    let [
        StoredDnsProvider {
            credentials,
            manage_records: true,
            ..
        },
    ] = stored.as_slice()
    else {
        panic!("one account manages records")
    };
    assert_eq!(credentials, &cloudflare("token"));

    let replaced = put(Some(cloudflare("replaced")), None)
        .await
        .expect("the credentials are replaced");
    assert!(replaced.manage_records);
    let stored = store
        .dns_provider_credentials(|_| true)
        .await
        .expect("the store decrypts them");
    assert_eq!(
        stored.first().map(|stored| &stored.credentials),
        Some(&cloudflare("replaced"))
    );

    store
        .delete_dns_provider(Daemon, &account)
        .await
        .expect("the account is deleted");
    assert!(matches!(
        store.delete_dns_provider(Daemon, &account).await,
        Err(StoreError::NotFound)
    ));
    assert_eq!(
        store.dns_providers().await.expect("the store lists them"),
        []
    );
}
