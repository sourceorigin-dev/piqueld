//! Manifest parsing, validation budgets, canonicalization, and hashing.
#![expect(
    clippy::expect_used,
    reason = "Test helpers expect on fixtures that are valid by construction."
)]

use piqueld_core::ApiErrorCode;
use piqueld_core::{
    ApplicationId, NormalizedApplication, ValidationErrors, parse_json, parse_toml,
};
use proptest::prelude::*;

const TOML: &str = include_str!("fixtures/manifests/prebuilt.toml");
const JSON: &str = include_str!("fixtures/manifests/prebuilt.json");

/// The pinned v2 spec hash of the canonical `prebuilt.toml` fixture.
const GOLDEN_SPEC_HASH: &str =
    "sha256:1c681200abcdfe33443d452ffaab93268d1edbe8d18556b320fb149813edaec9";

fn normalized() -> NormalizedApplication {
    parse_toml(TOML)
        .expect("the toml parses")
        .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"))
}

/// Asserts that validating `manifest` reports exactly `expected` codes and
/// paths, in order.
fn assert_errors(manifest: &str, expected: &[(ApiErrorCode, &str)]) {
    let errors = parse_toml(manifest).expect_err("the manifest is rejected");
    let found = errors
        .0
        .iter()
        .map(|error| {
            (
                ApiErrorCode::parse(&error.code).expect("the api error code is valid"),
                error.path.as_str(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(found, expected);
}

/// Whether validation reported `code`.
fn has_code(errors: &ValidationErrors, code: ApiErrorCode) -> bool {
    errors.0.iter().any(|error| error.code == code)
}

fn valid_manifest(name: &str) -> String {
    format!(
        r#"
api_version = "piqueld.dev/v1alpha1"
kind = "Application"
[metadata]
name = "{name}"
[[spec.services]]
name = "web"
[spec.services.source]
type = "image"
image = "ghcr.io/example/notes:1"
"#
    )
}

#[test]
fn image_manifest_parses_from_both_supported_formats() {
    let toml = parse_toml(TOML).expect("valid TOML manifest");
    let json = parse_json(JSON).expect("valid JSON manifest");
    assert_eq!(toml.name().as_str(), "notes");
    assert_eq!(toml.spec(), json.spec());
    let id = ApplicationId::parse("app-notes-01").expect("the application id is valid");
    assert_eq!(
        toml.normalize(id.clone()).spec_hash(),
        json.normalize(id).spec_hash()
    );
}

/// The example the development quickstart applies stays valid, and its
/// export reads back as the same application.
#[test]
fn the_basic_website_example_is_valid() {
    let example = parse_toml(include_str!("../../../examples/basic-website.toml"))
        .expect("the basic website example parses")
        .normalize(ApplicationId::parse("app-basic-website").expect("the application ID is valid"));
    let reparsed = parse_toml(&example.export_toml().expect("the example exports"))
        .expect("the exported example parses")
        .normalize(example.id().clone());
    assert_eq!(example, reparsed);
}

#[test]
fn normalization_is_canonical_and_round_trips() {
    let validated = parse_toml(TOML).expect("the toml parses");
    let normalized = validated
        .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"));
    let exported = normalized.export_toml().expect("the manifest exports");
    let reparsed = parse_toml(&exported)
        .expect("the toml parses")
        .normalize(normalized.id().clone());
    assert_eq!(normalized, reparsed);
}

#[test]
fn spec_hash_is_pinned_and_ignores_metadata() {
    let app = normalized();
    assert_eq!(app.spec_hash(), GOLDEN_SPEC_HASH);
    let exported = app.export_toml().expect("the manifest exports");
    let renamed = parse_toml(&exported.replace("name = \"notes\"", "name = \"renamed\""))
        .expect("the toml parses")
        .normalize(app.id().clone());
    assert_eq!(renamed.metadata().name.as_str(), "renamed");
    assert_eq!(renamed.spec_hash(), app.spec_hash());
}

/// Normalizing sorts once; hashing and serializing rely on it and sort no
/// more, so a manifest written out of order keeps its hash.
#[test]
fn an_unsorted_manifest_keeps_its_spec_hash() {
    let app = parse_toml(
        r#"
api_version = "piqueld.dev/v1alpha1"
kind = "Application"
[metadata]
name = "notes"
[[spec.volumes]]
name = "uploads"
[[spec.volumes]]
name = "data"
[[spec.services]]
name = "web"
depends_on = ["worker", "api"]
[spec.services.source]
type = "image"
image = "ghcr.io/example/notes:1.4.0"
[[spec.services]]
name = "worker"
[spec.services.source]
type = "image"
image = "ghcr.io/example/notes:1.4.0"
[[spec.services]]
name = "api"
[spec.services.source]
type = "image"
image = "ghcr.io/example/notes:1.4.0"
"#,
    )
    .expect("the toml parses")
    .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"));
    assert_eq!(
        app.spec_hash(),
        "sha256:1b1d6533fce5246d90fc809d255a890c112ad1c643a4b8c743b15bdf12b50b97"
    );
}

#[test]
fn command_order_is_significant_but_argument_order_is_preserved_too() {
    let base = r#"
api_version = "piqueld.dev/v1alpha1"
kind = "Application"
[metadata]
name = "notes"
[[spec.services]]
name = "web"
command = ["sh", "-c"]
arguments = ["echo", "hi"]
[spec.services.source]
type = "image"
image = "nginx:1"
"#;
    let swapped = base.replace("\"sh\", \"-c\"", "\"-c\", \"sh\"");
    let id = ApplicationId::parse("app-notes-01").expect("the application id is valid");
    let left = parse_toml(base)
        .expect("the toml parses")
        .normalize(id.clone());
    let right = parse_toml(&swapped).expect("the toml parses").normalize(id);
    assert_ne!(left.spec_hash(), right.spec_hash());
}

/// Builds a manifest whose services declare the given startup dependencies.
fn dependency_manifest(services: &[(&str, &[&str])]) -> String {
    use std::fmt::Write;
    let mut manifest = String::from(
        "api_version = \"piqueld.dev/v1alpha1\"\nkind = \"Application\"\n[metadata]\nname = \"notes\"\n",
    );
    for (name, depends_on) in services {
        write!(
            manifest,
            "[[spec.services]]\nname = \"{name}\"\ndepends_on = {depends_on:?}\n[spec.services.source]\ntype = \"image\"\nimage = \"nginx:1.27\"\n"
        )
        .expect("the value deserializes");
    }
    manifest
}

fn dependency_errors(services: &[(&str, &[&str])]) -> Vec<(String, String)> {
    parse_toml(&dependency_manifest(services))
        .expect_err("the manifest is rejected")
        .0
        .into_iter()
        .map(|error| (error.code, error.path))
        .collect()
}

#[test]
fn service_dependencies_are_canonical_and_hashed() {
    let app = parse_toml(&dependency_manifest(&[
        ("web", &["db", "cache"]),
        ("db", &[]),
        ("cache", &[]),
    ]))
    .expect("the toml parses")
    .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"));
    let web = &app.spec().services[2];
    assert_eq!(
        web.depends_on
            .iter()
            .map(piqueld_core::ServiceName::as_str)
            .collect::<Vec<_>>(),
        ["cache", "db"]
    );
    let reparsed = parse_toml(&app.export_toml().expect("the manifest exports"))
        .expect("the toml parses")
        .normalize(app.id().clone());
    assert_eq!(app, reparsed);
    let independent = parse_toml(&dependency_manifest(&[
        ("web", &[]),
        ("db", &[]),
        ("cache", &[]),
    ]))
    .expect("the toml parses")
    .normalize(app.id().clone());
    assert_ne!(app.spec_hash(), independent.spec_hash());
}

#[test]
fn service_dependencies_reject_unknown_duplicate_and_cyclic_names() {
    assert_eq!(
        dependency_errors(&[("web", &["db", "db", "missing"]), ("db", &[])]),
        [
            (
                ApiErrorCode::ServiceDependencyDuplicate.into(),
                "spec.services[0].depends_on[1]".into()
            ),
            (
                ApiErrorCode::ServiceDependencyMissing.into(),
                "spec.services[0].depends_on[2]".into()
            ),
        ]
    );
    assert_eq!(
        dependency_errors(&[("web", &["db"; 65]), ("db", &[])]),
        [(
            ApiErrorCode::ServiceDependencyCountExcessive
                .as_str()
                .into(),
            "spec.services[0].depends_on".into()
        )]
    );
    assert_eq!(
        dependency_errors(&[("web", &["web"])]),
        [(
            ApiErrorCode::ServiceDependencyCycle.into(),
            "spec.services[0].depends_on".into()
        )]
    );
    assert_eq!(
        dependency_errors(&[
            ("web", &["api"]),
            ("api", &["db"]),
            ("db", &["api"]),
            ("cache", &[]),
        ]),
        [0, 1, 2]
            .map(|index| (
                ApiErrorCode::ServiceDependencyCycle.into(),
                format!("spec.services[{index}].depends_on")
            ))
            .to_vec()
    );
}

/// A bare container port, as other tools write `ports`, is a decode error at
/// that entry: a published port is a table.
#[test]
fn bare_container_ports_are_rejected() {
    let error = parse_toml(
        r#"
api_version = "piqueld.dev/v1alpha1"
kind = "Application"
[metadata]
name = "notes"
[[spec.services]]
name = "web"
ports = [8080]
[spec.services.source]
type = "image"
image = "nginx:1.27"
"#,
    )
    .expect_err("the manifest is rejected");
    let [error] = error.0.as_slice() else {
        panic!("expected one decode error: {error}");
    };
    assert_eq!(error.code, ApiErrorCode::ManifestDecodeFailed);
    assert_eq!(error.path, "spec.services[0].ports[0]");
    assert!(
        error.message.starts_with("invalid type: integer `8080`"),
        "{}",
        error.message
    );
}

/// Every property name in the manifest JSON schema survives decode path
/// redaction, so a new manifest field can't truncate its decode errors, and
/// the key after every map property is redacted, so a new map can't leak its
/// keys.
#[test]
fn decode_paths_keep_every_manifest_field() {
    /// Whether `schema` is a map, following references into `root` and
    /// through `allOf`, `oneOf` and `anyOf`, so a map behind a named type
    /// counts too.
    fn is_map(schema: &serde_json::Value, root: &serde_json::Value) -> bool {
        if schema
            .get("additionalProperties")
            .is_some_and(serde_json::Value::is_object)
        {
            return true;
        }
        if let Some(reference) = schema.get("$ref").and_then(serde_json::Value::as_str) {
            return reference
                .strip_prefix('#')
                .and_then(|pointer| root.pointer(pointer))
                .is_some_and(|target| is_map(target, root));
        }
        ["allOf", "oneOf", "anyOf"].iter().any(|key| {
            schema
                .get(key)
                .and_then(serde_json::Value::as_array)
                .is_some_and(|schemas| schemas.iter().any(|schema| is_map(schema, root)))
        })
    }
    /// Collects each property's name and whether its value is a map.
    fn property_names(
        schema: &serde_json::Value,
        root: &serde_json::Value,
        names: &mut Vec<(String, bool)>,
    ) {
        match schema {
            serde_json::Value::Object(object) => {
                if let Some(serde_json::Value::Object(properties)) = object.get("properties") {
                    names.extend(
                        properties
                            .iter()
                            .map(|(name, property)| (name.clone(), is_map(property, root))),
                    );
                }
                for value in object.values() {
                    property_names(value, root, names);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    property_names(item, root, names);
                }
            }
            _ => {}
        }
    }
    let definitions = serde_json::json!({"defs": {"Map": {"additionalProperties": {}}}});
    assert!(is_map(
        &serde_json::json!({"$ref": "#/defs/Map"}),
        &definitions
    ));
    let schema = piqueld_core::manifest::ApplicationManifest::json_schema();
    let mut names = Vec::new();
    property_names(&schema, &schema, &mut names);
    assert!(names.iter().any(|(name, _)| name == "stop_service"));
    assert!(
        names
            .iter()
            .any(|(name, map)| name == "environment" && *map)
    );
    let redacted = names
        .iter()
        .filter(|(name, _)| piqueld_core::manifest::safe_decode_path(name) != *name)
        .collect::<std::collections::BTreeSet<_>>();
    assert!(
        redacted.is_empty(),
        "redacted manifest fields: {redacted:?}"
    );
    let leaking = names
        .iter()
        .filter(|(name, map)| {
            *map && piqueld_core::manifest::safe_decode_path(&format!("{name}.image")) != *name
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert!(leaking.is_empty(), "maps keeping their keys: {leaking:?}");
}

#[test]
fn decode_errors_name_the_rejected_field() {
    let manifest = format!(
        r#"{}
[[spec.jobs]]
name = "migrate"
service = "web"
command = ["notes"]
run = "before-rollout"
stop_service = "yes"
"#,
        valid_manifest("notes")
    );
    let error = parse_toml(&manifest).expect_err("the manifest is rejected");
    let [error] = error.0.as_slice() else {
        panic!("expected one decode error: {error}");
    };
    assert_eq!(error.code, ApiErrorCode::ManifestDecodeFailed);
    assert_eq!(error.path, "spec.jobs[0].stop_service");
}

/// A map key is redacted from decode errors even when it matches a field name.
#[test]
fn decode_errors_redact_map_keys_named_like_fields() {
    let manifest = format!(
        r#"{}
[spec.services.environment]
image = ["notes"]
"#,
        valid_manifest("notes")
    );
    let error = parse_toml(&manifest).expect_err("the manifest is rejected");
    let [error] = error.0.as_slice() else {
        panic!("expected one decode error: {error}");
    };
    assert_eq!(error.code, ApiErrorCode::ManifestDecodeFailed);
    assert_eq!(error.path, "spec.services[0].environment");
}

#[test]
fn malformed_and_invalid_manifests_return_safe_validation_errors() {
    let error = parse_toml(include_str!("fixtures/manifests/invalid.toml"))
        .expect_err("the manifest is rejected");
    assert!(has_code(&error, ApiErrorCode::ApiVersionUnsupported));
    assert!(has_code(&error, ApiErrorCode::ImageInvalid));
    let display = error.to_string();
    for item in &error.0 {
        assert!(display.contains(&item.code), "{display}");
        assert!(display.contains(&item.path), "{display}");
    }
    let error = parse_json("{\"api_version\":").expect_err("the json is rejected");
    assert!(
        error
            .0
            .iter()
            .all(|error| error.code == ApiErrorCode::ManifestDecodeFailed)
    );
}

#[test]
fn registry_host_case_is_canonicalized_and_ipv6_is_rejected() {
    for (reference, canonical) in [
        ("GHCR.IO/example/notes:1", "ghcr.io/example/notes:1"),
        ("LOCALHOST/notes:1", "localhost/notes:1"),
    ] {
        let uppercased = valid_manifest("notes").replace(
            "image = \"ghcr.io/example/notes:1\"",
            &format!("image = \"{reference}\""),
        );
        let app = parse_toml(&uppercased)
            .expect("uppercase registry hosts are accepted")
            .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"));
        match &app.spec().services[0].source {
            piqueld_core::manifest::ValidatedSource::Image { image } => {
                assert_eq!(image.as_str(), canonical);
            }
            piqueld_core::manifest::ValidatedSource::Git { .. } => panic!("expected image source"),
        }
    }

    let ipv6 = valid_manifest("notes").replace("ghcr.io/example", "[::1]:5000/example");
    let error = parse_toml(&ipv6).expect_err("the manifest is rejected");
    assert!(has_code(&error, ApiErrorCode::ImageInvalid));
}

/// Each environment entry is checked by key and value; errors quote the key.
#[test]
fn environment_entries_are_checked_and_errors_quote_the_key() {
    let long_key = "k".repeat(256);
    let long_value = "v".repeat(65_537);
    for (key, value, code, quoted) in [
        (
            "valid_KEY",
            long_value.as_str(),
            ApiErrorCode::EnvironmentValueExcessive,
            "'valid_KEY'",
        ),
        (
            "9starts_digit",
            "1",
            ApiErrorCode::EnvironmentNameInvalid,
            "'9starts_digit'",
        ),
        (
            long_key.as_str(),
            "1",
            ApiErrorCode::EnvironmentNameInvalid,
            "at most 255 bytes",
        ),
        (
            piqueld_core::resource::INGRESS_PROXIES_ENV,
            "0.0.0.0/0",
            ApiErrorCode::EnvironmentNameInvalid,
            "reserved",
        ),
    ] {
        let manifest = format!(
            "{}[spec.services.environment]\n\"{key}\" = \"{value}\"\n",
            valid_manifest("notes")
        );
        let errors = parse_toml(&manifest).expect_err("the manifest is rejected");
        let error = errors
            .0
            .iter()
            .find(|error| error.code == code)
            .unwrap_or_else(|| panic!("{code} for {quoted}: {errors:?}"));
        let field = if code == ApiErrorCode::EnvironmentNameInvalid {
            "name"
        } else {
            "value"
        };
        assert_eq!(
            error.path,
            format!("spec.services[0].environment.{field}"),
            "{quoted}"
        );
        assert!(error.message.contains(quoted), "{}", error.message);
    }
}

/// `count` items made by `item`, one per index.
fn repeated(count: usize, item: impl Fn(usize) -> String) -> Vec<String> {
    (0..count).map(item).collect()
}

#[test]
fn collection_and_argument_budgets_are_enforced() {
    let manifest = valid_manifest("notes");
    let arguments = |arguments: Vec<String>| {
        manifest.replace(
            "[spec.services.source]",
            &format!(
                "arguments = [{}]\n[spec.services.source]",
                arguments.join(", ")
            ),
        )
    };
    let volume = |index| format!("[[spec.volumes]]\nname = \"vol{index}\"");
    let mount = |index| {
        format!("[[spec.services.mounts]]\nvolume = \"vol{index}\"\ntarget = \"/data{index}\"")
    };
    let service = |index| {
        format!(
            "[[spec.services]]\nname = \"svc{index}\"\n[spec.services.source]\ntype = \"image\"\nimage = \"nginx:1\""
        )
    };
    for (manifest, code) in [
        (
            arguments(repeated(129, |index| format!("\"arg{index}\""))),
            ApiErrorCode::ProcessArgumentsExcessive,
        ),
        (
            arguments(vec![format!("\"{}\"", "x".repeat(4_097))]),
            ApiErrorCode::ProcessArgumentsExcessive,
        ),
        (
            format!(
                "{manifest}[spec.services.environment]\n{}",
                repeated(257, |index| format!("KEY_{index} = \"1\"")).join("\n")
            ),
            ApiErrorCode::EnvironmentCountExcessive,
        ),
        (
            format!(
                "{manifest}{}\n{}",
                repeated(33, mount).join("\n"),
                repeated(33, volume).join("\n")
            ),
            ApiErrorCode::MountCountExcessive,
        ),
        (
            format!("{manifest}{}", repeated(64, service).join("\n")),
            ApiErrorCode::ServiceCountExcessive,
        ),
        (
            format!("{manifest}{}", repeated(65, volume).join("\n")),
            ApiErrorCode::VolumeCountExcessive,
        ),
    ] {
        let errors = parse_toml(&manifest).expect_err("the manifest is rejected");
        assert!(has_code(&errors, code), "{code}: {errors:?}");
    }
}

#[test]
fn the_health_probe_and_telemetry_paths_are_reserved() {
    for target in [
        "/run/piqueld/probe",
        "/run/piqueld/probe/inner",
        "/run/piqueld/telemetry",
        "/run/piqueld/telemetry/otlp.sock",
    ] {
        let manifest = format!(
            r#"
api_version = "piqueld.dev/v1alpha1"
kind = "Application"
[metadata]
name = "notes"
[[spec.volumes]]
name = "data"
[[spec.services]]
name = "web"
[spec.services.source]
type = "image"
image = "nginx:1"
[[spec.services.mounts]]
volume = "data"
target = "{target}"
"#
        );
        let errors = parse_toml(&manifest).expect_err("the manifest is rejected");
        assert!(
            has_code(&errors, ApiErrorCode::MountTargetUnsafe),
            "{target}"
        );
    }
}

/// One service per application receives telemetry; the flag is part of the
/// spec hash.
#[test]
fn at_most_one_service_receives_telemetry() {
    let service = |name: &str| {
        format!(
            "[[spec.services]]\nname = \"{name}\"\nreceives_telemetry = true\n[spec.services.source]\ntype = \"image\"\nimage = \"nginx:1\"\n"
        )
    };
    let header = "api_version = \"piqueld.dev/v1alpha1\"\nkind = \"Application\"\n[metadata]\nname = \"notes\"\n";
    assert_errors(
        &format!("{header}{}{}", service("a"), service("b")),
        &[(
            ApiErrorCode::TelemetryReceiverDuplicate,
            "spec.services[1].receives_telemetry",
        )],
    );
    let id = ApplicationId::parse("app-notes-01").expect("the application id is valid");
    let receiving = parse_toml(&format!("{header}{}", service("a")))
        .expect("the toml parses")
        .normalize(id.clone());
    let plain = parse_toml(&format!(
        "{header}{}",
        service("a").replace("receives_telemetry = true\n", "")
    ))
    .expect("the toml parses")
    .normalize(id);
    assert!(receiving.spec().services[0].receives_telemetry);
    assert_errors(
        &format!(
            "{header}{}",
            service("a").replace("receives_telemetry", "replicas = 2\nreceives_telemetry")
        ),
        &[(
            ApiErrorCode::TelemetryReceiverReplicas,
            "spec.services[0].replicas",
        )],
    );
    assert_eq!(
        receiving.spec().services[0].rollout_policy().order,
        piqueld_core::manifest::RolloutOrder::StopFirst
    );
    assert_ne!(receiving.spec_hash(), plain.spec_hash());
}

#[test]
fn gateway_ports_validate_mappings_independently_of_replicas() {
    let service = |name: &str, extra: &str| {
        format!(
            "[[spec.services]]\nname = \"{name}\"\n{extra}[spec.services.source]\ntype = \"image\"\nimage = \"stalwartlabs/stalwart:v0.13\"\n"
        )
    };
    let header = "api_version = \"piqueld.dev/v1alpha1\"\nkind = \"Application\"\n[metadata]\nname = \"mail\"\n";
    let id = ApplicationId::parse("app-mail-01").expect("the application id is valid");
    let mail = parse_toml(&format!(
        "{header}{}",
        service(
            "smtp",
            "replicas = 2\nports = [{ published = 25 }, { published = 2465, target = 465 }]\n"
        )
    ))
    .expect("the toml parses")
    .normalize(id);
    let ports = &mail.spec().services[0].ports;
    assert_eq!(
        ports
            .iter()
            .map(|port| (port.published.get(), port.target.get()))
            .collect::<Vec<_>>(),
        [(25, 25), (2465, 465)]
    );
    assert_eq!(
        mail.spec().services[0].rollout_policy().order,
        piqueld_core::manifest::RolloutOrder::StartFirst
    );
    assert_errors(
        &format!(
            "{header}{}{}",
            service(
                "smtp",
                "ports = [{ published = 25 }, { published = 0 }, { published = 2525, target = 25 }]\n"
            ),
            service("relay", "ports = [{ published = 25, target = 0 }]\n")
        ),
        &[
            (
                ApiErrorCode::PortInvalid,
                "spec.services[0].ports[1].published",
            ),
            (
                ApiErrorCode::PortDuplicate,
                "spec.services[0].ports[2].target",
            ),
            (
                ApiErrorCode::PortDuplicate,
                "spec.services[1].ports[0].published",
            ),
            (
                ApiErrorCode::PortInvalid,
                "spec.services[1].ports[0].target",
            ),
        ],
    );
}

/// Hardening is part of the spec hash, so turning it on redeploys; it
/// can't set a telemetry receiver's user or let anything mount at a
/// read-only root's `/tmp`.
#[test]
fn security_settings_are_hashed_and_validated() {
    let security = "\n[spec.services.security]\nuser = \"1000:1000\"\nread_only_root = true\ndrop_capabilities = true\nno_new_privileges = true\n";
    let manifest = |extra: &str| format!("{}{security}{extra}", valid_manifest("notes"));
    let id = ApplicationId::parse("app-notes-01").expect("the application id is valid");
    let hardened = parse_toml(&manifest(""))
        .expect("the toml parses")
        .normalize(id.clone());
    let plain = parse_toml(&valid_manifest("notes"))
        .expect("the toml parses")
        .normalize(id);
    let settings = hardened.spec().services[0].security;
    assert_eq!(
        settings.user.map(|user| user.to_string()).as_deref(),
        Some("1000:1000")
    );
    assert!(settings.read_only_root && settings.drop_capabilities && settings.no_new_privileges);
    assert_ne!(hardened.spec_hash(), plain.spec_hash());
    parse_toml(&manifest("").replace("1000:1000", "app"))
        .expect_err("a user that is not numeric should be rejected");
    assert_errors(
        &manifest("").replace(
            "name = \"web\"",
            "name = \"web\"\nreceives_telemetry = true",
        ),
        &[(
            ApiErrorCode::TelemetryReceiverUser,
            "spec.services[0].security.user",
        )],
    );
    assert_errors(
        &format!(
            "{}[[spec.volumes]]\nname = \"scratch\"\n",
            manifest("[[spec.services.mounts]]\nvolume = \"scratch\"\ntarget = \"/tmp\"\n")
        ),
        &[(
            ApiErrorCode::ReadOnlyRootTmpMount,
            "spec.services[0].security.read_only_root",
        )],
    );
}

#[test]
fn healthcheck_rules_include_the_interval_cap_and_single_zero_error() {
    let zero_interval = valid_manifest("notes").replace(
        "image = \"ghcr.io/example/notes:1\"",
        "image = \"ghcr.io/example/notes:1\"\n\n[spec.services.healthcheck]\ntype = \"http\"\nport = 8080\ninterval_seconds = 0\ntimeout_seconds = 5",
    );
    let errors = parse_toml(&zero_interval).expect_err("the manifest is rejected");
    let interval_errors = errors
        .0
        .iter()
        .filter(|error| error.code.starts_with("healthcheck_interval"))
        .count();
    let timeout_errors = errors
        .0
        .iter()
        .filter(|error| error.code == ApiErrorCode::HealthcheckTimeoutInvalid)
        .count();
    assert_eq!(interval_errors, 1, "{errors:?}");
    assert_eq!(timeout_errors, 0, "{errors:?}");

    let huge_interval = valid_manifest("notes").replace(
        "image = \"ghcr.io/example/notes:1\"",
        "image = \"ghcr.io/example/notes:1\"\n\n[spec.services.healthcheck]\ntype = \"http\"\nport = 8080\ninterval_seconds = 3601\ntimeout_seconds = 10",
    );
    let errors = parse_toml(&huge_interval).expect_err("the manifest is rejected");
    assert!(has_code(
        &errors,
        ApiErrorCode::HealthcheckIntervalExcessive
    ));

    let timeout_above_interval = valid_manifest("notes").replace(
        "image = \"ghcr.io/example/notes:1\"",
        "image = \"ghcr.io/example/notes:1\"\n\n[spec.services.healthcheck]\ntype = \"http\"\nport = 8080\ninterval_seconds = 10\ntimeout_seconds = 11",
    );
    let errors = parse_toml(&timeout_above_interval).expect_err("the manifest is rejected");
    assert!(has_code(&errors, ApiErrorCode::HealthcheckTimeoutInvalid));

    let healthcheck = |settings: &str| {
        valid_manifest("notes").replace(
            "image = \"ghcr.io/example/notes:1\"",
            &format!(
                "image = \"ghcr.io/example/notes:1\"\n\n[spec.services.healthcheck]\ntype = \"http\"\nport = 8080\n{settings}"
            ),
        )
    };
    let errors = parse_toml(&healthcheck("start_period_seconds = 3601"))
        .expect_err("the manifest is rejected");
    assert!(has_code(
        &errors,
        ApiErrorCode::HealthcheckStartPeriodExcessive
    ));
    for retries in [0, 101] {
        let errors = parse_toml(&healthcheck(&format!("retries = {retries}")))
            .expect_err("the manifest is rejected");
        assert!(
            has_code(&errors, ApiErrorCode::HealthcheckRetriesInvalid),
            "{retries}"
        );
    }
    parse_toml(&healthcheck("start_period_seconds = 3600\nretries = 100"))
        .expect("the toml parses");
}

#[test]
fn resource_limits_validate_cpu_and_memory_bounds_at_their_fields() {
    let manifest = |resources: &str| {
        format!(
            "{}\n[spec.services.resources]\n{resources}\n[spec.services.rollout]\nmonitor_seconds = 0",
            valid_manifest("notes")
        )
    };
    assert_errors(
        &manifest("cpu_millis = 0\nmemory_bytes = 0"),
        &[
            (
                ApiErrorCode::CpuLimitInvalid,
                "spec.services[0].resources.cpu_millis",
            ),
            (
                ApiErrorCode::MemoryLimitInvalid,
                "spec.services[0].resources.memory_bytes",
            ),
            (
                ApiErrorCode::RolloutMonitorInvalid,
                "spec.services[0].rollout.monitor_seconds",
            ),
        ],
    );
    assert_errors(
        &manifest("cpu_millis = 1048577"),
        &[
            (
                ApiErrorCode::CpuLimitExcessive,
                "spec.services[0].resources.cpu_millis",
            ),
            (
                ApiErrorCode::RolloutMonitorInvalid,
                "spec.services[0].rollout.monitor_seconds",
            ),
        ],
    );
    assert_errors(
        &manifest(""),
        &[
            (
                ApiErrorCode::ResourceLimitsEmpty,
                "spec.services[0].resources",
            ),
            (
                ApiErrorCode::RolloutMonitorInvalid,
                "spec.services[0].rollout.monitor_seconds",
            ),
        ],
    );
}

/// Every per-item validator reports at its own field, in path order.
#[test]
fn validators_report_each_error_at_its_field_in_path_order() {
    let manifest = r#"
api_version = "piqueld.dev/v1alpha1"
kind = "Application"
[metadata]
name = "notes"
[[spec.volumes]]
name = "Bad"
[[spec.routes]]
hostname = "old.example.com"
redirect = { to = "ftp://example.com", status = 200 }
[[spec.secrets]]
name = "key"
generate = { type = "random", bytes = 8 }
[[spec.jobs]]
name = "migrate"
service = "api"
command = ["notes"]
run = "before-rollout"
[[spec.services]]
name = "web"
replicas = 0
command = [""]
depends_on = ["missing"]
secrets = [{ name = "key", target = "/etc/key" }]
files = [{ target = "/run/secrets/x", content = "" }]
mounts = [{ volume = "missing", target = "/data" }]
[spec.services.source]
type = "image"
image = "Nginx"
[spec.services.environment]
"9x" = "1"
[spec.services.healthcheck]
type = "http"
port = 0
interval_seconds = 0
"#;
    assert_errors(
        manifest,
        &[
            (ApiErrorCode::JobServiceMissing, "spec.jobs[0].service"),
            (
                ApiErrorCode::RouteRedirectStatusInvalid,
                "spec.routes[0].redirect.status",
            ),
            (
                ApiErrorCode::RouteRedirectInvalid,
                "spec.routes[0].redirect.to",
            ),
            (
                ApiErrorCode::SecretGeneratorInvalid,
                "spec.secrets[0].generate.bytes",
            ),
            (
                ApiErrorCode::ProcessCommandInvalid,
                "spec.services[0].command[0]",
            ),
            (
                ApiErrorCode::ServiceDependencyMissing,
                "spec.services[0].depends_on[0]",
            ),
            (
                ApiErrorCode::EnvironmentNameInvalid,
                "spec.services[0].environment.name",
            ),
            (ApiErrorCode::FileEmpty, "spec.services[0].files[0].content"),
            (
                ApiErrorCode::FileTargetInvalid,
                "spec.services[0].files[0].target",
            ),
            (
                ApiErrorCode::HealthcheckIntervalInvalid,
                "spec.services[0].healthcheck.interval_seconds",
            ),
            (
                ApiErrorCode::PortInvalid,
                "spec.services[0].healthcheck.port",
            ),
            (
                ApiErrorCode::MountVolumeMissing,
                "spec.services[0].mounts[0].volume",
            ),
            (
                ApiErrorCode::ReplicasOutOfRange,
                "spec.services[0].replicas",
            ),
            (
                ApiErrorCode::SecretTargetInvalid,
                "spec.services[0].secrets[0]",
            ),
            (ApiErrorCode::ImageInvalid, "spec.services[0].source.image"),
            (ApiErrorCode::NameInvalid, "spec.volumes[0].name"),
        ],
    );
}

/// The fixture with `settings` in its service's rollout block.
fn rollout_manifest(settings: &str) -> String {
    format!("{TOML}\n[spec.services.rollout]\n{settings}\n")
}

#[test]
fn rollout_settings_are_typed_bounded_and_backwards_compatible() {
    use piqueld_core::manifest::{RolloutOrder, ValidatedRollout as Rollout};
    let id = ApplicationId::parse("app-notes-01").expect("the application id is valid");

    let empty = parse_toml(&rollout_manifest(""))
        .expect("the toml parses")
        .normalize(id.clone());
    assert_eq!(empty.spec_hash(), GOLDEN_SPEC_HASH);
    assert!(
        !empty
            .export_toml()
            .expect("the manifest exports")
            .contains("rollout")
    );

    let explicit = parse_toml(&rollout_manifest(
        "order = \"start-first\"\nmonitor_seconds = 3600",
    ))
    .expect("the toml parses")
    .normalize(id.clone());
    assert_eq!(
        explicit.spec().services[0].rollout,
        Rollout {
            order: Some(RolloutOrder::StartFirst),
            monitor_seconds: Some(3600),
        }
    );
    assert_ne!(explicit.spec_hash(), GOLDEN_SPEC_HASH);
    let reparsed = parse_toml(&explicit.export_toml().expect("the manifest exports"))
        .expect("the toml parses")
        .normalize(id);
    assert_eq!(explicit, reparsed);

    for monitor in [0, Rollout::MAX_MONITOR_SECONDS + 1] {
        let errors = parse_toml(&rollout_manifest(&format!("monitor_seconds = {monitor}")))
            .expect_err("the manifest is rejected")
            .0;
        assert_eq!(
            errors
                .iter()
                .map(|error| (
                    ApiErrorCode::parse(&error.code).expect("the api error code is valid"),
                    error.path.as_str()
                ))
                .collect::<Vec<_>>(),
            [(
                ApiErrorCode::RolloutMonitorInvalid,
                "spec.services[0].rollout.monitor_seconds"
            )]
        );
    }
    let unknown =
        parse_toml(&rollout_manifest("order = \"rolling\"")).expect_err("the manifest is rejected");
    assert_eq!(unknown.0[0].code, ApiErrorCode::ManifestDecodeFailed);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn parsing_arbitrary_text_never_panics(input in "\\PC*") {
        drop(parse_toml(&input));
        drop(parse_json(&input));
    }
}

#[test]
fn normalized_deserialization_revalidates_and_canonicalizes_configuration() {
    let original = parse_toml(&valid_manifest("notes"))
        .expect("the toml parses")
        .normalize(ApplicationId::parse("app-domain-01").expect("the application id is valid"));
    let mut wire = serde_json::to_value(&original).expect("the value serializes");
    let mut later = wire["spec"]["services"][0].clone();
    later["name"] = "z-last".into();
    let mut earlier = later.clone();
    earlier["name"] = "a-first".into();
    wire["spec"]["services"] = serde_json::json!([later, earlier]);
    let decoded: NormalizedApplication =
        serde_json::from_value(wire.clone()).expect("the input deserializes");
    assert_eq!(decoded.spec().services[0].name.as_str(), "a-first");
    assert_eq!(decoded.spec().services[1].name.as_str(), "z-last");
    assert_eq!(decoded.id(), original.id());
    let expected = decoded
        .to_manifest()
        .validate()
        .expect("the manifest validates")
        .normalize(original.id().clone());
    assert_eq!(decoded.spec_hash(), expected.spec_hash());

    for pointer in ["/metadata/name", "/spec/services/0/name"] {
        let mut malformed = wire.clone();
        *malformed.pointer_mut(pointer).expect("the pointer exists") = "INVALID".into();
        serde_json::from_value::<NormalizedApplication>(malformed)
            .expect_err("`serde_json::from_value` should be rejected");
    }
    wire["spec"]["services"][0]["mounts"] = serde_json::json!([
        {"volume": "undeclared", "target": "/data", "read_only": false}
    ]);
    let error = serde_json::from_value::<NormalizedApplication>(wire)
        .expect_err("the normalized application is rejected");
    assert!(error.to_string().contains("mount"), "{error}");
}

proptest! {
    #[test]
    fn image_parser_terminates_for_arbitrary_repository_contents(input in "\\PC{0,128}") {
        drop(piqueld_core::ImageReference::parse(format!("a{input}a")));
    }
}

/// The schema rejects what serde rejects: unknown fields of tagged variants
/// and integers beyond their Rust type.
#[test]
fn manifest_json_schema_matches_serde_strictness() {
    use piqueld_core::manifest::{Build, HealthCheck, SecretGenerator, Source};
    use piqueld_core::sync::RepositorySync;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    /// Whether serde decodes a value as one type.
    type Decodes = fn(&Value) -> bool;

    fn decodes<T: DeserializeOwned>(value: &Value) -> bool {
        serde_json::from_value::<T>(value.clone()).is_ok()
    }
    let schema = piqueld_core::manifest::ApplicationManifest::json_schema();
    let definitions = &schema["definitions"];
    let cases: [(&str, &str, Value, Decodes); 7] = [
        (
            "RepositorySync",
            "mode",
            json!({"mode": "off", "extra": 300}),
            decodes::<RepositorySync>,
        ),
        (
            "RepositorySync",
            "mode",
            json!({"mode": "webhook", "extra": 300}),
            decodes::<RepositorySync>,
        ),
        (
            "RepositorySync",
            "mode",
            json!({"mode": "poll", "extra": 300}),
            decodes::<RepositorySync>,
        ),
        (
            "Source",
            "type",
            json!({"type": "image", "image": "nginx:1", "extra": 1}),
            decodes::<Source>,
        ),
        (
            "Build",
            "type",
            json!({"type": "docker", "dockerfile": "Dockerfile", "extra": 1}),
            decodes::<Build>,
        ),
        (
            "HealthCheck",
            "type",
            json!({"type": "command", "command": ["true"], "extra": 1}),
            decodes::<HealthCheck>,
        ),
        (
            "SecretGenerator",
            "type",
            json!({"type": "rsa", "bits": 3072, "extra": 1}),
            decodes::<SecretGenerator>,
        ),
    ];
    for (name, tag, value, decodes) in cases {
        let variant = definitions[name]["oneOf"]
            .as_array()
            .expect("the value is an array")
            .iter()
            .find(|variant| variant["properties"][tag]["enum"][0] == value[tag])
            .expect("the item is found");
        let admitted = variant["additionalProperties"] != false;
        assert_eq!(admitted, decodes(&value), "{value}");
    }
    assert_eq!(definitions["Typed_u16"]["oneOf"][0]["maximum"], 65_535);
    assert_eq!(definitions["Typed_u32"]["oneOf"][0]["maximum"], u32::MAX);
    assert_eq!(definitions["Typed_u64"]["oneOf"][0]["maximum"], u64::MAX);
    assert_eq!(
        definitions["Job"]["properties"]["timeout_seconds"]["maximum"],
        u32::MAX
    );
    assert_eq!(
        definitions["SecretGenerator"]["oneOf"][0]["properties"]["bytes"]["maximum"],
        65_535
    );
}

#[test]
fn manifest_json_schema_is_self_contained() {
    fn references(value: &serde_json::Value, found: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(object) => {
                if let Some(reference) = object.get("$ref").and_then(|r| r.as_str()) {
                    found.push(reference.to_owned());
                }
                for value in object.values() {
                    references(value, found);
                }
            }
            serde_json::Value::Array(values) => {
                for value in values {
                    references(value, found);
                }
            }
            _ => {}
        }
    }

    let schema = piqueld_core::manifest::ApplicationManifest::json_schema();
    let mut found = Vec::new();
    references(&schema, &mut found);
    assert_ne!(found, [] as [String; 0]);
    for reference in found {
        let name = reference
            .strip_prefix("#/definitions/")
            .unwrap_or_else(|| panic!("{reference} must point into the schema's definitions"));
        assert!(
            schema["definitions"].get(name).is_some(),
            "{reference} has no definition"
        );
    }
}

#[test]
fn generated_secrets_default_round_trip_and_validate() {
    use piqueld_core::manifest::{SecretEncoding, SecretGenerator};
    let declared = |secrets: &str| format!("{}{secrets}", valid_manifest("notes"));
    let app = parse_toml(&declared(
        r#"
[[spec.secrets]]
name = "signing-key"
generate = { type = "rsa", bits = 3072 }
[[spec.secrets]]
name = "database-password"
generate = { type = "random", bytes = 32 }
"#,
    ))
    .expect("the toml parses")
    .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"));
    let secrets = &app.spec().secrets;
    assert_eq!(secrets[0].name, "database-password");
    assert_eq!(
        secrets[0].generate,
        SecretGenerator::Random {
            bytes: 32,
            encoding: SecretEncoding::Hex
        }
    );
    let reparsed = parse_toml(&app.export_toml().expect("the manifest exports"))
        .expect("the toml parses")
        .normalize(app.id().clone());
    assert_eq!(app, reparsed);

    let error = parse_toml(&declared(
        r#"
[[spec.secrets]]
name = "key"
generate = { type = "rsa", bits = 1024 }
[[spec.secrets]]
name = "key"
generate = { type = "random", bytes = 8, encoding = "base64url" }
"#,
    ))
    .expect_err("the manifest is rejected");
    let found = error
        .0
        .iter()
        .map(|error| (error.code.as_str(), error.path.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            ("secret_generator_invalid", "spec.secrets[0].generate.bits"),
            ("secret_generator_invalid", "spec.secrets[1].generate.bytes"),
            ("secret_name_duplicate", "spec.secrets[1].name"),
        ]
    );
}

#[test]
fn jobs_keep_declared_order_and_reference_declared_services() {
    let jobs = r#"
[[spec.jobs]]
name = "migrate"
service = "web"
command = ["notes", "migrate"]
run = "before-rollout"
[[spec.jobs]]
name = "seed"
service = "web"
command = ["notes", "seed"]
run = "before-rollout"
timeout_seconds = 60
"#;
    let app = parse_toml(&(valid_manifest("notes") + jobs))
        .expect("the toml parses")
        .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"));
    let names = app
        .spec()
        .jobs
        .iter()
        .map(|job| (job.name.as_str(), job.timeout_seconds))
        .collect::<Vec<_>>();
    assert_eq!(names, [("migrate", 300), ("seed", 60)]);
    let reparsed = parse_toml(&app.export_toml().expect("the manifest exports"))
        .expect("the toml parses")
        .normalize(app.id().clone());
    assert_eq!(reparsed, app);
    let without_jobs = parse_toml(&valid_manifest("notes"))
        .expect("the toml parses")
        .normalize(app.id().clone());
    assert_ne!(app.spec_hash(), without_jobs.spec_hash());

    let invalid = r#"
[[spec.jobs]]
name = "migrate"
service = "api"
command = [""]
run = "before-rollout"
timeout_seconds = 0
[[spec.jobs]]
name = "migrate"
service = "web"
command = ["notes"]
run = "before-rollout"
"#;
    let error =
        parse_toml(&(valid_manifest("notes") + invalid)).expect_err("the manifest is rejected");
    let found = error
        .0
        .iter()
        .map(|error| {
            (
                ApiErrorCode::parse(&error.code).expect("the api error code is valid"),
                error.path.as_str(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            (ApiErrorCode::ProcessCommandInvalid, "spec.jobs[0].command"),
            (ApiErrorCode::JobServiceMissing, "spec.jobs[0].service"),
            (
                ApiErrorCode::JobTimeoutInvalid,
                "spec.jobs[0].timeout_seconds"
            ),
            (ApiErrorCode::JobNameDuplicate, "spec.jobs[1].name"),
        ]
    );
}

#[test]
fn jobs_add_environment_and_secrets_their_service_does_not_set() {
    let job = r#"
[spec.services.environment]
RUST_LOG = "info"
[[spec.services.secrets]]
name = "app-key"
target = "/run/secrets/app-key"
[[spec.jobs]]
name = "migrate"
service = "web"
command = ["notes", "migrate"]
run = "before-rollout"
[spec.jobs.environment]
OWNER_PASSWORD_FILE = "/run/secrets/owner"
[[spec.jobs.secrets]]
name = "owner-password"
target = "/run/secrets/owner"
"#;
    let app = parse_toml(&(valid_manifest("notes") + job))
        .expect("the toml parses")
        .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"));
    assert_eq!(
        app.spec().mounted_secret_names(),
        ["app-key", "owner-password"].into()
    );
    let reparsed = parse_toml(&app.export_toml().expect("the manifest exports"))
        .expect("the toml parses")
        .normalize(app.id().clone());
    assert_eq!(reparsed, app);

    let mut conflicting = app.to_manifest();
    let job = &mut conflicting.spec.jobs[0];
    job.environment.insert("RUST_LOG".into(), "debug".into());
    job.secrets.push(piqueld_core::manifest::SecretMount {
        name: "other".into(),
        target: "/run/secrets/app-key".into(),
    });
    let found = conflicting
        .validate()
        .expect_err("the manifest is rejected")
        .0
        .into_iter()
        .map(|error| (error.code, error.path))
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            (
                ApiErrorCode::JobSettingConflict.into(),
                "spec.jobs[0].environment.name".to_owned()
            ),
            (
                ApiErrorCode::JobSettingConflict.into(),
                "spec.jobs[0].secrets[1].target".to_owned()
            ),
        ]
    );
}

#[test]
fn dependency_jobs_must_precede_jobs_that_start_their_services() {
    let mut manifest = parse_toml(&format!(
        "{}\n[[spec.services]]\nname = \"db\"\ndepends_on = [\"storage\"]\n\
         [spec.services.source]\ntype = \"image\"\nimage = \"postgres:17\"\n\
         [[spec.services]]\nname = \"storage\"\n[spec.services.source]\n\
         type = \"image\"\nimage = \"storage:1\"\n",
        valid_manifest("notes")
    ))
    .expect("the toml parses")
    .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"))
    .to_manifest();
    manifest
        .spec
        .services
        .iter_mut()
        .find(|service| service.name == "web")
        .expect("the item is found")
        .depends_on = vec!["db".into()];
    manifest.spec.jobs = ["storage", "db", "web"]
        .into_iter()
        .map(|service| piqueld_core::manifest::Job {
            name: format!("initialize-{service}"),
            service: service.into(),
            command: vec!["initialize".into()],
            environment: std::collections::BTreeMap::new(),
            secrets: Vec::new(),
            run: piqueld_core::manifest::JobRun::BeforeRollout,
            timeout_seconds: 300,
            volume_access: piqueld_core::manifest::JobVolumeAccess::ReadOnly,
            stop_service: false,
        })
        .collect();
    manifest.clone().validate().expect("the manifest validates");
    for dependency in [0, 1] {
        let mut invalid = manifest.clone();
        invalid.spec.jobs.swap(dependency, 2);
        let errors = invalid.validate().expect_err("the manifest is rejected");
        assert!(errors.0.iter().any(
            |error| error.code == ApiErrorCode::JobDependencyOrderInvalid
                && error.path == format!("spec.jobs[{dependency}].service")
        ));
    }
}

#[test]
fn exclusive_jobs_need_a_writable_volume_their_dependencies_do_not_mount() {
    let manifest = parse_toml(&format!(
        "{}\n[[spec.services]]\nname = \"db\"\n[spec.services.source]\n\
         type = \"image\"\nimage = \"postgres:17\"\n\
         [[spec.volumes]]\nname = \"data\"\n\
         [[spec.jobs]]\nname = \"migrate\"\nservice = \"web\"\n\
         command = [\"notes\", \"migrate\"]\nrun = \"before-rollout\"\n",
        valid_manifest("notes")
    ))
    .expect("the toml parses")
    .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"))
    .to_manifest();
    let mount = |read_only| piqueld_core::manifest::Mount {
        volume: "data".into(),
        target: "/data".into(),
        read_only,
    };
    for (web, db, errors) in [
        (Some(false), None, 0),
        (Some(true), None, 1),
        (None, None, 1),
        (Some(false), Some(true), 1),
    ] {
        let mut input = manifest.clone();
        input.spec.jobs[0].volume_access = piqueld_core::manifest::JobVolumeAccess::Exclusive;
        for service in &mut input.spec.services {
            let (mounted, depends_on) = if service.name == "web" {
                (web, vec!["db".into()])
            } else {
                (db, Vec::new())
            };
            service.mounts = mounted.map(mount).into_iter().collect();
            service.depends_on = depends_on;
        }
        let found = input
            .validate()
            .err()
            .map_or_default(|errors| errors.0)
            .into_iter()
            .map(|error| (error.code, error.path))
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            vec![
                (
                    ApiErrorCode::JobVolumeAccessInvalid.into(),
                    "spec.jobs[0].volume_access".to_owned()
                );
                errors
            ]
        );
    }
}

#[test]
fn links_validate_both_sides_and_round_trip() {
    let links = r#"
[[spec.exports]]
service = "web"
applications = ["billing", "auth"]
previews = true
[[spec.imports]]
application = "auth"
service = "api"
environment = "staging"
[[spec.imports]]
application = "auth"
service = "events"
"#;
    let app = parse_toml(&format!("{}{links}", valid_manifest("notes")))
        .expect("the toml parses")
        .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"));
    assert_eq!(app.spec().exports[0].service.as_str(), "web");
    assert_eq!(app.spec().exports[0].applications.len(), 2);
    assert_eq!(app.spec().imports[0].alias(), "api.auth");
    assert_eq!(
        app.spec().imports[0]
            .environment
            .as_ref()
            .map(piqueld_core::EnvironmentName::as_str),
        Some("staging")
    );
    let reparsed = parse_toml(&app.export_toml().expect("the manifest exports"))
        .expect("the toml parses")
        .normalize(app.id().clone());
    assert_eq!(reparsed, app);

    let invalid = r#"
[[spec.exports]]
service = "missing"
applications = []
[[spec.exports]]
service = "web"
applications = ["notes", "auth", "auth"]
[[spec.imports]]
application = "notes"
service = "web"
[[spec.imports]]
application = "auth"
service = "api"
environment = "Staging"
[[spec.imports]]
application = "auth"
service = "api"
"#;
    let errors = parse_toml(&format!("{}{invalid}", valid_manifest("notes")))
        .expect_err("the manifest is rejected")
        .0
        .into_iter()
        .map(|error| (error.code, error.path))
        .collect::<Vec<_>>();
    let expected = [
        (
            ApiErrorCode::ExportServiceMissing,
            "spec.exports[0].service",
        ),
        (
            ApiErrorCode::ExportApplicationsEmpty,
            "spec.exports[0].applications",
        ),
        (
            ApiErrorCode::ExportDuplicate,
            "spec.exports[1].applications[2]",
        ),
        (ApiErrorCode::NameInvalid, "spec.imports[1].environment"),
        (ApiErrorCode::ImportDuplicate, "spec.imports[2].service"),
    ];
    for (code, path) in expected {
        assert!(
            errors.contains(&(code.into(), path.to_owned())),
            "missing {code} at {path} in {errors:?}"
        );
    }
    assert_eq!(errors.len(), expected.len(), "{errors:?}");
}

#[test]
fn tcp_ports_require_exact_private_routes() {
    let parse = |hostname: &str, visibility: &str, tcp: &str| {
        parse_toml(&format!(
            "{TOML}\n[[spec.routes]]\nhostname='{hostname}'\nvisibility='{visibility}'\nservice='web'\nport=3000\ntcp_ports=[{tcp}]"
        ))
    };
    let host = "notes.tail1234.ts.net";
    let tcp = parse_toml(&format!(
        "{TOML}\n[[spec.routes]]\nhostname='{host}'\nservice='web'\ntcp_ports=[993]"
    ))
    .expect("no HTTP backend");
    let snapshot = tcp.normalize(normalized().id().clone());
    let restored: NormalizedApplication =
        serde_json::from_str(&snapshot.canonical_json().expect("serialize TCP-only route"))
            .expect("read TCP-only deployment");
    assert_eq!(snapshot, restored);
    assert!(!restored.spec().routes[0].target.serves_http());
    let manifest = parse(host, "private", "587,993").expect("private service");
    assert_eq!(manifest.spec().routes[0].tcp_ports.len(), 2);
    parse("notes.example.com", "public", "587").expect_err("public route");
    parse("notes.example.com", "private", "587").expect("private domain");
    parse("*.example.com", "private", "587").expect_err("wildcard");
    parse("pqd-vip-one.tail1234.ts.net", "private", "587").expect_err("reserved");
    parse(host, "private", "587,{port=587,target=1993}").expect_err("duplicate listener");
    for invalid in ["0", "80", "443", "65536"] {
        assert!(parse(host, "private", invalid).is_err(), "{invalid}");
    }
}
