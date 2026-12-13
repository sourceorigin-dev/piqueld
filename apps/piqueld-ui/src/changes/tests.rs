use super::*;

#[test]
fn nested_changes_omit_unchanged_values() {
    let rows = ChangeDisplay::of(&ManifestChange {
        field: "services.web.mounts".into(),
        before: Some(r#"[{"volume":"db","target":"/old"},{"volume":"cache"}]"#.into()),
        after: Some(r#"[{"target":"/new","volume":"db"}]"#.into()),
    });
    assert_eq!(
        rows,
        [
            ChangeDisplay {
                label: "#1 / target".into(),
                before: Some("/old".into()),
                after: Some("/new".into())
            },
            ChangeDisplay {
                label: "#2 / volume".into(),
                before: Some("cache".into()),
                after: None
            },
        ]
    );
}

#[test]
fn hidden_values_and_unset_fields_have_readable_labels() {
    let change = ManifestChange {
        field: "services.web.environment".into(),
        before: Some("<redacted>".into()),
        after: Some("null".into()),
    };
    assert_eq!(
        ChangeDisplay::of(&change),
        [ChangeDisplay {
            label: String::new(),
            before: Some("Value hidden".into()),
            after: Some("Unset".into()),
        }]
    );
}

#[test]
fn removing_the_first_dependency_keeps_the_rest() {
    let rows = ChangeDisplay::of(&ManifestChange {
        field: "services.web.depends_on".into(),
        before: Some(r#"["db","cache"]"#.into()),
        after: Some(r#"["cache"]"#.into()),
    });
    assert_eq!(
        rows,
        [ChangeDisplay {
            label: "#1".into(),
            before: Some("db".into()),
            after: None,
        }]
    );
}

#[test]
fn a_variable_containing_json_keeps_its_literal_text() {
    let change = ManifestChange {
        field: "environments.staging.variables.config".into(),
        before: Some(r#"{"enabled":true}"#.into()),
        after: Some(r#"{ "enabled": true }"#.into()),
    };
    assert_eq!(
        ChangeDisplay::of(&change),
        [ChangeDisplay {
            label: String::new(),
            before: change.before,
            after: change.after,
        }]
    );
}
