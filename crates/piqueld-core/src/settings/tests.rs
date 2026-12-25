use super::*;
use crate::manifest::validation::{MAX_CPU_MILLIS, REPLICAS};
use serde_json::json;

/// The setting with `key`.
fn setting(key: &str) -> &'static SettingSpec {
    SettingSpec::find(key).expect("the setting exists")
}

/// The bounds of an integer setting.
fn bounds(spec: &SettingSpec) -> (u64, u64, bool) {
    match spec.values {
        Values::Integer {
            minimum,
            maximum,
            nullable,
        } => (minimum, maximum, nullable),
        values => panic!("{} takes {values:?}, not integers", spec.key),
    }
}

#[test]
fn every_setting_takes_its_whole_declared_range_and_nothing_outside_it() {
    for spec in SETTINGS {
        let mut settings = Settings::default();
        assert!(spec.check(&spec.default_value()).is_ok(), "{}", spec.key);
        assert!(spec.check(&json!([])).is_err(), "{}", spec.key);
        let Values::Integer { .. } = spec.values else {
            continue;
        };
        let (minimum, maximum, nullable) = bounds(spec);
        for bound in [minimum, maximum] {
            spec.apply(&mut settings, &json!(bound))
                .expect("the setting takes its bound");
            assert_eq!((spec.value)(&settings), json!(bound), "{}", spec.key);
        }
        assert_eq!(spec.apply(&mut settings, &Value::Null).is_ok(), nullable);
        assert!(spec.check(&json!("1")).is_err(), "{}", spec.key);
        if let Some(below) = minimum.checked_sub(1) {
            assert!(spec.check(&json!(below)).is_err(), "{}", spec.key);
        }
        if let Some(above) = maximum.checked_add(1) {
            assert!(spec.check(&json!(above)).is_err(), "{}", spec.key);
        }
    }
}

/// Every value a choice or switch lists applies, and reads back the same.
#[test]
fn every_choice_and_switch_value_applies() {
    for spec in SETTINGS {
        let values: Vec<Value> = match spec.values {
            Values::Choice(choices) => choices.iter().map(|&choice| json!(choice)).collect(),
            Values::Boolean => vec![json!(true), json!(false)],
            Values::Integer { .. } | Values::DnsLabel => continue,
        };
        let mut settings = Settings::default();
        for value in values {
            spec.apply(&mut settings, &value)
                .expect("the setting takes its value");
            assert_eq!((spec.value)(&settings), value, "{}", spec.key);
        }
    }
}

#[test]
fn choices_and_switches_take_only_their_values() {
    let unavailable = setting("build.unavailable");
    let mut settings = Settings::default();
    unavailable
        .apply(&mut settings, &json!("local"))
        .expect("the choice applies");
    assert_eq!(settings.build.unavailable, WhenUnavailable::Local);
    assert!(unavailable.check(&json!("later")).is_err());
    let traffic = setting("ingress.traffic");
    traffic
        .apply(&mut settings, &json!(false))
        .expect("the switch applies");
    assert!(!settings.ingress.traffic);
    assert!(traffic.check(&json!(0)).is_err());
}

#[test]
fn preview_bounds_are_those_a_manifest_could_set() {
    let cpu = bounds(setting("previews.default_cpu_millis"));
    assert_eq!((cpu.0, cpu.1), (1, u64::from(MAX_CPU_MILLIS)));
    let replicas = bounds(setting("previews.max_replicas"));
    assert_eq!(
        (replicas.0, replicas.1),
        (u64::from(*REPLICAS.start()), u64::from(*REPLICAS.end()))
    );
    let memory = bounds(setting("previews.default_memory_bytes"));
    assert_eq!(memory.1, i64::MAX.unsigned_abs());
}

/// A setting needing a build machine can't be changed without one, but can
/// be reset.
#[test]
fn a_setting_needing_a_build_machine_applies_only_with_one() {
    let unavailable = setting("build.unavailable");
    let mut layers = SettingLayers::default();
    let refused = SettingError::Unavailable {
        key: "build.unavailable",
        needs: Requirement::BuildMachine,
    };
    assert_eq!(
        layers.check(unavailable, Some(&json!("local"))),
        Err(refused.clone())
    );
    assert!(layers.view(unavailable).needs.is_some());
    layers.check(unavailable, None).expect("a reset is allowed");

    layers.met.insert(Requirement::BuildMachine);
    layers
        .check(unavailable, Some(&json!("local")))
        .expect("the change is allowed");
    assert_eq!(layers.view(unavailable).needs, None);
}

/// A stored value applies when the setting takes it; otherwise, as for a
/// value a newer version stored, the setting keeps its default.
#[test]
fn a_stored_value_beats_the_default_when_the_setting_takes_it() {
    let layers = SettingLayers {
        stored: BTreeMap::from([
            ("retention.audit_days".into(), json!(30)),
            ("reconciliation.scan_interval_seconds".into(), json!(0)),
            ("unknown.setting".into(), json!(1)),
        ]),
        ..SettingLayers::default()
    };
    let settings = layers.effective();
    assert_eq!(settings.retention.audit_days, 30);
    assert_eq!(settings.reconciliation.scan_interval_seconds, 60);
    let sources: Vec<_> = [
        "retention.audit_days",
        "reconciliation.scan_interval_seconds",
    ]
    .map(|key| layers.view(setting(key)).source)
    .into();
    assert_eq!(sources, [SettingSource::Changed, SettingSource::Default]);

    let tokens = setting("auth.max_token_days");
    layers
        .check(tokens, Some(&Value::Null))
        .expect("no limit is allowed");
    assert!(layers.check(tokens, Some(&json!(0))).is_err());
}

#[test]
fn descriptions_are_prose_and_keys_are_unique() {
    let spec = setting("retention.event_days");
    assert_eq!(
        spec.description(),
        "Days application events are kept; `0` keeps them forever. Deleting an application also removes its events."
    );
    let keys: BTreeSet<_> = SETTINGS.iter().map(|spec| spec.key).collect();
    assert_eq!(keys.len(), SETTINGS.len());
}

/// Only a setting that keeps something says a change keeps less of it: a
/// lower number, where `0` keeps all history but no extra images.
#[test]
fn only_settings_that_keep_something_keep_less_at_a_lower_value() {
    let layers = SettingLayers::default();
    let events = layers.view(setting("retention.event_days"));
    assert_eq!(events.prunes, Some(Pruning::History));
    assert!(events.keeps_less(&json!(30)));
    assert!(!events.keeps_less(&json!(90)));
    assert!(!events.keeps_less(&json!(365)));
    assert!(!events.keeps_less(&json!(0)));
    let forever = Setting {
        value: json!(0),
        ..events
    };
    assert!(forever.keeps_less(&json!(3650)));
    assert_eq!(
        layers
            .view(setting("build_history.log_retention_days"))
            .prunes,
        Some(Pruning::History)
    );
    let images = layers.view(setting("images.keep_deployments"));
    assert_eq!(images.prunes, Some(Pruning::Images));
    assert!(images.keeps_less(&json!(1)));
    assert!(images.keeps_less(&json!(0)));
    assert!(!images.keeps_less(&json!(5)));
    let previews = layers.view(setting("previews.max_total"));
    assert_eq!(previews.prunes, None);
    assert!(!previews.keeps_less(&json!(1)));
}

/// The configuration file's value beats a stored one, which the API can't
/// change or reset; the stored value applies again once the file drops it.
#[test]
fn a_configured_value_beats_a_stored_one_and_is_pinned() {
    let audit = setting("retention.audit_days");
    let mut layers = SettingLayers {
        configured: BTreeMap::from([(
            "retention".to_owned(),
            BTreeMap::from([("audit_days".to_owned(), json!(30))]),
        )])
        .into(),
        stored: BTreeMap::from([(audit.key.to_owned(), json!(60))]),
        met: BTreeSet::new(),
    };
    assert_eq!(layers.effective().retention.audit_days, 30);
    let pinned = layers.view(audit);
    assert_eq!(
        (pinned.source, pinned.overridden, pinned.editable),
        (SettingSource::Configured, Some(json!(60)), false)
    );
    for change in [Some(&json!(90)), None] {
        assert_eq!(
            layers.check(audit, change),
            Err(SettingError::Configured(audit.key))
        );
    }
    layers
        .check(setting("retention.event_days"), Some(&json!(30)))
        .expect("an unconfigured setting changes");

    layers.configured = ConfiguredSettings::default();
    assert_eq!(layers.effective().retention.audit_days, 60);
    let unpinned = layers.view(audit);
    assert_eq!(
        (unpinned.source, unpinned.overridden, unpinned.editable),
        (SettingSource::Changed, None, true)
    );
}

/// A stored `null`, no limit, that the configuration file overrides reads
/// back as overridden, not as nothing stored.
#[test]
fn an_overridden_null_survives_the_wire() {
    let tokens = setting("auth.max_token_days");
    let mut configured = ConfiguredSettings::default();
    configured
        .pin_legacy(tokens.key, "[auth] max_token_days", Some(json!(7)))
        .expect("nothing else pins it");
    let layers = SettingLayers {
        configured,
        stored: BTreeMap::from([(tokens.key.to_owned(), Value::Null)]),
        met: BTreeSet::new(),
    };
    let view = layers.view(tokens);
    assert_eq!(view.overridden, Some(Value::Null));
    let wire = serde_json::to_value(&view).expect("the view serializes");
    let read: Setting = serde_json::from_value(wire).expect("the view deserializes");
    assert_eq!(read, view);
}

/// Values stored under the traffic switches' former keys move to their keys
/// now, and a private switch remembered while every route was off stays off.
#[test]
fn renamed_traffic_switches_keep_what_they_served() {
    let upgraded = |configured: Option<bool>, stored: &[(&str, bool)]| {
        let mut layers = SettingLayers::default();
        if let Some(public) = configured {
            layers.configured.set("ingress.public", json!(public));
        }
        for &(key, value) in stored {
            layers.stored.insert(key.to_owned(), json!(value));
        }
        let moved = layers.upgrade_renamed();
        assert_eq!(moved.len(), stored.len());
        let effective = layers.effective().ingress;
        (effective.public, effective.private)
    };
    let remembered = [
        ("ingress.enabled", false),
        ("ingress.private_enabled", true),
    ];
    assert_eq!(upgraded(None, &remembered), (false, false));
    let both = [("ingress.enabled", true), ("ingress.private_enabled", true)];
    assert_eq!(upgraded(None, &both), (true, true));
    assert_eq!(
        upgraded(Some(true), &[("ingress.private_enabled", true)]),
        (true, true)
    );
    assert_eq!(
        upgraded(Some(false), &[("ingress.private_enabled", true)]),
        (false, false)
    );
    assert_eq!(upgraded(Some(false), &both), (false, true));
    assert_eq!(
        upgraded(None, &[("ingress.private_enabled", true)]),
        (false, false)
    );
    assert_eq!(setting("ingress.enabled").key, "ingress.public");
}
