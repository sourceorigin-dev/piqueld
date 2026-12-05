use crate::{Actor::Daemon, Author, Store, StoreError};
use piqueld_core::api::RegistryLoginSource;
use piqueld_core::registry::{RegistryHost, RegistryLogin, RegistryLoginError, RegistryUsername};
use std::collections::BTreeMap;

/// The password every login in these tests has, which nothing may show.
const PASSWORD: &str = "hunter2-token";

/// A login named `username`.
fn login(username: &str) -> RegistryLogin {
    RegistryLogin {
        username: RegistryUsername::parse(username).expect("the username is valid"),
        password: PASSWORD.to_owned(),
    }
}

/// The host `host`.
fn host(host: &str) -> RegistryHost {
    RegistryHost::parse(host).expect("the host parses")
}

/// A login applies at once and survives a restart, with its password
/// encrypted at rest and out of the audit trail; deleting it removes it.
#[tokio::test]
async fn a_login_applies_at_once_survives_a_restart_and_is_encrypted() {
    let (directory, store) = Store::temporary().await;
    let route = "PUT /api/v1/system/registries/{host}";
    let request = crate::testing::audit_request(route);
    let author = Author {
        actor: Daemon,
        request: Some(&request),
    };
    let ghcr = host("ghcr.io");
    let saved = store
        .put_registry_login(author, &ghcr, login("bot"))
        .await
        .expect("the login is set");
    assert_eq!(
        (saved.username.as_str(), saved.source),
        ("bot", RegistryLoginSource::Stored)
    );
    assert_eq!(store.registry_logins().get(&ghcr), Some(&login("bot")));
    let stored: Vec<u8> = sqlx::query_scalar("SELECT ciphertext FROM registry_logins")
        .fetch_one(&store.pool)
        .await
        .expect("the row reads");
    assert!(
        !stored
            .windows(PASSWORD.len())
            .any(|window| window == PASSWORD.as_bytes())
    );
    drop(store);

    let store = Store::open_unsynced(directory.path().join("db"))
        .await
        .expect("the store opens");
    assert_eq!(store.registry_logins().get(&ghcr), Some(&login("bot")));
    store
        .delete_registry_login(author, &ghcr)
        .await
        .expect("the login is deleted");
    assert_eq!(store.registry_logins().get(&ghcr), None);
    assert!(matches!(
        store.delete_registry_login(author, &ghcr).await,
        Err(StoreError::NotFound)
    ));
    let audit = store.audit_actions().await;
    assert_eq!(
        audit,
        [
            format!("{route} registry login for ghcr.io set, as \"bot\""),
            format!("{route} registry login for ghcr.io deleted"),
        ]
    );
}

/// A login the configuration file sets wins, and the API can neither
/// replace nor delete it; an invalid login is refused without storing it.
#[tokio::test]
async fn a_configured_login_is_fixed_and_invalid_ones_are_refused() {
    let (_directory, store) = Store::temporary().await;
    let ghcr = host("ghcr.io");
    store
        .put_registry_login(Daemon, &ghcr, login("api"))
        .await
        .expect("the login is set");
    store.configure_registry_logins(BTreeMap::from([(ghcr.clone(), login("file"))]));
    assert_eq!(
        store
            .registry_logins()
            .get(&ghcr)
            .map(|login| login.username.as_str()),
        Some("file")
    );
    for refused in [
        store
            .put_registry_login(Daemon, &ghcr, login("other"))
            .await
            .map(drop),
        store.delete_registry_login(Daemon, &ghcr).await,
    ] {
        assert!(
            matches!(
                refused,
                Err(StoreError::RegistryLogin(RegistryLoginError::Configured(_)))
            ),
            "{refused:?}"
        );
    }
    let hub = RegistryHost::docker_hub();
    let empty = RegistryLogin {
        password: String::new(),
        ..login("bot")
    };
    let invalid = store.put_registry_login(Daemon, &hub, empty).await;
    assert!(matches!(
        invalid,
        Err(StoreError::RegistryLogin(RegistryLoginError::Invalid))
    ));
    assert_eq!(store.registry_logins().get(&hub), None);

    store.configure_registry_logins(BTreeMap::new());
    assert_eq!(
        store
            .registry_logins()
            .get(&ghcr)
            .map(|login| login.username.as_str()),
        Some("api")
    );
}

/// Recovering a lost master key deletes the logins whose passwords it
/// encrypted.
#[tokio::test]
async fn recovering_a_lost_key_deletes_stored_logins() {
    let (directory, store) = Store::temporary().await;
    let ghcr = host("ghcr.io");
    store
        .put_registry_login(Daemon, &ghcr, login("bot"))
        .await
        .expect("the login is set");
    std::fs::write(directory.path().join("secrets.key"), [42; 32]).expect("the key is replaced");
    let recovery = store
        .recover_secret_key(Daemon)
        .await
        .expect("the key is recovered");
    assert_eq!(recovery.deleted_registry_logins, 1);
    assert_eq!(store.registry_logins().get(&ghcr), None);
}
