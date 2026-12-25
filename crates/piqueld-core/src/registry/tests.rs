use super::*;
use crate::ImageReference;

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

/// A password is trimmed and bounded, and never shown.
#[test]
fn a_password_is_trimmed_bounded_and_hidden() {
    let password = RegistryPassword::parse("  token\n").expect("the password parses");
    assert_eq!(password.expose(), "token");
    assert!(!format!("{password:?}").contains("token"));
    for invalid in [
        String::new(),
        " \t".to_owned(),
        "p".repeat(MAX_PASSWORD_BYTES + 1),
    ] {
        assert_eq!(
            RegistryPassword::parse(&invalid),
            Err(RegistryPasswordError)
        );
    }
    for invalid in [
        String::new(),
        " bot".to_owned(),
        "u".repeat(MAX_USERNAME_BYTES + 1),
    ] {
        RegistryUsername::parse(invalid).expect_err("the username is refused");
    }
}
