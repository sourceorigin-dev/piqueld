use super::super::sync::tests::{Fake, Fixture, NEW, OLD, Schedule};
use super::*;
use crate::github::WEBHOOK_PATH;
use tower::ServiceExt;

/// GitHub's `X-Hub-Signature-256` for `body` under `secret`.
fn sign(secret: &[u8], body: &[u8]) -> String {
    Signature::of(secret, body)
        .expect("the signature computes")
        .to_string()
}

/// Posts a push delivery to `router`.
async fn deliver(
    router: &axum::Router,
    path: &str,
    signature: Option<&str>,
    body: Vec<u8>,
) -> http::StatusCode {
    let mut request = http::Request::post(path).header("x-github-event", "push");
    if let Some(signature) = signature {
        request = request.header("x-hub-signature-256", signature);
    }
    router
        .clone()
        .oneshot(
            request
                .body(axum::body::Body::from(body))
                .expect("the request builds"),
        )
        .await
        .expect("the request is served")
        .status()
}

/// Connects a test GitHub App whose webhook deliveries are signed with `secret`.
async fn connect_app(fixture: &Fixture, secret: &str) {
    fixture
        .service
        .store
        .connect_github_app(
            piqueld_store::Actor::Daemon,
            piqueld_store::NewGithubApp {
                id: 7,
                slug: "piqueld-test".into(),
                name: "piqueld-test".into(),
                owner: piqueld_core::github::GithubLogin::parse("example")
                    .expect("the login is valid"),
                organization: false,
                private_key: "-----BEGIN PRIVATE KEY-----".to_owned().into(),
                webhook_secret: Some(secret.to_owned().into()),
            },
        )
        .await
        .expect("the GitHub App connects");
}

#[tokio::test]
async fn only_signed_pushes_to_the_repository_hint_sync_which_deploys_the_head_it_lists() {
    let fixture = Fixture::new("{mode='webhook'}").await;
    let production = fixture.production().await;
    let secret = "app secret";
    connect_app(&fixture, secret).await;
    let router = fixture.service.clone().webhook_router();
    let forged = "dddddddddddddddddddddddddddddddddddddddd";
    let push = |repository: &str| {
        format!(
            r#"{{"ref":"refs/heads/main","after":"{forged}","repository":{{"full_name":"{repository}"}}}}"#
        )
        .into_bytes()
    };
    let body = push("Example/notes");
    let valid = sign(secret.as_bytes(), &body);

    let wrong = sign(b"another secret", &body);
    assert_eq!(
        deliver(&router, WEBHOOK_PATH, Some(&wrong), body.clone()).await,
        http::StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        deliver(&router, WEBHOOK_PATH, None, body.clone()).await,
        http::StatusCode::UNAUTHORIZED
    );
    let oversized = vec![b' '; WEBHOOK_BODY_LIMIT + 1];
    let signed = sign(secret.as_bytes(), &oversized);
    assert_eq!(
        deliver(&router, WEBHOOK_PATH, Some(&signed), oversized).await,
        http::StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        deliver(&router, "/api/v1/applications", Some(&valid), body.clone()).await,
        http::StatusCode::NOT_FOUND
    );
    let lister = Fake::with(vec![("main", OLD)]);
    let mut schedule = Schedule::default();
    let start = tokio::time::Instant::now();
    fixture
        .service
        .sync_due(&lister, &mut schedule, start)
        .await;
    assert_eq!(lister.listings(), 1);
    let later = start + std::time::Duration::from_secs(3600);
    assert_eq!(
        fixture
            .service
            .receive_webhook(Some(&valid), false, &body)
            .await
            .expect("a signed non-push is acknowledged"),
        Delivery::Ignored
    );
    let other = push("example/other");
    assert_eq!(
        deliver(
            &router,
            WEBHOOK_PATH,
            Some(&sign(secret.as_bytes(), &other)),
            other
        )
        .await,
        http::StatusCode::NO_CONTENT
    );
    fixture
        .service
        .sync_due(&lister, &mut schedule, later)
        .await;
    assert_eq!(lister.listings(), 1);

    *lister.heads.lock() = Some(vec![("main", NEW)]);
    assert_eq!(
        deliver(&router, WEBHOOK_PATH, Some(&valid), body).await,
        http::StatusCode::NO_CONTENT
    );
    fixture
        .service
        .sync_due(&lister, &mut schedule, later)
        .await;
    assert_eq!(lister.listings(), 2);
    assert_eq!(
        fixture.synced(&production).await,
        vec![(NEW.to_owned(), "sync:webhook".to_owned())]
    );
}

#[tokio::test]
async fn pushes_do_not_hint_poll_mode_applications() {
    let fixture = Fixture::new("{mode='poll',interval_seconds=3600}").await;
    let production = fixture.production().await;
    let secret = "app secret";
    connect_app(&fixture, secret).await;
    let router = fixture.service.clone().webhook_router();
    let body = br#"{"ref":"refs/heads/main","repository":{"full_name":"Example/notes"}}"#.to_vec();
    let valid = sign(secret.as_bytes(), &body);
    let lister = Fake::with(vec![("main", OLD)]);
    let mut schedule = Schedule::default();
    let start = tokio::time::Instant::now();
    fixture
        .service
        .sync_due(&lister, &mut schedule, start)
        .await;
    assert_eq!(lister.listings(), 1);

    *lister.heads.lock() = Some(vec![("main", NEW)]);
    assert_eq!(
        deliver(&router, WEBHOOK_PATH, Some(&valid), body).await,
        http::StatusCode::NO_CONTENT
    );
    fixture
        .service
        .sync_due(
            &lister,
            &mut schedule,
            start + std::time::Duration::from_secs(60),
        )
        .await;
    assert_eq!(lister.listings(), 1);
    assert_eq!(
        fixture.synced(&production).await,
        Vec::<(String, String)>::new()
    );
}

/// The configuration file's app takes the place of the connected one: its
/// secret signs deliveries, the API can't change it, and disconnecting
/// deletes only the app connected before.
#[tokio::test]
async fn a_configured_app_takes_the_place_of_the_connected_one() {
    let mut fixture = Fixture::new("{mode='webhook'}").await;
    connect_app(&fixture, "stored secret").await;
    fixture
        .service
        .sources
        .github()
        .configure(piqueld_config::GithubAppConfig {
            id: 8,
            slug: "piqueld-configured".into(),
            owner: piqueld_core::github::GithubLogin::parse("example").expect("the login is valid"),
            organization: true,
            private_key: "-----BEGIN PRIVATE KEY-----".into(),
            webhook_secret: Some("configured secret".into()),
        });
    fixture.service.github_app = fixture.service.github_app.clone().pinned_by(Some(()));
    let service = &fixture.service;
    let router = service.clone().webhook_router();
    let body = br#"{"zen":"ping"}"#.to_vec();
    for (secret, status) in [
        ("stored secret", http::StatusCode::UNAUTHORIZED),
        ("configured secret", http::StatusCode::NO_CONTENT),
    ] {
        let signature = sign(secret.as_bytes(), &body);
        let delivered = deliver(&router, WEBHOOK_PATH, Some(&signature), body.clone()).await;
        assert_eq!(delivered, status, "{secret}");
    }
    let status = service.github().await.expect("the status reads");
    assert_eq!(status.app.map(|app| app.id), Some(8));
    assert_eq!(status.source, piqueld_core::api::SettingSource::Configured);
    assert!(status.overrides_stored);
    assert!(matches!(
        service
            .disable_github_webhook(piqueld_store::Actor::Daemon)
            .await,
        Err(ApplicationError::IntegrationPinned(_))
    ));
    let deleted = (service
        .disconnect_github_app(piqueld_store::Actor::Daemon)
        .await)
        .expect("the connected app is deleted");
    assert_eq!(deleted.id, 7);
    let status = service.github().await.expect("the status reads");
    assert_eq!(status.app.map(|app| app.id), Some(8));
    assert!(!status.overrides_stored);
}
