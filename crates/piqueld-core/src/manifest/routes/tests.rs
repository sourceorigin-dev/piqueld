use super::{Hostname, RouteTarget, ValidatedRoute};
use crate::{
    ApiErrorCode, ApplicationId, EnvironmentId, InstanceId, ResolutionSet, ResolvedSource,
    ServiceName, api::RouteStatus, parse_toml,
};

fn manifest(routes: &str) -> String {
    format!(
        "api_version='piqueld.dev/v1alpha1'\nkind='Application'\n[metadata]\nname='notes'\n[[spec.services]]\nname='web'\n[spec.services.source]\ntype='image'\nimage='nginx:alpine'\n{routes}"
    )
}

#[test]
fn exact_hosts_are_canonical_and_invalid_routes_are_rejected() {
    let route = "[[spec.routes]]\nhostname='NOTES.Example.COM.'\nservice='web'\nport=3000";
    let app = parse_toml(&manifest(route))
        .expect("the toml parses")
        .normalize(ApplicationId::parse("test-app").expect("the application id is valid"));
    assert_eq!(app.spec().routes[0].hostname.as_str(), "notes.example.com");
    assert_eq!(
        parse_toml(&app.export_toml().expect("the manifest exports"))
            .expect("the toml parses")
            .normalize(app.id().clone()),
        app
    );
    for host in [
        "*.com",
        "a.*.example.com",
        "*.*.example.com",
        "*example.com",
        "*",
        "https://example.com",
        "example.com/path",
        "example.com:443",
        "localhost",
        "127.0.0.1",
        "[::1]",
        "a..com",
        "foo.local",
        "é.example.com",
    ] {
        assert!(
            parse_toml(&manifest(&route.replace("NOTES.Example.COM.", host))).is_err(),
            "{host}"
        );
    }
    parse_toml(&manifest(&route.replace("port=3000", "port=0")))
        .expect_err("`parse_toml` should be rejected");
    parse_toml(&manifest(
        &route.replace("service='web'", "service='database'"),
    ))
    .expect_err("`parse_toml` should reject a route to an unknown service");
    parse_toml(&manifest(&format!("{route}\n{route}")))
        .expect_err("`parse_toml` should be rejected");
    let without = parse_toml(&manifest(""))
        .expect("the toml parses")
        .normalize(app.id().clone());
    assert_ne!(app.spec_hash(), without.spec_hash());
}

#[test]
fn wildcards_match_one_label_below_their_parent() {
    let route = "[[spec.routes]]\nhostname='*.Tenants.Example.COM.'\nservice='web'\nport=3000";
    let app = parse_toml(&manifest(route))
        .expect("the toml parses")
        .normalize(ApplicationId::parse("test-app").expect("the application id is valid"));
    let hostname = &app.spec().routes[0].hostname;
    assert_eq!(hostname.as_str(), "*.tenants.example.com");
    assert_eq!(hostname.domain().as_str(), "tenants.example.com");
    let host = |name: &str| Hostname::parse(name).expect("the hostname is valid");
    assert!(hostname.matches(&host("alice.tenants.example.com")));
    assert!(!hostname.matches(&host("a.alice.tenants.example.com")));
    assert!(!hostname.matches(&host("tenants.example.com")));
    assert!(hostname.is_within(&host("example.com")));
    assert!(!hostname.is_within(&host("alice.tenants.example.com")));
    assert_eq!(
        parse_toml(&app.export_toml().expect("the manifest exports"))
            .expect("the toml parses")
            .normalize(app.id().clone()),
        app
    );
    Hostname::parse("*.example.com").expect_err("`Hostname::parse` should be rejected");
    let claimed = [host("a.tenants.example.com")];
    assert_eq!(
        hostname.served(&claimed),
        Some(host("b.tenants.example.com"))
    );
    let longest = format!("*.{}.com", vec!["a".repeat(61); 4].join("."));
    assert_eq!(longest.len(), 253);
    assert!(
        super::RouteHostname::parse(longest)
            .expect("the route hostname is valid")
            .served(&[])
            .is_some()
    );

    let redirect = |to: &str, exact: &str| {
        parse_toml(&manifest(&format!(
            "[[spec.routes]]\nhostname='*.example.com'\nredirect={{to='{to}'}}\n{exact}"
        )))
    };
    let www = "[[spec.routes]]\nhostname='www.example.com'\nservice='web'\nport=3000";
    redirect("https://www.example.com", www).expect("`redirect` should succeed");
    redirect("https://example.com", "").expect("`redirect` should succeed");
    let errors = redirect("https://www.example.com", "").expect_err("the redirect is rejected");
    assert!(
        errors
            .0
            .iter()
            .any(|e| e.code == ApiErrorCode::RouteRedirectLoop),
        "{errors:?}"
    );
}

#[test]
fn redirects_are_validated_and_keep_the_flat_wire_shape() {
    let redirect = |fields: &str| {
        parse_toml(&manifest(&format!(
            "[[spec.routes]]\nhostname='www.example.com'\n{fields}"
        )))
    };
    let app = redirect("redirect={to='https://example.com/'}")
        .expect("the redirect is valid")
        .normalize(ApplicationId::parse("test-app").expect("the application id is valid"));
    let route = &app.spec().routes[0];
    assert_eq!(
        serde_json::to_value(route).expect("the value serializes"),
        serde_json::json!({"hostname":"www.example.com","visibility":"private","redirect":{"to":"https://example.com/","status":308,"preserve_path":true}})
    );
    let RouteTarget::Redirect { redirect: target } = &route.target else {
        panic!("redirect route")
    };
    assert_eq!(target.location(), "https://example.com{http.request.uri}");
    assert_eq!(
        parse_toml(&app.export_toml().expect("the manifest exports"))
            .expect("the toml parses")
            .normalize(app.id().clone()),
        app
    );
    let fixed =
        redirect("redirect={to='http://example.com:8080/a',status=302,preserve_path=false}")
            .expect("the redirect is valid")
            .normalize(app.id().clone());
    let RouteTarget::Redirect { redirect: fixed } = &fixed.spec().routes[0].target else {
        panic!("redirect route")
    };
    assert_eq!(fixed.location(), "http://example.com:8080/a");

    for (fields, code) in [
        (
            "service='web'\nport=80\nredirect={to='https://example.com'}",
            ApiErrorCode::RouteTargetInvalid,
        ),
        ("", ApiErrorCode::RouteTargetInvalid),
        ("service='web'", ApiErrorCode::RouteTargetInvalid),
        (
            "redirect={to='https://example.com',status=200}",
            ApiErrorCode::RouteRedirectStatusInvalid,
        ),
        (
            "redirect={to='https://www.example.com/'}",
            ApiErrorCode::RouteRedirectLoop,
        ),
        (
            "redirect={to='ftp://example.com'}",
            ApiErrorCode::RouteRedirectInvalid,
        ),
        (
            "redirect={to='https://example.com/?q=1'}",
            ApiErrorCode::RouteRedirectInvalid,
        ),
        (
            "redirect={to='https://example.com/{http.request.host}'}",
            ApiErrorCode::RouteRedirectInvalid,
        ),
        (
            "redirect={to='https://user@example.com'}",
            ApiErrorCode::RouteRedirectInvalid,
        ),
        (
            "redirect={to='https://example.com:0'}",
            ApiErrorCode::RouteRedirectInvalid,
        ),
        (
            "redirect={to='https://Example.com'}",
            ApiErrorCode::RouteRedirectInvalid,
        ),
    ] {
        let errors = redirect(fields).expect_err("the redirect is rejected");
        assert!(
            errors.0.iter().any(|e| e.code == code),
            "{fields}: {errors:?}"
        );
    }
}

#[test]
fn decoding_keeps_stored_routes_and_rejects_mixed_targets() {
    let stored: ValidatedRoute = serde_json::from_value(
        serde_json::json!({"hostname":"a.example.com","service":"web","port":80}),
    )
    .expect("the input deserializes");
    assert_eq!(stored.target.to_string(), "web:80");
    let redirect_json =
        serde_json::json!({"to":"https://example.com/","status":308,"preserve_path":true});
    for target in [
        serde_json::json!({"service":"web","port":80,"redirect":redirect_json}),
        serde_json::json!({"service":"web"}),
        serde_json::json!({}),
    ] {
        let mut route = serde_json::json!({"hostname":"a.example.com"});
        route
            .as_object_mut()
            .expect("the value is an object")
            .extend(target.as_object().expect("the value is an object").clone());
        assert!(
            serde_json::from_value::<ValidatedRoute>(route.clone()).is_err(),
            "{route}"
        );
        route["environment_id"] = "test-app".into();
        route["visibility"] = "private".into();
        route["dns"] = serde_json::json!({"type":"server_addresses"});
        route["state"] = "ready".into();
        route["message"] = "".into();
        assert!(
            serde_json::from_value::<RouteStatus>(route.clone()).is_err(),
            "{route}"
        );
    }
}

#[test]
fn redirect_only_applications_have_no_ingress_network() {
    let app = parse_toml("api_version='piqueld.dev/v1alpha1'\nkind='Application'\n[metadata]\nname='old'\n[[spec.routes]]\nhostname='old.example.com'\nredirect={to='https://new.example.com'}")
        .expect("the toml parses")
        .normalize(ApplicationId::parse("test-app").expect("the application id is valid"));
    let target = app
        .compile_application(
            &EnvironmentId::parse("test-app").expect("the environment id is valid"),
            InstanceId::parse("test-instance").expect("the instance id is valid"),
            &ResolutionSet::default(),
        )
        .expect("the application compiles")
        .with_ingress(true);
    assert_eq!(target.networks, []);
    assert_eq!(target.routes, app.spec().routes);
}

#[test]
fn only_exposed_services_join_ingress_and_disabling_preserves_route_intent() {
    let routes = "[[spec.routes]]\nhostname='notes.example.com'\nservice='web'\nport=3000\n[[spec.services]]\nname='db'\n[spec.services.source]\ntype='image'\nimage='nginx:alpine'";
    let app = parse_toml(&manifest(routes))
        .expect("the toml parses")
        .normalize(ApplicationId::parse("test-app").expect("the application id is valid"));
    let sources = ["web", "db"]
        .into_iter()
        .map(|name| {
            (
                ServiceName::parse(name).expect("the service name is valid"),
                ResolvedSource::parse_image(
                    "nginx:alpine",
                    format!("nginx@sha256:{}", "a".repeat(64)),
                )
                .expect("the image parses"),
            )
        })
        .collect();
    let target = app
        .compile_application(
            &EnvironmentId::parse("test-app").expect("the environment id is valid"),
            InstanceId::parse("test-instance").expect("the instance id is valid"),
            &ResolutionSet {
                sources,
                ..ResolutionSet::default()
            },
        )
        .expect("the application compiles");
    let enabled = target.clone().with_ingress(true);
    assert_eq!(enabled.networks.len(), 2);
    assert!(
        enabled
            .networks
            .iter()
            .all(crate::DesiredNetwork::has_valid_identity)
    );
    assert_eq!(
        enabled
            .services
            .iter()
            .find(|s| s.logical_name.as_str() == "web")
            .expect("the item is found")
            .networks
            .len(),
        2
    );
    assert_eq!(
        enabled
            .services
            .iter()
            .find(|s| s.logical_name.as_str() == "db")
            .expect("the item is found")
            .networks
            .len(),
        1
    );
    assert_eq!(enabled.clone().with_ingress(true), enabled);
    assert_eq!(enabled.with_ingress(false), target);
}

#[test]
fn legacy_public_tailnet_routes_can_be_read_for_repair() {
    let app = parse_toml(&manifest(
        "[[spec.routes]]\nhostname='notes.example.com'\nvisibility='public'\nservice='web'\nport=3000",
    ))
    .expect("public domain")
    .normalize(ApplicationId::parse("test-app").expect("application id"));
    let mut stored = serde_json::to_value(app).expect("stored application");
    stored["spec"]["routes"][0]["hostname"] = "notes.tail1234.ts.net".into();
    let template: crate::manifest::ApplicationTemplate =
        serde_json::from_value(stored.clone()).expect("read the saved template");
    let release: crate::manifest::NormalizedApplication =
        serde_json::from_value(stored).expect("read the deployed release");
    assert_eq!(
        release.spec().routes[0].visibility,
        super::Visibility::Public
    );
    let errors = template
        .to_manifest()
        .validate_template()
        .expect_err("the public route cannot be resubmitted");
    assert_eq!(errors.0[0].code, ApiErrorCode::RouteVisibilityInvalid);
}

#[test]
fn ts_net_hostnames_are_private_tailscale_services() {
    let route = |hostname: &str, visibility: &str| {
        parse_toml(&manifest(&format!(
            "[[spec.routes]]\nhostname='{hostname}'\nservice='web'\nport=3000\n{visibility}"
        )))
    };
    let hostname =
        super::RouteHostname::parse("notes.tail1234.ts.net").expect("the route hostname is valid");
    let service = hostname
        .tailnet_service()
        .expect("the hostname names a Tailscale Service");
    assert_eq!(
        (service.to_string(), service.tailnet().as_str()),
        ("svc:notes".to_owned(), "tail1234.ts.net")
    );
    route("notes.tail1234.ts.net", "").expect("a private Tailscale Service route is valid");
    for (hostname, visibility, code) in [
        (
            "notes.tail1234.ts.net",
            "visibility='public'",
            ApiErrorCode::RouteVisibilityInvalid,
        ),
        (
            "a.notes.tail1234.ts.net",
            "",
            ApiErrorCode::RouteHostnameInvalid,
        ),
        ("*.tail1234.ts.net", "", ApiErrorCode::RouteHostnameInvalid),
        ("tail1234.ts.net", "", ApiErrorCode::RouteHostnameInvalid),
    ] {
        let errors = route(hostname, visibility).expect_err("the route is rejected");
        assert!(
            errors.0.iter().any(|e| e.code == code),
            "{hostname}: {errors:?}"
        );
    }
    assert!(
        super::RouteHostname::parse("notes.example.com")
            .expect("the route hostname is valid")
            .tailnet_service()
            .is_none()
    );
    assert_eq!(
        Hostname::split_tailnet_route("notes.tail1234.ts.net")
            .map(|(service, domain)| (service, domain.to_string())),
        Some(("notes", "tail1234.ts.net".to_owned()))
    );
    assert_eq!(
        Hostname::split_tailnet_route("notes-${{ env.slug }}.tail1234.ts.net")
            .map(|(service, domain)| (service, domain.to_string())),
        Some(("notes-${{ env.slug }}", "tail1234.ts.net".to_owned()))
    );
    for non_tailnet_service in [
        "notes.example.com",
        "*.tail1234.ts.net",
        "a.b.tail1234.ts.net",
        "tail1234.ts.net",
    ] {
        assert_eq!(
            Hostname::split_tailnet_route(non_tailnet_service),
            None,
            "{non_tailnet_service}"
        );
    }
}
