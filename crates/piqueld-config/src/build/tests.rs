use super::*;

fn parse(toml: &str) -> Result<BuildConfig, toml::de::Error> {
    toml::from_str(toml)
}

#[test]
fn parallel_is_omitted_unless_set_and_takes_one_to_255() {
    let parallel = |toml| parse(toml).expect("the setting is valid").parallel;
    assert_eq!(parallel(""), None);
    assert_eq!(parallel("parallel = 4"), NonZeroU8::new(4));
    for invalid in ["parallel = 0", "parallel = 256"] {
        assert!(parse(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn a_build_machine_needs_its_builder_and_its_repository() {
    assert_eq!(
        parse("").expect("an empty build config parses"),
        BuildConfig::default()
    );
    let remote = parse(
        "builder = 'tls://build.example.ts.net:1234'\n\
         repository = 'build.example.ts.net:5000/piqueld'",
    )
    .expect("the remote build config parses")
    .remote
    .expect("the build config is remote");
    assert_eq!(
        remote.builder.to_string(),
        "tls://build.example.ts.net:1234"
    );
    assert_eq!(
        remote.repository.to_string(),
        "build.example.ts.net:5000/piqueld"
    );
    for invalid in [
        "builder = 'tls://build.example.ts.net:1234'",
        "repository = 'build.example.ts.net:5000/piqueld'",
        "builder = 'tls://build.example.ts.net'\nrepository = 'registry.example/piqueld'",
        "builder = 'tls://build.example:1234'\nrepository = 'piqueld'",
    ] {
        assert!(parse(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn a_builder_without_tls_is_only_for_loopback() {
    let builder = |builder: &str| {
        parse(&format!(
            "builder = '{builder}'\nrepository = 'build.example.ts.net:5000/piqueld'"
        ))
    };
    for loopback in ["tcp://127.0.0.1:1234", "tcp://localhost:1234"] {
        builder(loopback).expect("a builder on loopback needs no TLS");
    }
    for remote in ["tcp://build.example.ts.net:1234", "tcp://100.64.0.1:1234"] {
        let error = builder(remote)
            .expect_err("a builder on another machine needs TLS")
            .to_string();
        assert!(
            error.contains("build.builder must be tls://host:port"),
            "{remote}: {error}"
        );
    }
}
