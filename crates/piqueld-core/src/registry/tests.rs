use super::*;
use crate::ImageReference;

/// A login named `username`, whose password is `secret`.
fn login(username: &str) -> RegistryLogin {
    RegistryLogin {
        username: RegistryUsername::parse(username).expect("the username is valid"),
        password: "secret".to_owned(),
    }
}

/// The host of each image reference's registry, which Docker Hub's
/// spellings share.
#[test]
fn an_image_pulls_from_its_registry_host() {
    for (image, host) in [
        ("nginx:1.27", "docker.io"),
        (
            "user/app@sha256:0123456789abcdef0123456789abcdef",
            "docker.io",
        ),
        ("index.docker.io/library/nginx", "docker.io"),
        ("GHCR.io/org/app:v1", "ghcr.io"),
        (
            "registry.example.com:5000/team/app",
            "registry.example.com:5000",
        ),
        ("localhost:5000/app", "localhost:5000"),
    ] {
        let reference = ImageReference::parse(image).expect("the image reference parses");
        assert_eq!(reference.registry().as_str(), host, "{image}");
        RegistryHost::parse(host).expect("the host parses");
    }
    for host in [
        "GHCR.io",
        "index.docker.io",
        "https://ghcr.io",
        "ghcr.io/org",
        "ghcr.io:0",
        "",
        "registry",
    ] {
        assert!(RegistryHost::parse(host).is_err(), "{host}");
    }
}

/// The configuration file's login wins over a stored one, which the API
/// can't change; neither shows its password.
#[test]
fn a_configured_login_beats_a_stored_one_and_is_fixed() {
    let ghcr = RegistryHost::parse("ghcr.io").expect("the host parses");
    let hub = RegistryHost::docker_hub();
    let logins = RegistryLogins {
        configured: BTreeMap::from([(ghcr.clone(), login("file"))]),
        stored: BTreeMap::from([(ghcr.clone(), login("api")), (hub.clone(), login("hub"))]),
    };
    assert_eq!(
        logins.get(&ghcr).map(|login| login.username.as_str()),
        Some("file")
    );
    assert_eq!(
        logins.get(&hub).map(|login| login.username.as_str()),
        Some("hub")
    );
    assert_eq!(
        logins.check(&ghcr),
        Err(RegistryLoginError::Configured(ghcr.clone()))
    );
    logins.check(&hub).expect("a stored login changes");
    let listed: Vec<_> = logins
        .list()
        .into_iter()
        .map(|saved| {
            (
                saved.host.to_string(),
                saved.username.to_string(),
                saved.source,
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            (
                "docker.io".to_owned(),
                "hub".to_owned(),
                RegistryLoginSource::Stored
            ),
            (
                "ghcr.io".to_owned(),
                "file".to_owned(),
                RegistryLoginSource::Configured
            ),
        ]
    );
    let shown = format!("{logins:?} {:?}", logins.list());
    assert!(!shown.contains("secret"), "{shown}");
}

#[test]
fn a_login_needs_a_username_and_password_within_their_limits() {
    login("bot").check().expect("the login is valid");
    for username in [String::new(), "u".repeat(MAX_USERNAME_BYTES + 1)] {
        RegistryUsername::parse(username).expect_err("the username is refused");
    }
    RegistryUsername::parse("u".repeat(MAX_USERNAME_BYTES)).expect("the longest username is valid");
    for password in [String::new(), "p".repeat(MAX_PASSWORD_BYTES + 1)] {
        let invalid = RegistryLogin {
            password,
            ..login("bot")
        };
        assert_eq!(invalid.check(), Err(RegistryLoginError::Invalid));
    }
}

/// The `OpenAPI` document gives the username and the write-only password
/// the bounds the types check.
#[test]
fn the_login_schema_states_its_bounds() {
    let schema = serde_json::to_value(<RegistryLogin as utoipa::PartialSchema>::schema())
        .expect("the schema serializes");
    let properties = &schema["properties"];
    assert_eq!(properties["username"]["maxLength"], MAX_USERNAME_BYTES);
    assert_eq!(properties["password"]["maxLength"], MAX_PASSWORD_BYTES);
    assert_eq!(properties["password"]["writeOnly"], true);
}
