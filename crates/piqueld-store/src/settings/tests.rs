use crate::{Actor, Author, Store, StoreError};
use piqueld_core::access::{GlobalPermission, Grants, Permission, Scope};
use piqueld_core::api::SettingSource;
use piqueld_core::settings::SettingError;
use serde_json::json;

/// A set value applies at once, is recorded in the audit trail, survives a
/// restart, and a reset deletes it.
#[tokio::test]
async fn set_settings_apply_at_once_and_survive_a_restart() {
    let (directory, store) = Store::temporary().await;
    let route = "PUT /api/v1/system/settings/{key}";
    let request = crate::testing::audit_request(route);
    let author = Author {
        actor: Actor::Daemon,
        request: Some(&request),
    };
    let set = store
        .set_setting(author, "retention.event_days", Some(json!(7)))
        .await
        .expect("the setting is changed");
    assert_eq!((set.value, set.source), (json!(7), SettingSource::Changed));
    assert_eq!(store.settings().retention.event_days, 7);
    for (key, value) in [
        ("retention.event_days", Some(json!("7"))),
        ("reconciliation.scan_interval_seconds", Some(json!(0))),
    ] {
        let refused = store.set_setting(author, key, value).await;
        assert!(
            matches!(
                refused,
                Err(StoreError::Setting(SettingError::Invalid { .. }))
            ),
            "{refused:?}"
        );
    }
    let unknown = store.set_setting(author, "retention.forever", None).await;
    assert!(matches!(
        unknown,
        Err(StoreError::Setting(SettingError::Unknown(_)))
    ));
    drop(store);

    let store = Store::open_unsynced(directory.path().join("db"))
        .await
        .expect("the store opens");
    assert_eq!(store.settings().retention.event_days, 7);
    let reset = store
        .set_setting(author, "retention.event_days", None)
        .await
        .expect("the setting is reset");
    assert_eq!(
        (reset.value, reset.source),
        (json!(90), SettingSource::Default)
    );
    assert_eq!(store.settings().retention.event_days, 90);
    assert_eq!(
        store.audit_actions().await,
        [
            format!("{route} setting retention.event_days changed from 90 to 7"),
            format!("{route} setting retention.event_days reset from 7 to its default 90"),
        ]
    );
}

/// Only callers holding `settings:manage` change settings.
#[tokio::test]
async fn changing_a_setting_needs_settings_manage() {
    let (_directory, store) = Store::temporary().await;
    let mut grants = Grants::default();
    grants
        .grant(
            Permission::Global(GlobalPermission::SystemRead),
            &Scope::All,
        )
        .expect("the permission is granted");
    let reader = store.seed_caller("reader", &grants).await;
    let refused = store
        .set_setting(reader, "previews.max_total", Some(json!(1)))
        .await;
    assert!(matches!(refused, Err(StoreError::Denied(_))), "{refused:?}");
    assert_eq!(store.settings().previews.max_total, 30);

    grants
        .grant(
            Permission::Global(GlobalPermission::SettingsManage),
            &Scope::All,
        )
        .expect("the permission is granted");
    let manager = store.seed_caller("manager", &grants).await;
    store
        .set_setting(manager, "previews.max_total", Some(json!(1)))
        .await
        .expect("the setting is changed");
    assert_eq!(store.preview_limits().max_total, 1);
}

/// The configuration file's value beats the stored one, which applies again
/// once the file stops pinning it, until a reset brings back the default:
/// store 4, pin 8, unpin for 4, reset for 1.
#[tokio::test]
async fn a_pin_overrides_a_stored_value_until_unpinned_and_a_reset_restores_the_default() {
    let (directory, store) = Store::temporary().await;
    let parallel = |store: &Store| {
        let view = store
            .setting_views()
            .into_iter()
            .find(|setting| setting.key == "build.parallel")
            .expect("the setting is listed");
        (
            store.settings().build.parallel,
            view.source,
            view.overridden,
        )
    };
    store
        .set_setting(Actor::Daemon, "build.parallel", Some(json!(4)))
        .await
        .expect("the setting is changed");
    assert_eq!(parallel(&store), (4, SettingSource::Changed, None));

    let mut pinned = piqueld_core::settings::ConfiguredSettings::default();
    pinned
        .pin_legacy("build.parallel", "[build] parallel", Some(json!(8)))
        .expect("nothing else pins it");
    store.configure_settings(pinned, std::collections::BTreeSet::new());
    assert_eq!(
        parallel(&store),
        (8, SettingSource::Configured, Some(json!(4)))
    );
    drop(store);

    let store = Store::open_unsynced(directory.path().join("db"))
        .await
        .expect("the store opens");
    assert_eq!(parallel(&store), (4, SettingSource::Changed, None));
    store
        .set_setting(Actor::Daemon, "build.parallel", None)
        .await
        .expect("the setting is reset");
    assert_eq!(parallel(&store), (1, SettingSource::Default, None));
}

/// A private switch remembered while every route was off is dropped, so
/// `ingress.private` stays at its default, and the move survives a restart.
#[tokio::test]
async fn renamed_traffic_switches_move_once_and_persist() {
    let (directory, store) = Store::temporary().await;
    for (key, value) in [
        ("ingress.enabled", "false"),
        ("ingress.private_enabled", "true"),
    ] {
        sqlx::query!(
            "INSERT INTO daemon_settings(key,value_json) VALUES(?1,?2)",
            key,
            value
        )
        .execute(&store.pool)
        .await
        .expect("a former key is stored");
    }
    drop(store);
    let store = Store::open_unsynced(directory.path().join("db"))
        .await
        .expect("the store opens");
    store
        .upgrade_renamed_settings()
        .await
        .expect("the keys move");
    drop(store);
    let store = Store::open_unsynced(directory.path().join("db"))
        .await
        .expect("the store opens");
    let ingress = store.settings().ingress;
    assert!(!ingress.public && !ingress.private);
    let keys = sqlx::query_scalar!("SELECT key FROM daemon_settings ORDER BY key")
        .fetch_all(&store.pool)
        .await
        .expect("the keys are read");
    assert_eq!(keys, ["ingress.public"]);
}

/// Disabling export must survive a restart even if the exporter has a
/// pending save and never gets a chance to clear its cursors.
#[tokio::test]
async fn disabling_container_export_forgets_cursors_before_restart() {
    let (directory, store) = Store::temporary().await;
    let session = store.settings_changes().borrow().container_stops();
    let cursors = crate::ContainerCursors {
        watermark: Some(1),
        ..Default::default()
    };
    store
        .save_container_cursors(session, &cursors)
        .await
        .expect("save the current position");
    store
        .set_setting(Actor::Daemon, "telemetry.containers", Some(json!(false)))
        .await
        .expect("disable export");
    store
        .save_container_cursors(session, &cursors)
        .await
        .expect("ignore a late save");
    store
        .set_setting(Actor::Daemon, "telemetry.containers", None)
        .await
        .expect("reset export");
    store
        .save_container_cursors(session, &cursors)
        .await
        .expect("ignore a save from the previous session");
    drop(store);
    let store = Store::open_unsynced(directory.path().join("db"))
        .await
        .expect("reopen the store");
    assert!(store.settings().telemetry.containers);
    let saved = store.container_cursors().await.expect("read cursors");
    assert_eq!(saved.watermark, None);
}
