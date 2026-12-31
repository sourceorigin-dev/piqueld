use super::*;
use piqueld_core::push::{
    AlertCategory, AllowPhoneAlerts, DeviceAlert, PhoneAlerts, Platform, ProviderToken, paths,
};
use piqueld_core::settings::PushSettings;
use piqueld_relay::{Delivered, Provider, ProviderError};
use piqueld_store::{Actor, Caller};
use serde_json::json;
use sqlx::sqlite::SqlitePoolOptions;
use std::collections::HashMap;
use std::sync::Arc;

/// A push provider that records what it delivers, and answers for a token of
/// zeros that its phone no longer has the app.
#[derive(Default)]
struct Phones(parking_lot::Mutex<Vec<(String, DeviceAlert)>>);

#[async_trait::async_trait]
impl Provider for Phones {
    async fn deliver(
        &self,
        _platform: Platform,
        token: &ProviderToken,
        alert: &DeviceAlert,
    ) -> Result<Delivered, ProviderError> {
        if token.as_str().bytes().all(|byte| byte == b'0') {
            return Ok(Delivered::Unregistered);
        }
        let delivery = (token.as_str().to_owned(), alert.clone());
        self.0.lock().push(delivery);
        Ok(Delivered::Accepted)
    }
}

/// A relay on a throwaway in-memory database, served on a loopback port.
struct Relay {
    url: String,
    pool: sqlx::SqlitePool,
    phones: Arc<Phones>,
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
        let phones = Arc::new(Phones::default());
        let relay = piqueld_relay::Relay::open(pool.clone(), phones.clone())
            .await
            .expect("the relay opens");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let url = format!("http://{}", listener.local_addr().expect("an address"));
        tokio::spawn(async move { axum::serve(listener, relay.router()).await });
        Self { url, pool, phones }
    }

    async fn installations(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT id FROM installations ORDER BY id")
            .fetch_all(&self.pool)
            .await
            .expect("the installations")
    }

    /// The phones subscribed, by their tokens.
    async fn tokens(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT token FROM subscriptions ORDER BY token")
            .fetch_all(&self.pool)
            .await
            .expect("the subscriptions")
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
    let retired = store.retired_push_installations().await;
    assert!(retired.expect("the store reads").is_empty());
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

/// Runs `sql` against the store in `directory`.
async fn execute(directory: &tempfile::TempDir, sql: &str) {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(directory.path().join("db"))
        .foreign_keys(true);
    let mut connection = sqlx::ConnectOptions::connect(&options)
        .await
        .expect("the database opens");
    sqlx::raw_sql(sql)
        .execute(&mut connection)
        .await
        .expect("the statement executes");
}

/// Signs `name` in with a session of its name, whose account holds `grants`,
/// permissions as `(permission, application)` SQL values.
async fn sign_in(directory: &tempfile::TempDir, name: &str, grants: &[&str]) {
    let account = format!(
        "INSERT INTO auth_users(id,username,display_name,created_at) VALUES('{name}','{name}','',1);
         INSERT INTO auth_credentials(id,user_id,secret_hash,kind,name,created_at,last_used_at)
         VALUES('{name}','{name}','{name}','cli','piqueld-mobile',1,1);"
    );
    execute(directory, &account).await;
    for grant in grants {
        let grant = format!(
            "INSERT INTO auth_grants(user_id,permission,application_id) VALUES('{name}',{grant});"
        );
        execute(directory, &grant).await;
    }
}

/// Records an incident of `category`, of the application `app` or, without
/// one, of the daemon.
async fn incident(directory: &tempfile::TempDir, category: &str, app: Option<&str>) {
    let (scope, app) = app.map_or(("daemon", "NULL".to_owned()), |app| {
        ("application", format!("'{app}'"))
    });
    let now = piqueld_store::now_ms();
    execute(
        directory,
        &format!(
            "INSERT INTO events(scope,application_id,kind,created_at_ms) VALUES('{scope}',{app},'diagnostic',{now});
             INSERT INTO incidents(event_id,category) VALUES(last_insert_rowid(),'{category}');"
        ),
    )
    .await;
}

fn session(name: &str) -> Caller<'_> {
    Caller {
        credential_id: name,
        user_id: name,
    }
}

fn phone(token: &str) -> AllowPhoneAlerts {
    AllowPhoneAlerts {
        platform: Platform::Apns,
        token: token.repeat(64).parse().expect("a token"),
        profile: None,
    }
}

#[tokio::test]
async fn phones_are_alerted_only_of_what_their_session_may_read_now() {
    let relay = Relay::serve().await;
    let (directory, store) = Store::temporary().await;
    let push = Push::new(&relay.url).expect("a client");
    sign_in(
        &directory,
        "admin",
        &["'events:read',NULL", "'system:read',NULL"],
    )
    .await;
    sign_in(&directory, "guest", &["'system:read',NULL"]).await;

    let refused = push
        .allow_phone(&store, session("admin").into(), phone("a"))
        .await;
    assert!(matches!(refused, Err(PushError::Unregistered)));
    set_enabled(&store, true).await;
    push.step(&store).await.expect("a step");
    incident(&directory, "daemon_failures", None).await;
    let mut profiles = Vec::new();
    for (name, token) in [("admin", "a"), ("guest", "b")] {
        let allowed = push
            .allow_phone(&store, session(name).into(), phone(token))
            .await
            .expect("the phone is allowed");
        profiles.push(allowed.profile.expect("a profile key"));
    }
    let now = piqueld_store::now_ms();
    execute(
        &directory,
        &format!(
            "INSERT INTO events(scope,kind,created_at_ms) VALUES('daemon','diagnostic',{now}-60000);
             INSERT INTO incidents(event_id,category) VALUES(last_insert_rowid(),'daemon_failures');
             INSERT INTO events(scope,application_id,environment_id,kind,created_at_ms)
             VALUES('application','blog','deleted-preview','operation_failed',{now});
             INSERT INTO incidents(event_id,category) VALUES(last_insert_rowid(),'deployment_failures');"
        ),
    )
    .await;
    push.send_due(&store, &mut HashMap::new())
        .await
        .expect("alerts");
    assert_eq!(
        relay.phones.0.lock().len(),
        0,
        "nothing from before, however late it is noticed, or of a preview"
    );

    let replaced = push
        .allow_phone(&store, session("admin").into(), phone("c"))
        .await
        .expect("the token is replaced");
    assert_eq!(replaced.profile.as_ref(), Some(&profiles[0]));
    incident(&directory, "deployment_failures", Some("blog")).await;
    incident(&directory, "deployment_succeeded", Some("blog")).await;
    incident(&directory, "recovery", None).await;
    execute(&directory, "DELETE FROM auth_grants WHERE user_id='guest'").await;
    for _ in 0..3 {
        push.send_due(&store, &mut HashMap::new())
            .await
            .expect("alerts");
    }
    let sent = std::mem::take(&mut *relay.phones.0.lock());
    let expected = [AlertCategory::DeploymentFailed, AlertCategory::Recovered].map(|category| {
        let profile = profiles[0].clone();
        ("c".repeat(64), DeviceAlert { profile, category })
    });
    assert_eq!(sent, expected);
}

#[tokio::test]
async fn a_phone_is_forgotten_with_its_session_or_its_app() {
    let relay = Relay::serve().await;
    let (directory, store) = Store::temporary().await;
    let push = Push::new(&relay.url).expect("a client");
    set_enabled(&store, true).await;
    push.step(&store).await.expect("a step");
    let mut profiles = Vec::new();
    for (name, token) in [("signed-out", "a"), ("stopped", "b"), ("deleted", "0")] {
        sign_in(&directory, name, &["'system:read',NULL"]).await;
        let allowed = push
            .allow_phone(&store, session(name).into(), phone(token))
            .await;
        profiles.push(allowed.expect("the phone is allowed").profile);
    }
    let off = PhoneAlerts {
        available: true,
        profile: None,
    };

    let stopped = push.stop_phone(&store, session("stopped").into()).await;
    assert_eq!(stopped.expect("the alerts stop"), off);
    let late = AllowPhoneAlerts {
        profile: profiles[1].clone(),
        ..phone("c")
    };
    let refreshed = push
        .allow_phone(&store, session("stopped").into(), late)
        .await;
    assert_eq!(refreshed.expect("the refresh is ignored"), off);
    let tested = push.test_phone(&store, session("deleted")).await;
    assert_eq!(tested.expect("the relay answers"), off);
    let again = push.test_phone(&store, session("deleted")).await;
    assert!(matches!(again, Err(PushError::PhoneOff)));
    execute(
        &directory,
        "DELETE FROM auth_credentials WHERE id='signed-out'",
    )
    .await;
    incident(&directory, "daemon_failures", None).await;
    push.send_due(&store, &mut HashMap::new())
        .await
        .expect("alerts");
    assert_eq!(relay.phones.0.lock().len(), 0);
    assert_eq!(relay.tokens().await, ["a".repeat(64)]);
    push.step(&store).await.expect("a step");
    assert_eq!(relay.tokens().await, Vec::<String>::new());
}
