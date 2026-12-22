use super::*;
use piqueld_core::push::{Subscription, paths};
use piqueld_core::settings::PushSettings;
use piqueld_store::Actor;
use serde_json::json;
use sqlx::sqlite::SqlitePoolOptions;
use std::sync::Arc;

/// A relay on a throwaway in-memory database, served on a loopback port.
struct Relay {
    url: String,
    pool: sqlx::SqlitePool,
}

impl Relay {
    async fn serve() -> Self {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("an in-memory database");
        sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&pool)
            .await
            .expect("foreign keys on");
        let relay = piqueld_relay::Relay::open(pool.clone(), Arc::new(piqueld_relay::Unconfigured))
            .await
            .expect("the relay opens");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let url = format!("http://{}", listener.local_addr().expect("an address"));
        tokio::spawn(async move { axum::serve(listener, relay.router()).await });
        Self { url, pool }
    }

    async fn installations(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT id FROM installations ORDER BY id")
            .fetch_all(&self.pool)
            .await
            .expect("the installations")
    }

    async fn subscriptions(&self, credential: &Credential) -> reqwest::Response {
        reqwest::Client::new()
            .get(format!("{}{}", self.url, paths::SUBSCRIPTIONS))
            .header(reqwest::header::AUTHORIZATION, credential.authorization())
            .send()
            .await
            .expect("an answer")
    }
}

async fn installation(store: &Store) -> Credential {
    store
        .push_enrollment()
        .await
        .expect("the store reads")
        .expect("a registration")
        .credential
}

async fn set_enabled(store: &Store, enabled: bool) {
    store
        .set_setting(Actor::Daemon, PushSettings::ENABLED, Some(json!(enabled)))
        .await
        .expect("the setting changes");
}

#[tokio::test]
async fn disabling_and_enabling_again_revives_no_subscription() {
    let relay = Relay::serve().await;
    let directory = tempfile::tempdir().expect("a directory");
    let store = Store::open_unsynced(directory.path().join("db"))
        .await
        .expect("the store opens");
    let push = Push::new(&relay.url).expect("a client");

    push.step(&store).await.expect("a step");
    assert_eq!(push.state(), PushState::Off);
    assert_eq!(
        relay.installations().await,
        Vec::<String>::new(),
        "off sends nothing"
    );

    set_enabled(&store, true).await;
    push.step(&store).await.expect("a step");
    assert!(matches!(push.state(), PushState::Registered { .. }));
    let first = installation(&store).await;
    assert_eq!(
        relay.installations().await,
        [first.installation.to_string()]
    );
    let subscribed = reqwest::Client::new()
        .post(format!("{}{}", relay.url, paths::SUBSCRIPTIONS))
        .header(reqwest::header::AUTHORIZATION, first.authorization())
        .json(&json!({"profile": "profile-key-0123456789", "platform": "apns", "token": "ab".repeat(32)}))
        .send()
        .await
        .expect("an answer");
    assert!(subscribed.status().is_success());

    set_enabled(&store, false).await;
    set_enabled(&store, true).await;
    push.step(&store).await.expect("a step");
    let second = installation(&store).await;
    assert_ne!(second.installation, first.installation);
    assert_eq!(
        relay.installations().await,
        [second.installation.to_string()]
    );
    assert_eq!(
        relay.subscriptions(&first).await.status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    let listed: Vec<Subscription> = relay
        .subscriptions(&second)
        .await
        .json()
        .await
        .expect("a list");
    assert_eq!(listed, []);

    set_enabled(&store, false).await;
    push.step(&store).await.expect("a step");
    assert_eq!(push.state(), PushState::Off);
    assert_eq!(relay.installations().await, Vec::<String>::new());
    assert_eq!(
        store
            .retired_push_installations()
            .await
            .expect("the store reads"),
        []
    );
}

#[tokio::test]
async fn a_registration_rotates_and_is_replaced_once_forgotten() {
    let relay = Relay::serve().await;
    let directory = tempfile::tempdir().expect("a directory");
    let store = Store::open_unsynced(directory.path().join("db"))
        .await
        .expect("the store opens");
    set_enabled(&store, true).await;
    let push = Push::new(&relay.url).expect("a client");
    push.step(&store).await.expect("a step");
    let first = installation(&store).await;
    store
        .expire_push_secret(&first.installation)
        .await
        .expect("the secret expires");
    push.step(&store).await.expect("a step");
    let rotated = installation(&store).await;
    assert_eq!(rotated.installation, first.installation);
    assert_eq!(
        relay.subscriptions(&first).await.status(),
        reqwest::StatusCode::UNAUTHORIZED,
        "the previous secret is retired"
    );

    sqlx::query("DELETE FROM installations")
        .execute(&relay.pool)
        .await
        .expect("the relay forgets");
    push.step(&store).await.expect("a step");
    let replaced = installation(&store).await.installation;
    assert_ne!(replaced, first.installation);
    assert_eq!(relay.installations().await, [replaced.to_string()]);
}

#[tokio::test]
async fn another_relay_gets_its_own_registration_though_the_old_fails() {
    let (old, new) = (Relay::serve().await, Relay::serve().await);
    let directory = tempfile::tempdir().expect("a directory");
    let store = Store::open_unsynced(directory.path().join("db"))
        .await
        .expect("the store opens");
    set_enabled(&store, true).await;
    let push = Push::new(&old.url).expect("a client");
    push.step(&store).await.expect("a step");
    let first = installation(&store).await;

    let moved = push.configured(&new.url);
    moved.step(&store).await.expect("a step");
    let second = installation(&store).await;
    assert_ne!(second.installation, first.installation);
    assert_eq!(new.installations().await, [second.installation.to_string()]);
    assert_eq!(old.installations().await, Vec::<String>::new());

    store
        .save_push_enrollment("http://127.0.0.1:1", &first)
        .await
        .expect("the store saves");
    assert!(moved.step(&store).await.is_err());
    let third = installation(&store).await;
    assert_eq!(new.installations().await, [third.installation.to_string()]);
}
