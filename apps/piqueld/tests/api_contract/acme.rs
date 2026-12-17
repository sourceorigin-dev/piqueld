//! The ACME account settings, saved over the API field by field, unless the
//! configuration file pins the field.
use super::*;
use piqueld_client::system::{AcmeSettings, SettingSource};

/// An email saved alone leaves the directory at its default, invalid
/// settings are refused before saving, and resetting forgets them.
#[tokio::test]
async fn acme_settings_are_saved_checked_and_reset() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let config = DaemonConfig::default();
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let server = Server::tcp(state.with_configuration(&config).router(FakeAuth)).await;
    let client = server.client();

    let before = client.acme_account().await.expect("the account reads");
    let email = AcmeSettings {
        email: Some("admin@example.com".into()),
        ..before.settings()
    };
    assert_eq!(
        (before.directory_source, before.email, before.email_source),
        (SettingSource::Default, None, SettingSource::Default)
    );

    let saved = client
        .set_acme_account(&email)
        .await
        .expect("the email is saved");
    assert_eq!(
        (
            saved.directory_source,
            saved.email.as_deref(),
            saved.email_source
        ),
        (
            SettingSource::Default,
            Some("admin@example.com"),
            SettingSource::Changed
        )
    );

    for invalid in [
        AcmeSettings {
            directory: Some("http://acme.example.com/directory".into()),
            email: None,
        },
        AcmeSettings {
            directory: None,
            email: Some("not an email".into()),
        },
    ] {
        let error = api_error(
            client
                .set_acme_account(&invalid)
                .await
                .expect_err("the settings are invalid"),
        );
        assert_eq!(
            (error.status, error.code.as_str()),
            (400, "acme_settings_invalid")
        );
    }
    assert_eq!(
        store.acme_settings().await.expect("the store reads"),
        Some(email)
    );

    let reset = client
        .reset_acme_account()
        .await
        .expect("the settings reset");
    assert_eq!(
        (reset.email, reset.email_source),
        (None, SettingSource::Default)
    );
}

/// A field the configuration file sets can't be changed, and keeps the
/// value saved under it, while the other can.
#[tokio::test]
async fn pinned_acme_fields_are_refused() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let store = open_store(&temp).await;
    let saved_email = AcmeSettings {
        directory: None,
        email: Some("old@example.com".into()),
    };
    store
        .set_acme_settings(Daemon.into(), Some(&saved_email))
        .await
        .expect("the settings are stored");
    let mut config = DaemonConfig::default();
    config.ingress.acme.email = Some(String::new());
    let (_runtime, state) = contract_state(&temp, Arc::clone(&store), &config).await;
    let server = Server::tcp(state.with_configuration(&config).router(FakeAuth)).await;
    let client = server.client();

    let pinned = client.acme_account().await.expect("the account reads");
    assert_eq!(
        (pinned.email, pinned.email_source, pinned.overridden),
        (None, SettingSource::Configured, Some(saved_email))
    );
    let error = api_error(
        client
            .set_acme_account(&AcmeSettings {
                directory: None,
                email: Some("admin@example.com".into()),
            })
            .await
            .expect_err("the email is pinned"),
    );
    assert_eq!(
        (error.status, error.code.as_str()),
        (409, "integration_pinned")
    );
    let staging = "https://acme-staging-v02.api.letsencrypt.org/directory";
    let saved = client
        .set_acme_account(&AcmeSettings {
            directory: Some(staging.into()),
            email: None,
        })
        .await
        .expect("the directory isn't pinned");
    assert_eq!(
        (saved.directory.as_str(), saved.directory_source),
        (staging, SettingSource::Changed)
    );
    assert_eq!(
        store.acme_settings().await.expect("the store reads"),
        Some(AcmeSettings {
            directory: Some(staging.into()),
            email: Some("old@example.com".into()),
        }),
        "the email saved under the pin stays"
    );
}
