use super::*;

#[test]
fn rendering_selects_each_environments_values_and_never_reevaluates_text() {
    let template = template(VARIABLES);
    let exported = parse_template_toml(&template.export_toml().expect("the manifest exports"))
        .expect("the template toml parses")
        .normalize(template.id().clone());
    assert_eq!(exported, template);
    let staging = render(&template, "staging").expect("the template renders");
    let service = &staging.application.spec().services[0];
    assert_eq!(service.replicas, 1);
    assert_eq!(
        service.environment["GREETING"],
        "hello staging, keep ${HOME} and $USER, escape ${{ vars.tag }}"
    );
    assert_eq!(
        staging.values["vars.domain"],
        VariableValue::String("staging.piquel.fr".into())
    );
    assert_eq!(
        staging.values["deployment.id"],
        VariableValue::String("operation-1".into())
    );

    let production = render(&template, "production").expect("the template renders");
    assert_eq!(production.application.spec().services[0].replicas, 3);
    assert_eq!(
        production.values["vars.domain"],
        VariableValue::String("piquel.fr".into())
    );

    let quoted = template.clone();
    let mut manifest = quoted.to_manifest();
    manifest
        .spec
        .variables
        .insert("tag".into(), Variable::String("$${{ vars.domain }}".into()));
    manifest.spec.services[0]
        .environment
        .insert("TAG".into(), "${{ vars.tag }}".into());
    manifest.spec.services[0].source = Source::Image {
        image: "nginx:stable".into(),
        credentials: None,
    };
    let rendered = render(
        &manifest
            .validate_template()
            .expect("the template validates")
            .normalize(template.id().clone()),
        "production",
    )
    .expect("the template renders");
    assert_eq!(
        rendered.application.spec().services[0].environment["TAG"],
        "${{ vars.domain }}"
    );
}

#[test]
fn whole_references_keep_their_type_and_mixed_text_renders_to_a_string() {
    let typed = |replicas: &str, value: &str| {
        let spec = format!("[spec.variables]\nweb_replicas = {value}\ntag = \"stable\"\n");
        let text = manifest(&spec).replace("\"${{ vars.web_replicas }}\"", replicas);
        parse_template_toml(&text)
            .expect("the template toml parses")
            .normalize(id())
    };
    let integer = typed("\"${{ vars.web_replicas }}\"", "2");
    assert_eq!(
        render(&integer, "production")
            .expect("the template renders")
            .application
            .spec()
            .services[0]
            .replicas,
        2
    );
    let errors = render(&typed("\"${{ vars.web_replicas }}\"", "0"), "production")
        .expect_err("the render is rejected");
    assert_eq!(
        codes_and_paths(&errors),
        [(
            ApiErrorCode::ReplicasOutOfRange,
            "spec.services[0].replicas"
        )]
    );
    let order = manifest("[spec.variables]\nweb_replicas = 1\ntag = \"stable\"\nkind = \"stop\"\n")
        .replace(
            "[spec.services.source]",
            "[spec.services.rollout]\norder = \"${{ vars.kind }}-first\"\n[spec.services.source]",
        );
    let order = parse_template_toml(&order)
        .expect("the template toml parses")
        .normalize(id());
    assert_eq!(
        render(&order, "production")
            .expect("the template renders")
            .application
            .spec()
            .services[0]
            .rollout
            .order,
        Some(RolloutOrder::StopFirst)
    );
}

#[test]
fn variables_without_a_value_fail_only_the_environment_that_needs_them() {
    let template = template(
        "[spec.variables]\nweb_replicas = 1\n[spec.environments.staging.variables]\ntag = \"stable\"\n[spec.environments.production.variables]\ndomain = \"piquel.fr\"\n",
    );
    render(&template, "staging").expect("`render` should succeed");
    let errors = render(&template, "production").expect_err("the render is rejected");
    assert_eq!(
        codes_and_paths(&errors),
        [(
            ApiErrorCode::VariableValueMissing,
            "spec.services[0].source.image"
        )]
    );
    assert_eq!(
        errors.0[0].message,
        "vars.tag has no value for environment production"
    );
    let values = template.values(&environment("production"));
    assert_eq!(values["tag"], None);
    assert_eq!(
        values["domain"],
        Some(VariableValue::String("piquel.fr".into()))
    );
}

/// Repeating a large variable cannot expand a small manifest without bound.
#[test]
fn rendering_stops_at_its_size_budget() {
    let large = "x".repeat(60_000);
    let references = "${{ vars.large }}".repeat(100);
    let template = template(&format!(
        "[spec.variables]\nweb_replicas = 1\ntag = \"stable\"\nlarge = \"{large}\"\n"
    ))
    .to_manifest();
    let mut manifest = template;
    manifest.spec.services[0]
        .environment
        .insert("LARGE".into(), references.as_str().into());
    let template = manifest
        .validate_template()
        .expect("the template validates")
        .normalize(id());
    let errors = render(&template, "production").expect_err("the render is rejected");
    assert_eq!(
        codes_and_paths(&errors),
        [(
            ApiErrorCode::VariableValueExcessive,
            "spec.services[0].environment.LARGE"
        )]
    );
}

#[test]
fn every_templated_field_renders_from_variables() {
    let literal = complete();
    let expected = literal
        .clone()
        .validate()
        .expect("the manifest validates")
        .normalize(id());
    let wire = serde_json::to_value(&literal).expect("the value serializes");
    for &(pointer, path) in FIELDS {
        let mut input = wire.clone();
        let value = input.pointer(pointer).expect("the pointer exists").clone();
        *input.pointer_mut(pointer).expect("the pointer exists") = json!("${{ vars.value }}");
        input["spec"]["variables"] = json!({"value": value});
        let template = normalize(serde_json::from_value(input).expect("the input deserializes"));
        let before = template.clone();
        let rendering =
            render(&template, "production").unwrap_or_else(|errors| panic!("{path}: {errors}"));
        assert_eq!(rendering.application, expected, "{path}");
        assert_eq!(
            render(&template, "production").expect("the template renders"),
            rendering,
            "{path}"
        );
        assert_eq!(template, before);
        assert!(
            rendering
                .application
                .to_manifest()
                .spec
                .variables
                .is_empty()
        );
        assert!(
            rendering
                .application
                .to_manifest()
                .spec
                .environments
                .is_empty()
        );
        assert_eq!(
            serde_json::to_value(&rendering.values["vars.value"]).expect("the value serializes"),
            value
        );
    }
}

#[test]
fn every_templated_field_reports_its_missing_value_path() {
    let wire = serde_json::to_value(complete()).expect("the value serializes");
    for &(pointer, path) in FIELDS {
        let mut input = wire.clone();
        let value = input.pointer(pointer).expect("the pointer exists").clone();
        *input.pointer_mut(pointer).expect("the pointer exists") = json!("${{ vars.value }}");
        input["spec"]["environments"] = json!({"staging": {"variables": {"value": value}}});
        let template = normalize(serde_json::from_value(input).expect("the input deserializes"));
        let errors = render(&template, "production").expect_err("the render is rejected");
        let path = if pointer == "/spec/routes/1/hostname" {
            "spec.routes[0].hostname"
        } else {
            path
        };
        assert_eq!(
            codes_and_paths(&errors),
            [(ApiErrorCode::VariableValueMissing, path)]
        );
        assert_eq!(
            errors.0[0].message,
            "vars.value has no value for environment production"
        );
        assert!(render(&template, "staging").is_ok(), "{path}");
    }
}

#[test]
fn visit_values_covers_all_present_slots_and_skips_absent_options() {
    let mut spec = complete().spec;
    let mut paths = Vec::new();
    spec.visit_values(&mut |path, _| paths.push(path.to_owned()));
    paths.sort();
    let mut expected: Vec<_> = FIELDS.iter().map(|(_, path)| (*path).to_owned()).collect();
    expected.sort();
    assert_eq!(paths, expected);
    for service in &mut spec.services {
        service.secrets.clear();
        service.command.clear();
        service.arguments.clear();
        service.environment.clear();
        service.healthcheck = None;
        service.resources = Some(ResourceLimits {
            cpu_millis: None,
            memory_bytes: None,
        });
        service.rollout = Rollout::default();
        if let Source::Git {
            build: Build::Docker { args, target, .. },
            ..
        } = &mut service.source
        {
            args.clear();
            *target = None;
        }
    }
    spec.jobs.clear();
    spec.routes.clear();
    paths.clear();
    spec.visit_values(&mut |path, _| paths.push(path.to_owned()));
    assert_eq!(
        paths,
        [
            "spec.services[0].source.image",
            "spec.services[0].replicas",
            "spec.services[1].source.build.dockerfile",
            "spec.services[1].source.build.context",
            "spec.services[1].replicas"
        ]
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one table of contexts and expected values"
)]
fn contexts_supply_exact_system_values_and_explain_unavailable_ones() {
    let mut manifest = base();
    manifest.spec.manifest = Some(repository());
    let spec = &manifest.spec;
    let pinned_sha = "a".repeat(40);
    let deployment = RenderContext::deployment(environment("production"), "operation-1".into());
    let mut with_git = deployment.clone();
    with_git.git = Some(GitRevision {
        branch: "release".into(),
        sha: pinned_sha.clone(),
    });
    let preview = RenderContext::preview(environment("production"), spec.manifest.as_ref());
    let mut pinned = spec.clone();
    pinned
        .manifest
        .as_mut()
        .expect("it is set")
        .repository
        .commit = Some(pinned_sha.clone());
    let pinned_preview =
        RenderContext::preview(environment("production"), pinned.manifest.as_ref());
    assert_eq!(
        RenderContext::preview(environment("production"), None).git,
        None
    );
    for (context, git, deployment_id) in [
        (deployment, None, Some("operation-1")),
        (
            with_git,
            Some(("release", pinned_sha.as_str())),
            Some("operation-1"),
        ),
        (
            preview,
            Some(("main", "0000000000000000000000000000000000000000")),
            Some(PREVIEW_DEPLOYMENT_ID),
        ),
        (
            pinned_preview,
            Some(("main", pinned_sha.as_str())),
            Some(PREVIEW_DEPLOYMENT_ID),
        ),
        (saved(), None, None),
    ] {
        let mut expected = std::collections::BTreeMap::from([
            ("app.name".to_owned(), VariableValue::String("notes".into())),
            (
                "env.name".to_owned(),
                VariableValue::String("production".into()),
            ),
            (
                "env.slug".to_owned(),
                VariableValue::String("production".into()),
            ),
        ]);
        if let Some((branch, sha)) = git {
            assert_eq!(
                context.git.as_ref().expect("the value is present"),
                &GitRevision {
                    branch: branch.into(),
                    sha: sha.into()
                }
            );
            expected.insert("git.branch".into(), VariableValue::String(branch.into()));
            expected.insert("git.sha".into(), VariableValue::String(sha.into()));
        }
        if let Some(value) = deployment_id {
            expected.insert("deployment.id".into(), VariableValue::String(value.into()));
        }
        assert_eq!(
            normalize(manifest.clone())
                .render(&context)
                .expect("it renders")
                .values,
            expected
        );
        for system in SystemVariable::ALL {
            let mut input = manifest.clone();
            input.spec.services[0].environment.insert(
                "VALUE".into(),
                format!("${{{{ {} }}}}", system.as_str()).into(),
            );
            let result = normalize(input).render(&context);
            if let Some(value) = expected.get(system.as_str()) {
                assert_eq!(
                    result.expect("it renders").application.spec().services[0].environment["VALUE"],
                    value.to_string()
                );
            } else {
                let errors = result.expect_err("the result is rejected");
                assert_eq!(
                    codes_and_paths(&errors),
                    [(
                        ApiErrorCode::VariableUnavailable,
                        "spec.services[0].environment.VALUE"
                    )]
                );
                let reason = if system == SystemVariable::DeploymentId {
                    "when deploying environment production"
                } else {
                    "for repository-backed deployments of environment production"
                };
                assert_eq!(
                    errors.0[0].message,
                    format!("{} is only set {reason}", system.as_str())
                );
            }
        }
    }
}

#[test]
fn variable_values_render_system_references_overrides_and_native_interpolation() {
    let mut manifest = base();
    manifest.spec.variables = std::collections::BTreeMap::from([
        (
            "text".into(),
            Variable::String("${{app.name}}/${{env.name}}/${{env.slug}}/${{deployment.id}}".into()),
        ),
        ("flag".into(), Variable::Boolean(true)),
        ("number".into(), Variable::Integer(-12)),
        ("changed".into(), Variable::Integer(1)),
    ]);
    manifest.spec.environments.insert(
        "production".into(),
        EnvironmentConfig {
            visibility: Visibility::Public,
            variables: std::collections::BTreeMap::from([
                ("changed".into(), Variable::Boolean(false)),
                ("only".into(), Variable::String("${{env.name}}".into())),
            ]),
            ..EnvironmentConfig::default()
        },
    );
    manifest.spec.services[0].environment.insert(
        "VALUES".into(),
        "${{vars.text}}: ${{vars.flag}}/${{vars.number}}/${{vars.changed}}".into(),
    );
    let template = normalize(manifest);
    let result = render(&template, "production").expect("the template renders");
    assert_eq!(
        result.application.spec().services[0].environment["VALUES"],
        "notes/production/production/operation-1: true/-12/false"
    );
    assert_eq!(result.values["vars.changed"], VariableValue::Boolean(false));
    assert_eq!(
        result.values["vars.only"],
        VariableValue::String("production".into())
    );
    assert_eq!(template.values(&environment("staging"))["only"], None);
    assert_eq!(template.values(&environment("production"))["text"], None);
    assert_eq!(
        render(&template, "staging")
            .expect("the template renders")
            .values["vars.changed"],
        VariableValue::Integer(1)
    );
}

#[test]
fn typed_fields_reject_wrong_types_ranges_and_mixed_text() {
    let wire = serde_json::to_value(complete()).expect("the value serializes");
    for (pointer, path, expression, value) in [
        (
            "/spec/services/0/replicas",
            "spec.services[0].replicas",
            "${{vars.n}}",
            json!(70000),
        ),
        (
            "/spec/services/0/replicas",
            "spec.services[0].replicas",
            "${{vars.n}}",
            json!(true),
        ),
        (
            "/spec/services/0/replicas",
            "spec.services[0].replicas",
            "${{vars.n}}",
            json!("2"),
        ),
        (
            "/spec/services/0/resources/cpu_millis",
            "spec.services[0].resources.cpu_millis",
            "${{vars.n}}",
            json!(-1),
        ),
        (
            "/spec/services/0/replicas",
            "spec.services[0].replicas",
            "${{vars.n}}${{vars.n}}",
            json!(2),
        ),
        (
            "/spec/services/0/replicas",
            "spec.services[0].replicas",
            " ${{vars.n}}",
            json!(2),
        ),
        (
            "/spec/services/0/replicas",
            "spec.services[0].replicas",
            "$${{vars.n}}",
            json!(2),
        ),
        (
            "/spec/services/0/rollout/order",
            "spec.services[0].rollout.order",
            "${{vars.n}}",
            json!("sideways"),
        ),
    ] {
        let mut input = wire.clone();
        *input.pointer_mut(pointer).expect("the pointer exists") = json!(expression);
        input["spec"]["variables"] = json!({"n": value});
        let errors = render(
            &normalize(serde_json::from_value(input).expect("the input deserializes")),
            "production",
        )
        .expect_err("the render is rejected");
        assert_eq!(
            codes_and_paths(&errors),
            [(ApiErrorCode::VariableTypeInvalid, path)],
            "{expression} with {value}"
        );
        assert!(errors.0[0].message.starts_with("renders to "));
        assert!(errors.0[0].message.contains(", expected "));
    }
    for order in ["start-first", "stop-first"] {
        let mut input = wire.clone();
        input["spec"]["services"][0]["rollout"]["order"] = json!("${{ \t vars.n \n }}");
        input["spec"]["variables"] = json!({"n": order});
        let result = render(
            &normalize(serde_json::from_value(input).expect("the input deserializes")),
            "production",
        )
        .expect("the template renders");
        assert_eq!(
            serde_json::to_value(result.application.spec().services[0].rollout.order)
                .expect("the value serializes"),
            json!(order)
        );
    }
}

#[test]
fn rendering_collects_sorted_errors_and_only_the_first_missing_value_per_field() {
    let mut manifest = base();
    manifest.spec.environments.insert(
        "staging".into(),
        EnvironmentConfig {
            visibility: Visibility::Public,
            variables: std::collections::BTreeMap::from([
                ("a".into(), Variable::Integer(1)),
                ("b".into(), Variable::Integer(2)),
            ]),
            ..EnvironmentConfig::default()
        },
    );
    manifest.spec.services[0].command = vec!["${{vars.b}}${{vars.a}}".into()];
    manifest.spec.services[0].replicas = Typed::Template("${{vars.a}}".into());
    manifest.spec.services[0]
        .environment
        .insert("VALUE".into(), "${{vars.a}}${{vars.b}}".into());
    let errors = render(&normalize(manifest), "production").expect_err("the render is rejected");
    assert_eq!(
        codes_and_paths(&errors),
        [
            (
                ApiErrorCode::VariableValueMissing,
                "spec.services[0].command[0]"
            ),
            (
                ApiErrorCode::VariableValueMissing,
                "spec.services[0].environment.VALUE"
            ),
            (
                ApiErrorCode::VariableValueMissing,
                "spec.services[0].replicas"
            ),
        ]
    );
    assert!(errors.0[0].message.starts_with("vars.b "));
    assert!(errors.0[1].message.starts_with("vars.a "));
}

/// Direct spec rendering also reports malformed input, before save-time validation.
#[test]
fn raw_rendering_reports_parse_errors_and_variable_declaration_paths() {
    for (overridden, path) in [
        (false, "spec.variables.bad"),
        (true, "spec.environments.production.variables.bad"),
    ] {
        let mut spec = base().spec;
        let variable = Variable::String("${{deployment.id}}".into());
        if overridden {
            spec.environments.insert(
                "production".into(),
                EnvironmentConfig {
                    visibility: Visibility::Public,
                    variables: std::collections::BTreeMap::from([("bad".into(), variable)]),
                    ..EnvironmentConfig::default()
                },
            );
        } else {
            spec.variables.insert("bad".into(), variable);
        }
        spec.services[0].replicas = Typed::Template("${{".into());
        spec.services[0].command = vec!["prefix ${{".into()];
        let mut errors = Vec::new();
        spec.render("notes", &saved(), &mut errors);
        let mut expected = vec![
            (ApiErrorCode::TemplateInvalid, "spec.services[0].command[0]"),
            (ApiErrorCode::TemplateInvalid, "spec.services[0].replicas"),
            (ApiErrorCode::VariableUnavailable, path),
        ];
        expected.sort_by_key(|&(code, path)| (path, code.as_str()));
        assert_eq!(codes_and_paths(&ValidationErrors::sorted(errors)), expected);
        assert!(spec.variables.is_empty());
        assert!(spec.environments.is_empty());
    }
}

/// Use raw rendering to isolate the expansion budget from per-field size limits.
#[test]
fn text_budget_accepts_exact_limit_and_reports_only_first_overflow() {
    const LIMIT: usize = 4 * 1024 * 1024;
    for (bytes, expected_errors) in [(LIMIT, 0), (LIMIT + 1, 1)] {
        let mut spec = base().spec;
        spec.services[0].source = Source::Image {
            image: "".into(),
            credentials: None,
        };
        spec.services[0].environment = std::collections::BTreeMap::from([
            ("A".into(), "é".repeat(bytes / 2).into()),
            ("B".into(), "x".repeat(bytes % 2).into()),
        ]);
        let mut errors = Vec::new();
        spec.render("notes", &saved(), &mut errors);
        assert_eq!(errors.len(), expected_errors);
        if expected_errors != 0 {
            assert_eq!(
                codes_and_paths(&ValidationErrors(errors)),
                [(
                    ApiErrorCode::VariableValueExcessive,
                    "spec.services[0].environment.B"
                )]
            );
        }
    }
    let mut spec = base().spec;
    spec.services[0].command = vec!["x".repeat(LIMIT + 1).into(), "later".into()];
    let mut errors = Vec::new();
    spec.render("notes", &saved(), &mut errors);
    assert_eq!(
        codes_and_paths(&ValidationErrors(errors)),
        [(
            ApiErrorCode::VariableValueExcessive,
            "spec.services[0].command[0]"
        )]
    );
    assert_eq!(spec.services[0].command[1], "later");
}

#[test]
fn routes_default_to_private_and_environment_ceilings_only_tighten() {
    let template = template(&format!(
        r#"{VARIABLES}
[spec.environments.staging]
visibility = "private"

[spec.environments.preview]
visibility = "public"

[[spec.routes]]
hostname = "${{{{ vars.domain }}}}"
service = "web"
port = 3000
visibility = "public"

[[spec.routes]]
hostname = "admin.${{{{ vars.domain }}}}"
service = "web"
port = 3000
"#
    ));
    let exported = parse_template_toml(&template.export_toml().expect("the manifest exports"))
        .expect("the template toml parses")
        .normalize(template.id().clone());
    assert_eq!(exported, template);
    assert_eq!(template.spec().previews.visibility, Visibility::Private);
    let visibilities = |environment: &str| {
        render(&template, environment)
            .expect("the template renders")
            .application
            .spec()
            .routes
            .iter()
            .map(|route| (route.hostname.to_string(), route.visibility))
            .collect::<Vec<_>>()
    };
    for environment in ["production", "preview"] {
        assert_eq!(
            visibilities(environment),
            [
                ("admin.piquel.fr".into(), Visibility::Private),
                ("piquel.fr".into(), Visibility::Public),
            ]
        );
    }
    assert_eq!(
        visibilities("staging"),
        [
            ("admin.staging.piquel.fr".into(), Visibility::Private),
            ("staging.piquel.fr".into(), Visibility::Private),
        ]
    );
}

#[test]
fn secret_mount_names_select_each_environments_secret_and_resolve_once_rendered() {
    let mut manifest = template(VARIABLES).to_manifest();
    manifest
        .spec
        .variables
        .insert("stripe_key".into(), Variable::String("stripe-dev".into()));
    manifest
        .spec
        .environments
        .get_mut("production")
        .expect("the entry exists")
        .variables
        .insert("stripe_key".into(), Variable::String("stripe-prod".into()));
    manifest.spec.services[0].secrets = vec![
        SecretMount {
            name: "${{ vars.stripe_key }}".into(),
            target: "/run/secrets/stripe".into(),
        },
        SecretMount {
            name: "session".into(),
            target: "/run/secrets/session".into(),
        },
    ];
    manifest.spec.secrets = serde_json::from_value(json!([
        {"name":"session", "generate":{"type":"random", "bytes":32}}
    ]))
    .expect("the input deserializes");
    let template = manifest
        .clone()
        .validate_template()
        .expect("the template validates")
        .normalize(id());
    for (environment, stripe) in [("staging", "stripe-dev"), ("production", "stripe-prod")] {
        let rendering = render(&template, environment).expect("the template renders");
        assert_eq!(
            rendering.application.spec().mounted_secrets(),
            [
                (stripe, SecretSource::Stored),
                ("session", SecretSource::Generated)
            ]
            .into_iter()
            .collect(),
            "{environment}"
        );
        assert_eq!(
            template.mounted_secrets(&super::environment(environment)),
            [
                (stripe.to_owned(), SecretSource::Stored),
                ("session".to_owned(), SecretSource::Generated)
            ]
            .into_iter()
            .collect()
        );
    }

    manifest
        .spec
        .variables
        .insert("stripe_key".into(), Variable::String("Not A Name".into()));
    let template = manifest
        .validate_template()
        .expect("the template validates")
        .normalize(id());
    let path = format!(
        "spec.services[0].secrets[{}].name",
        template.spec().services[0]
            .secrets
            .iter()
            .position(|secret| secret.name.as_str().contains("vars"))
            .expect("the item is present")
    );
    assert_eq!(
        codes_and_paths(&render(&template, "staging").expect_err("the render is rejected")),
        [(ApiErrorCode::NameInvalid, path.as_str())]
    );
}

/// A preview of `feat/login` of the `notes` application.
fn preview() -> RenderTarget {
    RenderTarget::Preview(crate::PreviewSlug::derive(
        &ApplicationName::parse("notes").expect("the application name is valid"),
        &crate::GitBranch::parse("feat/login").expect("the git branch is valid"),
        None,
    ))
}

#[test]
fn previews_override_defaults_with_their_own_variables_and_no_environment_block() {
    let slug = preview().name().to_owned();
    let template = template(&format!(
        r#"{VARIABLES}
[spec.environments.{slug}.variables]
tag = "environment"

[spec.previews.variables]
domain = "${{{{ env.slug }}}}.dev.piquel.fr"
only = "preview"

[[spec.routes]]
hostname = "${{{{ vars.domain }}}}"
service = "web"
port = 3000

[[spec.routes]]
hostname = "${{{{ vars.only }}}}.piquel.fr"
service = "web"
port = 3000
"#
    ));
    let rendering = template
        .render(&RenderContext::deployment(preview(), "operation-1".into()))
        .expect("the template renders");
    let spec = rendering.application.spec();
    assert_eq!(spec.services[0].replicas, 1);
    assert_eq!(
        rendering.values["vars.tag"],
        VariableValue::String("stable".into())
    );
    assert_eq!(
        rendering.values["env.slug"],
        VariableValue::String(slug.clone())
    );
    assert_eq!(
        spec.services[0].environment["GREETING"],
        format!("hello {slug}, keep ${{HOME}} and $USER, escape ${{{{ vars.tag }}}}")
    );
    let hostnames = spec
        .routes
        .iter()
        .map(|route| route.hostname.to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        hostnames,
        [format!("{slug}.dev.piquel.fr"), "preview.piquel.fr".into()]
    );
    let errors = render(&template, "staging").expect_err("the render is rejected");
    assert_eq!(
        errors.0[0].message,
        "vars.only has no value for environment staging"
    );
}

#[test]
fn preview_routes_are_private_unless_previews_are_public() {
    let routes = r#"
[[spec.routes]]
hostname = "notes.dev.piquel.fr"
service = "web"
port = 3000
visibility = "public"
"#;
    let visibility = |previews: &str| {
        template(&format!("{VARIABLES}{previews}{routes}"))
            .render(&RenderContext::deployment(preview(), "operation-1".into()))
            .expect("the template renders")
            .application
            .spec()
            .routes[0]
            .visibility
    };
    assert_eq!(visibility(""), Visibility::Private);
    assert_eq!(
        visibility("[spec.previews]\nvisibility = \"public\"\n"),
        Visibility::Public
    );
    let template = template(&format!("{VARIABLES}{routes}"));
    let rendered = render(&template, "production").expect("the template renders");
    assert_eq!(
        rendered.application.spec().routes[0].visibility,
        Visibility::Public
    );
}

/// piqueld.dev's previews render, on private hostnames below
/// preview.piqueld.dev that never conflict with production's.
#[test]
fn piqueld_dev_previews_serve_private_hostnames_apart_from_production() {
    let template = parse_template_toml(include_str!("../../../../../deploy/piqueld-dev.toml"))
        .expect("the template toml parses")
        .normalize(id());
    let preview = RenderTarget::Preview(crate::PreviewSlug::derive(
        &ApplicationName::parse("piqueld-dev").expect("the application name is valid"),
        &crate::GitBranch::parse("feat/landing").expect("the git branch is valid"),
        None,
    ));
    let routes = |target: RenderTarget| {
        let manifest = template.spec().manifest.as_ref();
        template
            .render(&RenderContext::preview(target, manifest))
            .expect("the template renders")
            .application
            .spec()
            .routes
            .iter()
            .map(|route| (route.hostname.to_string(), route.visibility))
            .collect::<Vec<_>>()
    };
    let production = routes(RenderTarget::Environment(
        EnvironmentName::parse("production").expect("the environment name is valid"),
    ));
    let slug = preview.name().to_owned();
    assert_eq!(
        routes(preview),
        [
            format!("docs-{slug}.preview.piqueld.dev"),
            format!("{slug}.preview.piqueld.dev"),
            format!("www-{slug}.preview.piqueld.dev"),
        ]
        .map(|hostname| (hostname, Visibility::Private))
    );
    assert_eq!(
        production,
        ["docs.piqueld.dev", "piqueld.dev", "www.piqueld.dev"]
            .map(|hostname| (hostname.to_owned(), Visibility::Public))
    );
}
