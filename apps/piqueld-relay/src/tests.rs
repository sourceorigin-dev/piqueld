use super::*;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt as _;
use parking_lot::Mutex;
use piqueld_core::push::{Credential, DeviceAlert, Platform, ProviderToken, RelayErrorCode, paths};
use serde_json::{Value, json};
use sqlx::sqlite::SqlitePoolOptions;
use std::sync::atomic::{AtomicBool, Ordering};
use tower::ServiceExt as _;

/// A provider that records what it is handed, and answers that the token is
/// unregistered while `unregistered` is set.
#[derive(Default)]
struct Recorder {
    alerts: Mutex<Vec<(Platform, String, DeviceAlert)>>,
    unregistered: AtomicBool,
    unavailable: AtomicBool,
}

#[async_trait::async_trait]
impl Provider for Recorder {
    async fn deliver(
        &self,
        platform: Platform,
        token: &ProviderToken,
        alert: &DeviceAlert,
    ) -> Result<Delivered, ProviderError> {
        if self.unregistered.load(Ordering::SeqCst) {
            return Ok(Delivered::Unregistered);
        }
        self.alerts
            .lock()
            .push((platform, token.as_str().to_owned(), alert.clone()));
        if self.unavailable.load(Ordering::SeqCst) {
            return Err(ProviderError::Unconfigured(platform));
        }
        Ok(Delivered::Accepted)
    }
}

/// A relay on a throwaway in-memory database, and its routes.
struct Fixture {
    relay: Relay,
    router: axum::Router,
    recorder: Arc<Recorder>,
}

impl Fixture {
    async fn new() -> Self {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("an in-memory database");
        sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&pool)
            .await
            .expect("foreign keys on");
        let recorder = Arc::new(Recorder::default());
        let relay = Relay::open(pool, recorder.clone())
            .await
            .expect("the relay opens");
        Self {
            router: relay.clone().router(),
            relay,
            recorder,
        }
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        credential: Option<&Credential>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(credential) = credential {
            request = request.header(header::AUTHORIZATION, credential.authorization());
        }
        let request = match body {
            Some(body) => request
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string())),
            None => request.body(Body::empty()),
        }
        .expect("a request");
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("an answer");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("a body")
            .to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn enroll(&self) -> Credential {
        let (status, body) = self
            .call(Method::POST, paths::INSTALLATIONS, None, None)
            .await;
        assert_eq!(status, StatusCode::CREATED);
        serde_json::from_value(body).expect("a credential")
    }

    async fn subscribe(&self, credential: &Credential, profile: &str) -> String {
        let (status, body) = self
            .call(
                Method::POST,
                paths::SUBSCRIPTIONS,
                Some(credential),
                Some(json!({"profile": profile, "platform": "apns", "token": "ab".repeat(32)})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["id"].as_str().expect("an ID").to_owned()
    }

    async fn alert(&self, credential: &Credential, subscription: &str) -> (StatusCode, Value) {
        self.call(
            Method::POST,
            &alerts(subscription),
            Some(credential),
            Some(json!({"category": "deployment_failed"})),
        )
        .await
    }
}

fn alerts(subscription: &str) -> String {
    paths::SUBSCRIPTION_ALERTS.replace("{subscription}", subscription)
}

fn subscription_path(subscription: &str) -> String {
    paths::SUBSCRIPTION.replace("{subscription}", subscription)
}

const PROFILE: &str = "profile-key-0123456789";

#[tokio::test]
async fn an_installation_alerts_only_its_own_subscriptions() {
    let relay = Fixture::new().await;
    let owner = relay.enroll().await;
    let other = relay.enroll().await;
    assert_ne!(owner.installation, other.installation);
    let subscription = relay.subscribe(&owner, PROFILE).await;
    assert_eq!(
        relay.subscribe(&owner, PROFILE).await,
        subscription,
        "a profile has one subscription"
    );

    let (status, body) = relay.alert(&other, &subscription).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], RelayErrorCode::NotFound.as_str());
    let token = json!({"token": "cd".repeat(32)});
    let path = format!("{}/token", subscription_path(&subscription));
    let (status, _) = relay
        .call(Method::PUT, &path, Some(&other), Some(token.clone()))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = relay
        .call(
            Method::DELETE,
            &subscription_path(&subscription),
            Some(&other),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = relay
        .call(Method::GET, paths::SUBSCRIPTIONS, Some(&other), None)
        .await;
    assert_eq!(status, StatusCode::OK);

    let forged = Credential {
        installation: owner.installation.clone(),
        secret: other.secret.clone(),
    };
    for credential in [None, Some(&forged)] {
        let (status, body) = relay
            .call(
                Method::POST,
                &alerts(&subscription),
                credential,
                Some(json!({"category": "test"})),
            )
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["code"], RelayErrorCode::Unauthorized.as_str());
    }
    let (status, _) = relay
        .call(
            Method::POST,
            &alerts(&subscription),
            Some(&owner),
            Some(json!({"category": "test", "message": "main failed"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "alerts take no free text");
    assert!(relay.recorder.alerts.lock().is_empty());

    let (status, _) = relay
        .call(Method::PUT, &path, Some(&owner), Some(token))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = relay.alert(&owner, &subscription).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(
        serde_json::to_value(&*relay.recorder.alerts.lock()).expect("JSON"),
        json!([["apns", "cd".repeat(32), {"profile": PROFILE, "category": "deployment_failed"}]])
    );
}

#[tokio::test]
async fn a_rotated_secret_retires_the_previous_once_used() {
    let relay = Fixture::new().await;
    let previous = relay.enroll().await;
    let (status, body) = relay
        .call(
            Method::POST,
            paths::INSTALLATION_SECRET,
            Some(&previous),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let rotated = Credential {
        installation: previous.installation.clone(),
        secret: serde_json::from_value(body["secret"].clone()).expect("a secret"),
    };
    let list = |credential| relay.call(Method::GET, paths::SUBSCRIPTIONS, Some(credential), None);
    assert_eq!(
        list(&previous).await.0,
        StatusCode::OK,
        "until the new one is used"
    );
    assert_eq!(list(&rotated).await.0, StatusCode::OK);
    assert_eq!(list(&previous).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn enrolling_again_revives_no_subscription() {
    let relay = Fixture::new().await;
    let removed = relay.enroll().await;
    let subscription = relay.subscribe(&removed, PROFILE).await;
    let (status, _) = relay
        .call(Method::DELETE, paths::INSTALLATION, Some(&removed), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        relay.alert(&removed, &subscription).await.0,
        StatusCode::UNAUTHORIZED
    );

    let enrolled = relay.enroll().await;
    assert_ne!(enrolled.installation, removed.installation);
    assert_eq!(
        relay.alert(&enrolled, &subscription).await.0,
        StatusCode::NOT_FOUND
    );
    let (_, listed) = relay
        .call(Method::GET, paths::SUBSCRIPTIONS, Some(&enrolled), None)
        .await;
    assert_eq!(listed, json!([]));
    let held: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscriptions")
        .fetch_one(&relay.relay.pool)
        .await
        .expect("a count");
    assert_eq!(held, 0, "the relay keeps no removed subscription");
}

#[tokio::test]
async fn idle_installations_are_pruned() {
    let relay = Fixture::new().await;
    let idle = relay.enroll().await;
    relay.subscribe(&idle, PROFILE).await;
    assert_eq!(relay.relay.prune().await.expect("a prune"), 0);
    assert_eq!(
        relay
            .relay
            .remove_idle(storage::now_ms() + 1)
            .await
            .expect("a prune"),
        1
    );
    let (status, _) = relay
        .call(Method::GET, paths::SUBSCRIPTIONS, Some(&idle), None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn requests_beyond_the_limit_are_refused() {
    let relay = Fixture::new().await;
    let busy = relay.enroll().await;
    for _ in 0..INSTALLATION_REQUESTS {
        let (status, _) = relay
            .call(Method::GET, paths::SUBSCRIPTIONS, Some(&busy), None)
            .await;
        assert_eq!(status, StatusCode::OK);
    }
    let response = relay
        .router
        .clone()
        .oneshot(
            Request::get(paths::SUBSCRIPTIONS)
                .header(header::AUTHORIZATION, busy.authorization())
                .body(Body::empty())
                .expect("a request"),
        )
        .await
        .expect("an answer");
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(response.headers().contains_key(header::RETRY_AFTER));
    let quiet = relay.enroll().await;
    let (status, _) = relay
        .call(Method::GET, paths::SUBSCRIPTIONS, Some(&quiet), None)
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn an_unregistered_token_removes_its_subscription() {
    let relay = Fixture::new().await;
    let credential = relay.enroll().await;
    let subscription = relay.subscribe(&credential, PROFILE).await;
    relay.recorder.unregistered.store(true, Ordering::SeqCst);
    let (status, body) = relay.alert(&credential, &subscription).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(body["code"], RelayErrorCode::Unregistered.as_str());
    assert_eq!(
        relay.alert(&credential, &subscription).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn stale_check_ins_cannot_delay_an_outage_recover_it_or_rearm_a_paused_installation() {
    use piqueld_core::push::{AlertCategory, Heartbeat};
    let fixture = Fixture::new().await;
    let relay = &fixture.relay;
    let owner = fixture.enroll().await;
    let other = fixture.enroll().await;
    let id = &owner.installation;
    let mut signal = Heartbeat {
        sequence: 2,
        misses: Some(3),
        subscriptions: vec![
            fixture
                .subscribe(&owner, PROFILE)
                .await
                .parse()
                .expect("a subscription"),
            fixture
                .subscribe(&other, PROFILE)
                .await
                .parse()
                .expect("another installation"),
        ],
    };
    assert!(relay.record_heartbeat(id, &signal, 0).await.expect("first"));
    assert!(
        !relay
            .record_heartbeat(id, &signal, 100_000)
            .await
            .expect("duplicate")
    );
    for now in [60_000, 120_000, 179_999] {
        relay.check_heartbeats(now).await.expect("not due");
    }
    assert!(fixture.recorder.alerts.lock().is_empty());
    relay.check_heartbeats(180_000).await.expect("three misses");
    signal.sequence = 1;
    assert!(
        !relay
            .record_heartbeat(id, &signal, 200_000)
            .await
            .expect("late")
    );
    relay
        .check_heartbeats(240_000)
        .await
        .expect("still missing");
    let categories = || {
        fixture
            .recorder
            .alerts
            .lock()
            .iter()
            .map(|(_, _, alert)| alert.category)
            .collect::<Vec<_>>()
    };
    assert_eq!(categories(), [AlertCategory::HeartbeatMissed]);
    signal.sequence = 3;
    signal.misses = None;
    assert!(
        relay
            .record_heartbeat(id, &signal, 250_000)
            .await
            .expect("disarm")
    );
    signal.sequence = 2;
    signal.misses = Some(2);
    assert!(
        !relay
            .record_heartbeat(id, &signal, 260_000)
            .await
            .expect("stale")
    );
    relay.check_heartbeats(500_000).await.expect("disarmed");
    assert_eq!(categories(), [AlertCategory::HeartbeatMissed]);
    signal.sequence = 4;
    assert!(
        relay
            .record_heartbeat(id, &signal, 600_000)
            .await
            .expect("resume")
    );
    relay
        .check_heartbeats(719_999)
        .await
        .expect("before the new threshold");
    assert_eq!(categories(), [AlertCategory::HeartbeatMissed]);
    fixture.recorder.unavailable.store(true, Ordering::SeqCst);
    for now in [720_000, 725_000, 780_000, 840_000, 900_000, 1_000_000] {
        relay.check_heartbeats(now).await.expect("bounded attempts");
    }
    assert_eq!(categories(), [AlertCategory::HeartbeatMissed; 4]);
}
