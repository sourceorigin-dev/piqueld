use super::*;

#[test]
fn nested_changes_keep_list_positions_and_omit_unchanged_values() {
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
fn a_redacted_change_still_has_a_row() {
    let change = ManifestChange {
        field: "services.web.environment".into(),
        before: Some("<redacted>".into()),
        after: Some("<redacted>".into()),
    };
    assert_eq!(ChangeDisplay::of(&change).len(), 1);
}
