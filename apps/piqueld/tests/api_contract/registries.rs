//! Registry logins: set, listed without their passwords, and deleted, unless
//! the configuration file sets them; each refusal has its code.
use super::*;

/// A login is set and listed without its password, then deleted; a
/// malformed host, an empty password, a configured login and a missing one
/// are refused with their status and code.
#[tokio::test]
async fn registry_logins_are_set_listed_and_deleted_unless_configured() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = Arc::new(
        Store::open_unsynced(database(&temp))
            .await
            .expect("the store opens"),
    );
    let (_runtime, state) =
        contract_state(&temp, Arc::clone(&store), &DaemonConfig::default()).await;
    let server = Server::tcp(router(state.clone(), FakeAuth)).await;
    let client = server.client();
    let host = |host: &str| piqueld_core::RegistryHost::parse(host).expect("the host parses");
    let login = |username: &str| piqueld_core::RegistryLogin {
        username: piqueld_core::RegistryUsername::parse(username).expect("the username is valid"),
        password: "hunter2-token".into(),
    };

    let saved = client
        .put_registry_login(&host("ghcr.io"), &login("bot"))
        .await
        .expect("the login is set");
    assert_eq!(saved.username.as_str(), "bot");
    let listed = client
        .registry_logins()
        .await
        .expect("the logins are listed");
    let json = serde_json::to_string(&listed).expect("the logins serialize");
    assert!(
        json.contains("\"ghcr.io\"") && !json.contains("hunter2"),
        "{json}"
    );

    let docker_hub = piqueld_core::RegistryHost::docker_hub();
    store.configure_registry_logins(BTreeMap::from([(docker_hub, login("file"))]));
    let bad = piqueld_core::RegistryLogin {
        password: String::new(),
        ..login("bot")
    };
    let body = serde_json::json!({ "username": "bot", "password": "hunter2-token" });
    for invalid in ["registry", "GHCR.io", "%2e%2e"] {
        let uri = format!("/api/v1/system/registries/{invalid}");
        let (status, error) = api_router(state.clone(), FakeAuth)
            .call(&admin_token(), "PUT", &uri, body.clone())
            .await;
        assert_eq!(
            (status, error["code"].as_str()),
            (400, Some("registry_host_invalid")),
            "{invalid}: {error}"
        );
    }
    for (refused, status, code) in [
        (
            client
                .put_registry_login(&host("quay.io"), &bad)
                .await
                .map(drop),
            422,
            "registry_login_invalid",
        ),
        (
            client
                .put_registry_login(&host("docker.io"), &login("bot"))
                .await
                .map(drop),
            409,
            "registry_login_configured",
        ),
        (
            client.delete_registry_login(&host("docker.io")).await,
            409,
            "registry_login_configured",
        ),
    ] {
        let refused = refused.expect_err("the change is refused");
        assert!(!refused.to_string().contains("hunter2"), "{refused}");
        let error = api_error(refused);
        assert_eq!((error.status, error.code.as_str()), (status, code));
    }

    client
        .delete_registry_login(&host("ghcr.io"))
        .await
        .expect("the login is deleted");
    let missing = api_error(
        client
            .delete_registry_login(&host("ghcr.io"))
            .await
            .expect_err("a missing login is refused"),
    );
    assert_eq!(missing.status, 404);
    let hosts: Vec<_> = client
        .registry_logins()
        .await
        .expect("the logins are listed")
        .into_iter()
        .map(|saved| (saved.host.to_string(), saved.source))
        .collect();
    assert_eq!(
        hosts,
        [(
            "docker.io".to_owned(),
            piqueld_core::api::RegistryLoginSource::Configured
        )]
    );
}
