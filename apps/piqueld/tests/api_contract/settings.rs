//! Daemon settings: changes apply at once, and each refusal has its code.
use super::*;

/// A setting changes and resets over the API, and the store applies it at
/// once; unknown, unavailable and out-of-range changes are refused with
/// their status and code.
#[tokio::test]
async fn settings_change_and_reset_unless_unknown_unavailable_or_out_of_range() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = Arc::new(
        Store::open_unsynced(database(&temp))
            .await
            .expect("the store opens"),
    );
    let (_runtime, state) =
        contract_state(&temp, Arc::clone(&store), &DaemonConfig::default()).await;
    let server = Server::tcp(router(state, FakeAuth)).await;
    let client = server.client();

    let changed = client
        .put_setting("retention.event_days", serde_json::json!(7))
        .await
        .expect("the setting is changed");
    assert_eq!(changed.value, serde_json::json!(7));
    assert_eq!(store.settings().retention.event_days, 7);
    let reset = client
        .reset_setting("retention.event_days")
        .await
        .expect("the setting is reset");
    assert_eq!(reset.value, serde_json::json!(90));
    assert_eq!(store.settings().retention.event_days, 90);

    for (key, value, status, code) in [
        (
            "retention.forever",
            serde_json::json!(1),
            404,
            "setting_unknown",
        ),
        (
            "build.unavailable",
            serde_json::json!("local"),
            409,
            "setting_unavailable",
        ),
        (
            "reconciliation.scan_interval_seconds",
            serde_json::json!(0),
            422,
            "setting_invalid",
        ),
    ] {
        let error = api_error(
            client
                .put_setting(key, value)
                .await
                .expect_err("the change is refused"),
        );
        assert_eq!((error.status, error.code.as_str()), (status, code), "{key}");
    }
    assert_eq!(store.settings().reconciliation.scan_interval_seconds, 60);
}

/// A setting the configuration file sets reports that source, and the API
/// refuses to change or reset it with `setting_configured`, saying where to
/// change it.
#[tokio::test]
async fn a_configured_setting_is_refused_with_its_source() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = Arc::new(
        Store::open_unsynced(database(&temp))
            .await
            .expect("the store opens"),
    );
    let config = DaemonConfig::from_toml("[settings.retention]\nevent_days = 30")
        .expect("the configuration parses");
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let server = Server::tcp(router(state.with_configuration(&config), FakeAuth)).await;
    let client = server.client();
    client
        .put_setting("retention.event_days", serde_json::json!(7))
        .await
        .expect("the setting is changed");
    store.configure_settings(config.settings.clone(), config.requirements());

    let setting = client
        .system_configuration()
        .await
        .expect("the settings are listed")
        .settings
        .into_iter()
        .find(|setting| setting.key == "retention.event_days")
        .expect("the setting is listed");
    assert_eq!(
        (setting.value, setting.source),
        (
            serde_json::json!(30),
            piqueld_core::api::SettingSource::Configured
        )
    );
    for refused in [
        client
            .put_setting("retention.event_days", serde_json::json!(1))
            .await,
        client.reset_setting("retention.event_days").await,
    ] {
        let refused = refused.expect_err("the change is refused");
        let message = refused.to_string();
        assert!(message.contains("configuration file"), "{message}");
        let error = api_error(refused);
        assert_eq!(
            (error.status, error.code.as_str()),
            (409, "setting_configured")
        );
    }
    assert_eq!(store.settings().retention.event_days, 30);
}
