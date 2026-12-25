use super::*;
use crate::Actor::Daemon;

/// The password the tests store, which nothing may show.
const PASSWORD: &str = "hunter2-token";

/// A request for the user `username`, with `password` if given.
fn request(username: &str, password: Option<&str>) -> RegistryLoginRequest {
    RegistryLoginRequest {
        username: RegistryUsername::parse(username).expect("the username is valid"),
        password: password.map(|password| RegistryPassword::parse(password).expect("valid")),
    }
}

/// A login needs a password to be created, keeps it when a change omits
/// it, stores it encrypted, and decrypts it only for the hosts in use.
#[tokio::test]
async fn logins_keep_their_password_until_replaced() {
    let (_directory, store) = Store::temporary().await;
    let ghcr = RegistryHost::parse("ghcr.io").expect("the host parses");
    let put = async |request| store.put_registry_login(Daemon, &ghcr, request).await;
    assert!(matches!(
        put(request("bot", None)).await,
        Err(StoreError::RegistryPasswordRequired)
    ));
    put(request("bot", Some(PASSWORD)))
        .await
        .expect("the login is created");
    put(request("renamed", None))
        .await
        .expect("the login is changed");

    let listed = store.registry_logins().await.expect("the store lists them");
    assert_eq!(
        listed
            .iter()
            .map(|login| login.username.as_str())
            .collect::<Vec<_>>(),
        ["renamed"]
    );
    let ciphertext: Vec<u8> = sqlx::query_scalar("SELECT ciphertext FROM registry_logins")
        .fetch_one(&store.pool)
        .await
        .expect("the row reads");
    assert!(
        !ciphertext
            .windows(PASSWORD.len())
            .any(|window| window == PASSWORD.as_bytes())
    );
    let logins = store
        .registry_login_credentials(|_| true)
        .await
        .expect("the store decrypts them");
    let [(host, login)] = logins.as_slice() else {
        panic!("one login is stored")
    };
    assert_eq!((host, login.password.expose()), (&ghcr, PASSWORD));
    assert_eq!(
        (store.registry_login_credentials(|_| false).await).expect("the store reads them"),
        Vec::new()
    );

    put(request("renamed", Some("replaced")))
        .await
        .expect("the password is replaced");
    let logins = (store.registry_login_credentials(|_| true).await).expect("decrypted");
    assert_eq!(
        logins.first().map(|(_, login)| login.password.expose()),
        Some("replaced")
    );

    store
        .delete_registry_login(Daemon, &ghcr)
        .await
        .expect("the login is deleted");
    assert!(matches!(
        store.delete_registry_login(Daemon, &ghcr).await,
        Err(StoreError::NotFound)
    ));
    assert_eq!(
        store.registry_logins().await.expect("the store lists them"),
        []
    );
}
