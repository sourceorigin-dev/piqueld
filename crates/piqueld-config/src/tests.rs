use super::*;

/// The built-in defaults pass the same validation as a file's.
#[test]
fn empty_document_uses_documented_defaults() {
    assert_eq!(
        DaemonConfig::from_toml("").expect("the config parses"),
        DaemonConfig::validated_default().expect("the default config validates")
    );
}

/// The traffic switches' former places pin them as they used to apply:
/// `[ingress] enabled = false` stopped every route, so it keeps private
/// traffic off unless `[settings.ingress] private` says otherwise.
#[test]
fn former_ingress_switches_pin_public_and_private_traffic() {
    let pins = |document: &str| {
        let configured = DaemonConfig::from_toml(document)
            .expect("the configuration is valid")
            .settings;
        ["ingress.public", "ingress.private"]
            .map(|key| configured.pins(key).then(|| configured.enabled(key)))
    };
    let cases = [
        ("", [None, None]),
        (
            "[ingress]
enabled = true",
            [Some(true), None],
        ),
        (
            "[ingress]
enabled = false",
            [Some(false), Some(false)],
        ),
        (
            "[ingress]
enabled = false
[ingress.private]
enabled = true",
            [Some(false), Some(false)],
        ),
        (
            "[ingress]
enabled = false
[settings.ingress]
private = true",
            [Some(false), Some(true)],
        ),
        (
            "[settings.ingress]
enabled = true
private_enabled = true",
            [Some(true), Some(true)],
        ),
        (
            "[ingress.private]
enabled = true",
            [None, Some(true)],
        ),
        (
            "[settings.ingress]
public = false
private = true",
            [Some(false), Some(true)],
        ),
    ];
    for (document, expected) in cases {
        assert_eq!(pins(document), expected, "{document}");
    }
    for document in [
        "[ingress]
enabled = false
[settings.ingress]
public = true",
        "[ingress]
enabled = true
[settings.ingress]
enabled = true",
        "[settings.ingress]
enabled = true
public = true",
        "[ingress.private]
enabled = true
[settings.ingress]
private = true",
    ] {
        assert!(
            DaemonConfig::from_toml(document).is_err(),
            "accepted {document}"
        );
    }
}

/// `[ingress.private] hostname` pins the apps node's name only when it is
/// set, and can't pin the name `[tailscale]` gives the dashboard node.
#[test]
fn the_apps_node_name_is_pinned_only_when_set() {
    const KEY: &str = "ingress.apps_hostname";
    let load = |document: &str| DaemonConfig::from_toml(document);
    let pinned = |document: &str| {
        load(document)
            .expect("the configuration is valid")
            .settings
            .take(KEY)
    };
    let node = "[tailscale]\nenabled = true\nhostname = 'Home'\n";
    assert_eq!(pinned(""), None);
    assert_eq!(pinned(node), None);
    for (path, name) in [
        ("[ingress.private]\nhostname", "Team-Apps"),
        ("[settings.ingress]\napps_hostname", "2apps"),
    ] {
        assert_eq!(pinned(&format!("{path} = '{name}'")), Some(name.into()));
        for refused in ["home", "two.labels", ""] {
            load(&format!("{node}{path} = '{refused}'")).expect_err("the name is refused");
        }
    }
    load("[ingress.private]\nhostname = 'a'\n[settings.ingress]\napps_hostname = 'a'")
        .expect_err("the name is pinned twice");
}

/// A setting's older path outside `[settings]`, such as `[build] parallel`
/// for `build.parallel`, pins it; an omitted one leaves it to the API, and
/// setting both is refused.
#[test]
fn moved_settings_pin_from_either_path_but_not_both() {
    for (table, field, value) in [
        ("build", "parallel", serde_json::json!(8)),
        ("checkouts", "max_bytes", serde_json::json!(8)),
        ("telemetry", "containers", serde_json::json!(false)),
    ] {
        let key = format!("{table}.{field}");
        let pinned = |document: &str| {
            DaemonConfig::from_toml(document)
                .expect("the configuration is valid")
                .settings
                .take(&key)
        };
        let legacy = format!("[{table}]\n{field} = {value}");
        let current = format!("[settings.{table}]\n{field} = {value}");
        assert_eq!(pinned(""), None, "{key}");
        assert_eq!(pinned(&legacy), Some(value.clone()), "{key}");
        assert_eq!(pinned(&current), Some(value), "{key}");
        let error = DaemonConfig::from_toml(&format!("{legacy}\n{current}"))
            .expect_err("the setting is pinned twice")
            .to_string();
        assert!(
            error.contains(&format!(
                "{key} is set both under [settings] and as [{table}] {field}"
            )),
            "{error}"
        );
    }
}

#[test]
fn unknown_sections_are_rejected() {
    assert!(matches!(
        DaemonConfig::from_toml("[extra]\nvalue = 'x'"),
        Err(ConfigError::Parse(_))
    ));
}

#[test]
fn host_paths_and_listener_settings_are_validated() {
    for document in [
        "[server]\nallowed_hosts = ['*.example.com']",
        "[server]\nallowed_hosts = ['http://example.com']",
        "[server]\nallowed_hosts = ['example.com:7845']",
        "[server]\nallowed_hosts = ['']",
        "[server]\nlisten_mode = 'all'",
        "[server]\ndata_dir = 'relative/state'",
        "[server]\ndata_dir = '/'",
        "[server]\nruntime_dir = 'relative/run'",
        "[server]\nruntime_dir = '/'",
        "[server]\ndata_dir = '/run/piqueld'",
        "[server]\ndata_dir = '/srv/x:/etc'",
        "[server]\ndata_dir = '/srv/a,b'",
        "[docker]\nsocket = 'relative.sock'",
    ] {
        assert!(
            matches!(
                DaemonConfig::from_toml(document),
                Err(ConfigError::Parse(_) | ConfigError::Invalid(_))
            ),
            "accepted {document}"
        );
    }
}

/// The schema's ranges are enforced when the configuration loads, in every
/// table, so the published schema and settings reference never accept a
/// value loading refuses.
#[test]
fn schema_ranges_are_enforced() {
    /// Checks the ranges of the settings in `schema`, the table at `path`
    /// (`ingress.acme`), and in its subtables, returning how many it
    /// checked. The entries of an `array` table, such as `[[dns.providers]]`,
    /// need settings this cannot fill in, so they must have no range.
    fn check(definitions: &Value, schema: &Value, path: &str, array: bool) -> usize {
        let schema = match schema["$ref"].as_str() {
            Some(reference) => &definitions[reference.trim_start_matches("#/definitions/")],
            None => schema,
        };
        let mut checked = ["allOf", "oneOf"]
            .into_iter()
            .flat_map(|key| schema[key].as_array().into_iter().flatten())
            .map(|member| check(definitions, member, path, array))
            .sum();
        for (setting, property) in schema["properties"].as_object().into_iter().flatten() {
            let (nested, array) = match property["type"].as_str() {
                Some("array") => (&property["items"], true),
                _ => (property, array),
            };
            if nested.get("$ref").is_some() || nested.get("oneOf").is_some() {
                let path = if path.is_empty() {
                    setting.clone()
                } else {
                    format!("{path}.{setting}")
                };
                checked += check(definitions, nested, &path, array);
                continue;
            }
            let load =
                |value: u64| DaemonConfig::from_toml(&format!("[{path}]\n{setting} = {value}"));
            let minimum = property["minimum"].as_u64().filter(|minimum| *minimum > 0);
            let maximum = property["maximum"].as_u64();
            for (bound, outside) in [
                (minimum, minimum.map(|minimum| minimum - 1)),
                (maximum, maximum.map(|maximum| maximum + 1)),
            ] {
                let (Some(bound), Some(outside)) = (bound, outside) else {
                    continue;
                };
                assert!(
                    !array,
                    "{path}.{setting}: ranges in array tables go unchecked"
                );
                assert!(load(bound).is_ok(), "{path}.{setting} rejects {bound}");
                assert!(load(outside).is_err(), "{path}.{setting} accepts {outside}");
                checked += 1;
            }
        }
        checked
    }

    let schema = DaemonConfig::json_schema();
    let checked = check(&schema["definitions"], &schema, "", false);
    assert!(checked > 5, "only {checked} bounds were found");
}

#[test]
fn tcp_defaults_to_off_with_or_without_a_server_table() {
    for source in ["", "[server]", "[server]\ndata_dir = '/tmp/p'"] {
        let config = DaemonConfig::from_toml(source).expect("the config parses");
        assert_eq!(config.server.listen_mode, ListenMode::Off);
        assert_eq!(config.server.port, 7845);
    }
    for mode in ["off", "localhost"] {
        let config =
            DaemonConfig::from_toml(&format!("[server]\nlisten_mode = '{mode}'\nport = 8443"))
                .expect("the config parses");
        assert_eq!(config.server.listen_mode.to_string(), mode);
        assert_eq!(config.server.port, 8443);
    }
}

#[test]
fn socket_and_database_use_separate_directories() {
    for (server, socket, database) in [
        (
            "data_dir = '/srv/piqueld'",
            "/run/piqueld/piqueld.sock",
            "/srv/piqueld/piqueld.db",
        ),
        (
            "runtime_dir = '/tmp/piqueld-dev-run'",
            "/tmp/piqueld-dev-run/piqueld.sock",
            "/var/lib/piqueld/piqueld.db",
        ),
    ] {
        let config =
            DaemonConfig::from_toml(&format!("[server]\n{server}")).expect("the config parses");
        assert_eq!(config.server.socket_path(), PathBuf::from(socket));
        assert_eq!(config.server.database_path(), PathBuf::from(database));
    }
}

#[test]
fn parse_failures_keep_the_diagnostic_but_not_the_source_line() {
    let error = DaemonConfig::from_toml(
        "[server]\nport = 7845\n\n[auth]\n# token lifetimes are daemon settings\npublic_url = 'https://secret-token.example.com'\nunknown_key = true",
    )
    .expect_err("the config is invalid");
    let ConfigError::Parse(diagnostic) = &error else {
        panic!("expected a parse error, got {error:?}");
    };
    assert!(
        diagnostic.message.contains("unknown field") && diagnostic.message.contains("unknown_key"),
        "diagnostic should name the offending field: {diagnostic}"
    );
    assert_eq!(
        diagnostic.location,
        Some(piqueld_core::TomlLocation { line: 7, column: 1 })
    );
    let rendered = format!("{:?}", anyhow::Error::new(error));
    assert!(
        !rendered.contains("secret-token"),
        "diagnostic must not echo configuration source: {rendered}"
    );
}

#[test]
fn tailscale_node_settings_are_validated() {
    let config = DaemonConfig::from_toml(
        "[tailscale]\nhostname = 'piqueld-dev'\nauth_key_file = '/run/credentials/ts-auth-key'",
    )
    .expect("the tailscale settings parse");
    assert_eq!(config.tailscale.hostname, "piqueld-dev");
    assert_eq!(
        config.server.tailscale_dir(),
        PathBuf::from("/var/lib/piqueld/tailscale")
    );
    assert_eq!(config.public_url(), "http://localhost:7845");
    let moved = DaemonConfig::from_toml("[server]\nport = 7900").expect("the port parses");
    assert_eq!(moved.public_url(), "http://localhost:7900");
    assert_eq!(config.tailscale.https_port.get(), 443);
    for document in [
        "[tailscale]\nhostname = ''",
        "[tailscale]\nhostname = 'piqueld.example'",
        "[tailscale]\nhostname = '-piqueld'",
    ] {
        assert!(
            DaemonConfig::from_toml(document).is_err(),
            "accepted {document}"
        );
    }
}

#[test]
fn the_dashboard_hostname_needs_private_traffic_and_becomes_the_public_url() {
    let private = "[ingress.private]\nenabled = true\n";
    let config = DaemonConfig::from_toml(&format!(
        "{private}dashboard_hostname = 'dashboard.example.com'"
    ))
    .expect("the dashboard hostname parses");
    assert_eq!(config.public_url(), "https://dashboard.example.com");
    let explicit = DaemonConfig::from_toml(&format!(
        "[auth]\npublic_url = 'https://piqueld.example.com'\n{private}dashboard_hostname = 'dashboard.example.com'"
    ))
    .expect("the explicit public url parses");
    assert_eq!(explicit.public_url(), "https://piqueld.example.com");
    for document in [
        "[ingress]\nenabled = false\n[ingress.private]\nenabled = true\ndashboard_hostname = 'dashboard.example.com'".into(),
        "[ingress]\nenabled = true\n[ingress.private]\ndashboard_hostname = 'dashboard.example.com'".into(),
        format!("{private}dashboard_hostname = '*.example.com'"),
        "[ingress]\nenabled = true\nwebhook_hostname = 'dashboard.example.com'\n\
         [ingress.private]\nenabled = true\ndashboard_hostname = 'dashboard.example.com'"
            .into(),
        "[ingress]\nenabled = true\nmcp_hostname = 'dashboard.example.com'\n\
         [ingress.private]\nenabled = true\ndashboard_hostname = 'dashboard.example.com'"
            .into(),
        "[ingress]\nwebhook_hostname = 'hooks.example.com'\nmcp_hostname = 'hooks.example.com'"
            .into(),
        "[auth]\npublic_url = 'https://piqueld.example.com'\n\
         [ingress]\nmcp_hostname = 'piqueld.example.com'"
            .into(),
    ] {
        assert!(
            DaemonConfig::from_toml(&document).is_err(),
            "accepted {document}"
        );
    }
}

#[test]
fn credential_files_are_read_and_never_shown() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let headers = directory.path().join("otlp-headers");
    std::fs::write(&headers, "authorization: Bearer secret\n").expect("the file is written");
    let source = format!(
        "[telemetry]\nendpoint = 'unix:///run/otel/otlp.sock'\nheaders_file = '{}'",
        headers.display()
    );
    let config = DaemonConfig::from_toml(&source).expect("the config parses");
    assert_eq!(
        config
            .telemetry
            .headers
            .as_ref()
            .expect("the headers are set")
            .expose(),
        "authorization: Bearer secret"
    );
    let shown = format!("{config:?}");
    assert!(
        shown.contains(&format!("from {}", headers.display())),
        "{shown}"
    );
    assert!(!shown.contains("secret"), "{shown}");
}

#[test]
fn dns_providers_accept_credentials_only_from_files() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    for name in ["cf", "ak", "as", "ck"] {
        std::fs::write(directory.path().join(name), format!("{name}-value\n"))
            .expect("the file is written");
    }
    let path = |name: &str| directory.path().join(name).display().to_string();
    let source = format!(
        "[ingress.acme]\nemail = 'admin@example.com'\n\
         [ingress]\npublic_addresses = ['203.0.113.10', '2001:db8::10']\n\
         [[dns.providers]]\nname = 'main'\nkind = 'cloudflare'\napi_token_file = '{}'\nmanage_records = true\n\
         [[dns.providers]]\nkind = 'ovh'\nendpoint = 'ovh-eu'\napplication_key_file = '{}'\n\
         application_secret_file = '{}'\nconsumer_key_file = '{}'",
        path("cf"),
        path("ak"),
        path("as"),
        path("ck")
    );
    let config = DaemonConfig::from_toml(&source).expect("the config parses");
    assert_eq!(
        config
            .dns
            .providers
            .iter()
            .map(|config| (
                config
                    .name
                    .as_ref()
                    .map(piqueld_core::api::DnsProviderName::as_str),
                config.provider.kind(),
                config.manage_records
            ))
            .collect::<Vec<_>>(),
        [(Some("main"), "cloudflare", true), (None, "ovh", false)]
    );
    let shown = format!("{config:?}");
    assert!(!shown.contains("-value"), "{shown}");

    let omitted = DaemonConfig::from_toml("").expect("the config parses");
    let empty = DaemonConfig::from_toml("[ingress]\npublic_addresses = []").expect("parses");
    assert_eq!(
        (
            omitted.ingress.public_addresses,
            empty.ingress.public_addresses
        ),
        (None, Some(Vec::new())),
        "an empty list pins no addresses, while omitting it leaves them to Settings"
    );
    let no_email = DaemonConfig::from_toml("[ingress.acme]\nemail = ''").expect("parses");
    assert_eq!(
        (omitted.ingress.acme.email, no_email.ingress.acme.email),
        (None, Some(String::new())),
        "an empty email pins none, while omitting it leaves it to Settings"
    );

    for invalid in [
        "[[dns.providers]]\nkind = 'cloudflare'\napi_token = 'inline'",
        "[[dns.providers]]\nkind = 'route53'",
        "[[dns.providers]]\nkind = 'cloudflare'\napi_token_file = '/x'\nmanage_record = true",
        "[ingress]\npublic_addresses = ['example.com']",
        "[[dns.providers]]\nkind = 'ovh'\nendpoint = 'ovh-mars'",
        "[ingress.acme]\ndirectory = 'http://acme.example.com/directory'",
        "[ingress.acme]\nemail = 'not an email'",
    ] {
        assert!(
            DaemonConfig::from_toml(invalid).is_err(),
            "accepted {invalid}"
        );
    }
}

/// The example the repository ships, which the daemon suggests with
/// `--config examples/piqueld.toml`, stays valid.
#[test]
fn the_shipped_example_is_valid() {
    DaemonConfig::check(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/piqueld.toml"
    ))
    .expect("the shipped example config is valid");
}

#[test]
fn checks_locate_credential_files_without_reading_them() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let path = directory.path().join("piqueld.toml");
    let check = |document: &str| {
        std::fs::write(&path, document).expect("the file is written");
        DaemonConfig::check(&path)
    };
    let credentials = "[telemetry]\nendpoint = 'unix:///run/otel/otlp.sock'\nheaders_file = 'otlp-headers'\n\
         [ingress.private]\nauth_key_file = 'ts-apps-auth-key'\n\
         [ingress.tunnel]\nenabled = true\ncredentials_file = 'cloudflared-tunnel'\n\
         [[dns.providers]]\nkind = 'cloudflare'\napi_token_file = '/missing/token'";
    check(credentials).expect("the provider credentials are valid");
    DaemonConfig::load(&path).expect_err("`DaemonConfig::load` should be rejected");
    for invalid in [
        "[server]\nport = 0",
        "[ingress.tunnel]\nenabled = true",
        "[[dns.providers]]\nname = 'Main'\nkind = 'cloudflare'\napi_token_file = 'a'",
        "[[dns.providers]]\nname = 'main'\nkind = 'cloudflare'\napi_token_file = 'a'\n\
         [[dns.providers]]\nname = 'main'\nkind = 'cloudflare'\napi_token_file = 'b'",
        "[telemetry]\nheaders_file = 'otlp-headers'",
    ] {
        assert!(check(invalid).is_err(), "accepted {invalid}");
    }
    std::fs::write(
        &path,
        "[[dns.providers]]\nkind = 'cloudflare'\napi_token_file = '/missing/token'",
    )
    .expect("the provider config is written");
    let error = format!(
        "{:#}",
        anyhow::Error::new(DaemonConfig::load(&path).expect_err("the config is invalid"))
    );
    assert!(
        error.contains("could not read `api_token_file` /missing/token"),
        "{error}"
    );
    assert!(matches!(
        DaemonConfig::check(directory.path().join("missing.toml")),
        Err(ConfigError::Read(_))
    ));
}

#[test]
fn public_urls_are_https_origins_or_localhost() {
    for origin in [
        "https://piqueld.example",
        "http://localhost:7845",
        "http://worktree-1a2b3c4d.localhost:7846",
    ] {
        AuthConfig::validate_origin(origin).expect("`AuthConfig::validate_origin` should succeed");
    }
    for origin in [
        "http://piqueld.example",
        "http://localhost.example",
        "https://127.0.0.1",
        "https://user:secret@example.com",
        "https://example.com/path",
        "https://example.com?query",
    ] {
        AuthConfig::validate_origin(origin)
            .expect_err("`AuthConfig::validate_origin` should be rejected");
    }
}

/// `[settings]` sets daemon settings by section, and fails the file, naming
/// the setting, for a value the API would refuse.
#[test]
fn daemon_settings_are_checked_as_the_api_checks_them() {
    let config = DaemonConfig::from_toml(
        "[build]\nbuilder = 'tls://build.example.ts.net:1234'\n\
         repository = 'build.example.ts.net:5000/piqueld'\n\
         [settings.retention]\nfinished_operation_days = 30\n\
         [settings.build]\nunavailable = 'local'",
    )
    .expect("the daemon settings parse");
    let section = |name: &str, field: &str, value: Value| {
        (name.to_owned(), BTreeMap::from([(field.to_owned(), value)]))
    };
    let expected = ConfiguredSettings::from(BTreeMap::from([
        section(
            "retention",
            "finished_operation_days",
            serde_json::json!(30),
        ),
        section("build", "unavailable", serde_json::json!("local")),
    ]));
    assert_eq!(config.settings, expected);
    DaemonConfig::from_toml("[settings.build]\nunavailable = 'local'")
        .expect("a build machine connected through the API may meet the setting's need");
    for (document, named) in [
        (
            "[settings.retention]\nkept_days = 30",
            "retention.kept_days",
        ),
        (
            "[settings.retention]\naudit_days = 'long'",
            "retention.audit_days",
        ),
        (
            "[settings.retention]\naudit_days = -1",
            "retention.audit_days",
        ),
        (
            "[settings.reconciliation]\nscan_interval_seconds = 0",
            "reconciliation.scan_interval_seconds",
        ),
        ("[settings.auth]\nmax_token_days = 0", "auth.max_token_days"),
        (
            "[settings.auth]\nmax_token_days = 'None'",
            "auth.max_token_days",
        ),
        (
            "[settings.auth]\nmax_agent_days = 'none'",
            "auth.max_agent_days",
        ),
        ("[settings.retentoin]", "retentoin"),
    ] {
        let error = DaemonConfig::from_toml(document).expect_err(document);
        assert!(
            matches!(&error, ConfigError::Invalid(message) if message.contains(named)),
            "{document}: {error:?}"
        );
    }
}

/// A number that isn't finite, which JSON would read as `null`, no limit,
/// is refused with its key rather than pinning the setting to no limit.
#[test]
fn pinned_settings_refuse_numbers_that_arent_finite() {
    for literal in ["nan", "inf", "-inf"] {
        let document = format!("[settings.auth]\nmax_token_days = {literal}");
        let error = DaemonConfig::from_toml(&document).expect_err(&document);
        let ConfigError::Parse(diagnostic) = &error else {
            panic!("{document}: {error:?}");
        };
        assert!(
            diagnostic
                .message
                .contains("[settings]: auth.max_token_days must be a finite number"),
            "{document}: {diagnostic}"
        );
    }
}

/// `"none"` pins no limit, over a limit stored through the API, as `null` is
/// there.
#[test]
fn none_pins_no_limit_over_a_stored_one() {
    let config = DaemonConfig::from_toml("[settings.auth]\nmax_token_days = 'none'")
        .expect("the daemon settings parse");
    let layers = SettingLayers {
        configured: config.settings,
        stored: BTreeMap::from([("auth.max_token_days".to_owned(), 30.into())]),
        ..Default::default()
    };
    assert_eq!(layers.effective().auth.max_token_days, None);
}

#[test]
fn private_services_config_validates_oauth_and_tag() {
    let dir = tempfile::tempdir().expect("tempdir creates");
    let secret = dir.path().join("oauth-secret");
    std::fs::write(&secret, "tskey-client-secret\n").expect("secret writes");
    let path = secret.display();

    let empty = DaemonConfig::from_toml("[ingress.private.services]\n").expect("empty table ok");
    assert_eq!(empty.ingress.private.services.api, None);

    let full = DaemonConfig::from_toml(&format!(
        "[ingress.private.services]\noauth_client_id = 'k123'\noauth_client_secret_file = '{path}'\ntag = 'tag:piqueld-service'\n"
    ))
    .expect("valid services config");
    let api = full
        .ingress
        .private
        .services
        .api
        .as_ref()
        .expect("api configured");
    assert_eq!(api.oauth_client_id, "k123");
    assert_eq!(api.oauth_client_secret.expose(), "tskey-client-secret");
    assert_eq!(
        api.tag.as_ref().map(tailscale::TailnetTag::as_str),
        Some("tag:piqueld-service")
    );

    for bad in [
        "[ingress.private.services]\noauth_client_id = 'k123'\n",
        &format!("[ingress.private.services]\noauth_client_secret_file = '{path}'\n"),
        "[ingress.private.services]\ntag = 'tag:piqueld-service'\n",
        &format!(
            "[ingress.private.services]\noauth_client_id = 'bad id'\noauth_client_secret_file = '{path}'\n"
        ),
        &format!(
            "[ingress.private.services]\noauth_client_id = 'k123'\noauth_client_secret_file = '{path}'\ntag = 'not-a-tag'\n"
        ),
    ] {
        DaemonConfig::from_toml(bad).expect_err(bad);
    }
}

/// A configured destination takes a dashboard destination's defaults for
/// what it omits, and an empty list selects nothing; its URL must be one the
/// API would take.
#[test]
fn notification_destinations_tell_omitted_from_empty() {
    use piqueld_core::observability::{ApplicationSelection, DestinationKind, DestinationSettings};
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let url = directory.path().join("url");
    let parse = |url_text: &str, extra: &str| {
        std::fs::write(&url, url_text).expect("the file is written");
        DaemonConfig::from_toml(&format!(
            "[[notifications.destinations]]\nname = 'ops'\nkind = 'slack'\nurl_file = '{}'\n{extra}",
            url.display()
        ))
    };
    let config = parse("https://hooks.example.com/secret\n", "").expect("the config parses");
    let ops = &config.notifications.destinations[0];
    assert_eq!(ops.url.expose(), "https://hooks.example.com/secret");
    assert_eq!(
        ops.settings,
        DestinationSettings::new(DestinationKind::Slack)
    );
    let config = parse(
        "https://hooks.example.com/secret",
        "categories = []\napplications = []\nenabled = false",
    )
    .expect("the config parses");
    let settings = &config.notifications.destinations[0].settings;
    assert!(settings.categories.is_empty() && !settings.enabled);
    assert_eq!(settings.applications, ApplicationSelection::Only([].into()));
    let refused = parse("http://hooks.example.com/secret", "").expect_err("plain HTTP is refused");
    assert!(!format!("{refused:?}").contains("secret"), "{refused:?}");
    parse(
        "https://hooks.example.com/secret",
        "categories = ['recovery']\nmessages = { build_failures = 'hi' }",
    )
    .expect_err("a message needs its category");
}

/// `[github.app]` reads its key and secret from files, and refuses a key
/// that isn't PEM without showing it.
#[test]
fn a_github_app_reads_its_credentials_from_files() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let (key, secret) = (
        directory.path().join("key"),
        directory.path().join("secret"),
    );
    let pem = openssl::rsa::Rsa::generate(2048)
        .and_then(|rsa| rsa.private_key_to_pem())
        .expect("a key is generated");
    std::fs::write(&secret, "webhook secret\n").expect("the file is written");
    let parse = |contents: &[u8], webhook: bool| {
        std::fs::write(&key, contents).expect("the file is written");
        DaemonConfig::from_toml(&format!(
            "[github.app]\nid = 7\nslug = 'piqueld-example'\nowner = 'example'\nprivate_key_file = '{}'\n{}",
            key.display(),
            if webhook {
                format!("webhook_secret_file = '{}'", secret.display())
            } else {
                String::new()
            }
        ))
    };
    let config = parse(&pem, true).expect("the config parses");
    let app = config.github.app.expect("the app is set");
    assert_eq!((app.id, app.organization), (7, false));
    assert_eq!(
        app.webhook_secret.map(|s| s.expose().to_owned()).as_deref(),
        Some("webhook secret")
    );
    let none = parse(&pem, false).expect("the config parses");
    assert!(
        none.github
            .app
            .is_some_and(|app| app.webhook_secret.is_none())
    );
    let refused = parse(b"not a key", false).expect_err("a key must be PEM");
    assert!(!format!("{refused:?}").contains("not a key"), "{refused:?}");
}

/// `[[registries]]` logins read their password from a credential file,
/// which `Debug` never shows, and take one login a host; `check-config`
/// only locates the file.
#[test]
fn registry_logins_read_their_password_file() {
    let directory = tempfile::tempdir().expect("the directory is created");
    let file = directory.path().join("ghcr-token");
    std::fs::write(&file, "hunter2-token\n").expect("the file is written");
    let entry = |host: &str| {
        format!(
            "[[registries]]\nhost = '{host}'\nusername = 'bot'\npassword_file = '{}'\n",
            file.display()
        )
    };
    let config = DaemonConfig::from_toml(&entry("ghcr.io")).expect("the logins parse");
    let [registry] = config.registries.as_slice() else {
        panic!("one login is set")
    };
    let login = registry.login().expect("the password is read");
    assert_eq!(
        (
            registry.host.as_str(),
            login.username.as_str(),
            login.password.expose()
        ),
        ("ghcr.io", "bot", "hunter2-token")
    );
    assert!(!format!("{config:?} {login:?}").contains("hunter2"));

    let twice = DaemonConfig::from_toml(&format!("{}{}", entry("ghcr.io"), entry("ghcr.io")))
        .expect_err("a host takes one login");
    assert!(
        twice
            .to_string()
            .contains("ghcr.io has more than one login"),
        "{twice}"
    );
    for host in ["GHCR.io", "https://ghcr.io", "index.docker.io"] {
        assert!(DaemonConfig::from_toml(&entry(host)).is_err(), "{host}");
    }
    let unread = "[[registries]]\nhost = 'docker.io'\nusername = 'bot'\npassword_file = '/run/credentials/missing'";
    DaemonConfig::from_toml(unread).expect_err("a missing password file fails the file");
    Resolution::Structural
        .during(|| DaemonConfig::from_toml(unread))
        .expect("check-config only locates the file");
}
