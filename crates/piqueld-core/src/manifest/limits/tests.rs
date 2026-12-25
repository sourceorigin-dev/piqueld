use super::*;
use crate::{
    ApplicationId, ApplicationName, EnvironmentKind, GitBranch, Preview, PreviewSlug, parse_toml,
};

/// `web` asks for 3 replicas and sets no limits; `db` sets only its CPU.
fn application() -> NormalizedApplication {
    parse_toml(
        r#"api_version = "piqueld.dev/v1alpha1"
kind = "Application"
[metadata]
name = "notes"
[[spec.services]]
name = "web"
replicas = 3
[spec.services.source]
type = "image"
image = "nginx:alpine"
[[spec.services]]
name = "db"
[spec.services.source]
type = "image"
image = "postgres:17"
[spec.services.resources]
cpu_millis = 2000
"#,
    )
    .expect("the toml parses")
    .normalize(ApplicationId::parse("app-notes-01").expect("the application id is valid"))
}

fn preview() -> EnvironmentKind {
    let (name, branch) = (
        ApplicationName::parse("notes").expect("the application name is valid"),
        GitBranch::parse("feat/login").expect("the git branch is valid"),
    );
    EnvironmentKind::Preview(Box::new(Preview {
        slug: PreviewSlug::derive(&name, &branch, None),
        branch,
        slot: None,
    }))
}

#[test]
fn previews_get_default_limits_and_capped_replicas_with_warnings_and_environments_never() {
    let limits = PreviewLimits::default();
    let mut environment = application();
    assert_eq!(
        EnvironmentKind::Environment.bound(&mut environment, &limits),
        []
    );
    assert_eq!(environment, application());

    let mut bounded = application();
    let warnings = preview().bound(&mut bounded, &limits);
    let services = bounded
        .spec()
        .services
        .iter()
        .map(|service| (service.name.as_str(), service.replicas, &service.resources))
        .collect::<Vec<_>>();
    let limited = |cpu_millis| {
        Some(ValidatedResourceLimits {
            cpu_millis: Some(cpu_millis),
            memory_bytes: Some(limits.default_memory_bytes),
        })
    };
    assert_eq!(
        services,
        [("db", 1, &limited(2000)), ("web", 1, &limited(500))]
    );
    assert_eq!(
        warnings
            .iter()
            .map(|warning| (warning.resource.as_str(), warning.code.as_str()))
            .collect::<Vec<_>>(),
        [
            ("db", ApiErrorCode::PreviewLimitsDefaulted.as_str()),
            ("web", ApiErrorCode::PreviewLimitsDefaulted.as_str()),
            ("web", ApiErrorCode::PreviewReplicasCapped.as_str()),
        ]
    );
    assert_eq!(
        warnings[2].message,
        "web asks for 3 replicas; previews run at most 1 (previews.max_replicas)"
    );
}

#[test]
fn preview_tcp_needs_permission_and_its_own_name() {
    let kind = preview();
    let EnvironmentKind::Preview(ref preview) = kind else {
        panic!("preview")
    };
    let slug = &preview.slug;
    let app = parse_toml(&format!(
        "api_version='piqueld.dev/v1alpha1'
kind='Application'
[metadata]
name='notes'
[[spec.services]]
name='web'
[spec.services.source]
type='image'
image='nginx:alpine'
[[spec.routes]]
hostname='{slug}.tail1234.ts.net'
service='web'
tcp_ports=[993]
[[spec.routes]]
hostname='shared.tail1234.ts.net'
service='web'
port=8080
tcp_ports=[587]
"
    ))
    .expect("manifest")
    .normalize(ApplicationId::parse("app-notes-01").expect("application"));
    let mut disabled = app.clone();
    let mut limits = PreviewLimits::default();
    let _warnings = kind.bound(&mut disabled, &limits);
    assert_eq!(disabled.spec().routes.len(), 1);
    assert!(disabled.spec().routes[0].tcp_ports.is_empty());
    let mut enabled = app;
    limits.private_tcp = true;
    let _warnings = kind.bound(&mut enabled, &limits);
    assert_eq!(enabled.spec().routes.len(), 2);
    for route in &enabled.spec().routes {
        assert_eq!(
            !route.tcp_ports.is_empty(),
            route.hostname.as_str().starts_with(slug.as_str())
        );
    }
}
