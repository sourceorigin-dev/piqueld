//! Registry logins: checked and stored, listed without their passwords and
//! deleted, unless the configuration file pins their host.
use super::*;
use piqueld_client::system::{
    RegistryHost, RegistryLoginRequest, RegistryPassword, RegistryUsername,
};

/// A request for `bot`, with `password` if given.
fn request(password: Option<&str>) -> RegistryLoginRequest {
    RegistryLoginRequest {
        username: RegistryUsername::parse("bot").expect("the username parses"),
        password: password.map(|password| RegistryPassword::parse(password).expect("valid")),
    }
}

/// A login is checked, stored and listed beside the configuration file's,
/// never with its password, then deleted. A host the file pins, a login the
/// registry refuses and a new login without a password are refused with
/// their status and code.
#[tokio::test]
async fn registry_logins_are_checked_stored_and_deleted_unless_pinned() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let password = temp.path().join("hub-token");
    std::fs::write(&password, "file-token\n").expect("the password file is written");
    let config = DaemonConfig::from_toml(&format!(
        "[[registries]]\nhost = 'docker.io'\nusername = 'file'\npassword_file = '{}'",
        password.display()
    ))
    .expect("the configuration parses");
    let store = open_store(&temp).await;
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store)).await;
    let server = Server::tcp(state.with_configuration(&config).router(FakeAuth)).await;
    let client = server.client();
    let host = |host: &str| RegistryHost::parse(host).expect("the host parses");

    let saved = (client
        .put_registry_login(&host("ghcr.io"), &request(Some("token")))
        .await)
        .expect("the login is stored");
    assert_eq!((saved.username.as_str(), saved.pinned), ("bot", false));
    let listed = client
        .registry_logins()
        .await
        .expect("the logins are listed");
    let shown: Vec<_> = (listed.iter())
        .map(|login| (login.host.as_str(), login.username.as_str(), login.pinned))
        .collect();
    assert_eq!(
        shown,
        [("docker.io", "file", true), ("ghcr.io", "bot", false)]
    );
    let json = serde_json::to_string(&listed).expect("the logins serialize");
    assert!(!json.contains("token"), "{json}");

    for (refused, status, code) in [
        (
            client
                .put_registry_login(&host("quay.io"), &request(Some("refused")))
                .await,
            422,
            "registry_login_check_failed",
        ),
        (
            client
                .put_registry_login(&host("quay.io"), &request(None))
                .await,
            400,
            "registry_password_required",
        ),
        (
            client
                .put_registry_login(&host("docker.io"), &request(Some("token")))
                .await,
            409,
            "integration_pinned",
        ),
    ] {
        let error = api_error(refused.expect_err("the change is refused"));
        assert_eq!((error.status, error.code.as_str()), (status, code));
    }
    let pinned = api_error(
        (client.delete_registry_login(&host("docker.io")).await)
            .expect_err("only the file sets the host"),
    );
    assert_eq!(
        (pinned.status, pinned.code.as_str()),
        (409, "integration_pinned")
    );
    client
        .delete_registry_login(&host("ghcr.io"))
        .await
        .expect("the login is deleted");
    let missing = api_error(
        (client.delete_registry_login(&host("ghcr.io")).await).expect_err("nothing is stored"),
    );
    assert_eq!(missing.status, 404);
}
