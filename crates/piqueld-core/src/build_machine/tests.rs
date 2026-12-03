use super::*;

/// The endpoint `value` parses to.
fn endpoint(value: &str) -> BuilderEndpoint {
    BuilderEndpoint::try_from(value.to_owned()).expect("the builder endpoint is valid")
}

#[test]
fn a_builder_is_a_host_and_port_over_tls_or_tcp() {
    for (value, address) in [
        (
            "tls://build.example.ts.net:1234",
            "build.example.ts.net:1234",
        ),
        ("tls://100.64.0.1:1234/", "100.64.0.1:1234"),
        ("tcp://[fd7a::1]:1234", "[fd7a::1]:1234"),
    ] {
        assert_eq!(endpoint(value).address(), address);
    }
    for invalid in [
        "tls://build.example.ts.net",
        "ssh://build.example.ts.net:22",
        "build.example.ts.net:1234",
        "tls://user@build.example:1234",
        "tls://build.example:1234/buildkit",
        "tcp://fd7a::1:1234",
        "tls://:1234",
    ] {
        assert!(
            BuilderEndpoint::try_from(invalid.to_owned()).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn builds_stay_private_over_tls_or_on_loopback() {
    for (value, tls, private) in [
        ("tls://build.example.ts.net:1234", true, true),
        ("tls://127.0.0.1:1234", true, true),
        ("tcp://127.0.0.1:1234", false, true),
        ("tcp://127.8.0.1:1234/", false, true),
        ("tcp://[::1]:1234", false, true),
        ("tcp://localhost:1234", false, true),
        ("tcp://build.example.ts.net:1234", false, false),
        ("tcp://100.64.0.1:1234", false, false),
        ("tcp://[fd7a::1]:1234", false, false),
        ("tcp://localhost.example:1234", false, false),
    ] {
        let endpoint = endpoint(value);
        assert_eq!(endpoint.is_tls(), tls, "{value}");
        assert_eq!(endpoint.is_private(), private, "{value}");
    }
}

#[test]
fn a_build_repository_is_on_a_named_registry_without_a_tag() {
    let repository = BuildRepository::try_from("build.example.ts.net:5000/piqueld".to_owned())
        .expect("the build repository is valid");
    let digest = Sha256Digest::parse(format!("sha256:{}", "a".repeat(64)))
        .expect("the sha256 digest is valid");
    assert_eq!(
        repository.image(&digest).as_str(),
        format!("build.example.ts.net:5000/piqueld@{digest}")
    );
    assert_eq!(repository.registry(), "build.example.ts.net:5000");
    assert_eq!(repository.path(), "piqueld");
    assert_eq!(
        repository.digest_of(&repository.image(&digest)),
        Some(digest.clone())
    );
    for other in [
        "build.example.ts.net:5000/other",
        "build.example.ts.net:5000/piqueld/sub",
    ] {
        let other =
            BuildRepository::try_from(other.to_owned()).expect("the build repository is valid");
        assert_eq!(repository.digest_of(&other.image(&digest)), None);
    }
    for invalid in [
        "piqueld",
        "registry.example/piqueld:v1",
        "registry.example/Piqueld",
    ] {
        assert!(
            BuildRepository::try_from(invalid.to_owned()).is_err(),
            "{invalid}"
        );
    }
}
