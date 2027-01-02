//! Phone alerts from end to end: real daemon processes and the push relay on
//! loopback ports, with [`Phones`] in place of Apple. Nothing leaves the
//! machine, and no Docker Engine is used: a socket that stops answering is the
//! failure.

use crate::{poll, sqlite};
use axum::extract::Request;
use axum::http::{StatusCode, Uri};
use axum::middleware::Next;
use axum::response::IntoResponse as _;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use piqueld_core::push::{AlertCategory, DeviceAlert, Platform, ProviderToken};
use piqueld_relay::{Delivered, Provider, ProviderError};
use reqwest::Method;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::net::SocketAddr;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio_util::sync::CancellationToken;

/// How long anything may take: the daemon retries the relay after a minute.
const PATIENCE: Duration = Duration::from_mins(3);

/// Waits until `check` returns `Some`.
async fn until<T>(what: &str, check: impl AsyncFnMut() -> Option<T>) -> T {
    poll::eventually(PATIENCE, Duration::from_millis(200), check)
        .await
        .unwrap_or_else(|| panic!("{what} takes too long"))
}

/// The phones, which keep what they receive. A token of zeros is of a phone
/// that no longer has the app.
#[derive(Default)]
struct Phones(parking_lot::Mutex<Vec<(String, DeviceAlert)>>);

impl Phones {
    /// Takes what arrived, sorted, once it is at least `count` alerts.
    async fn receive(&self, count: usize) -> Vec<(String, String, AlertCategory)> {
        until("an alert", async || {
            let mut received = self.0.lock();
            (received.len() >= count).then(|| {
                let mut alerts: Vec<_> = received
                    .drain(..)
                    .map(|(token, alert)| {
                        let profile = alert.profile.as_str().to_owned();
                        (token, profile, alert.category)
                    })
                    .collect();
                alerts.sort_by(|a, b| a.1.cmp(&b.1));
                alerts
            })
        })
        .await
    }
}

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

/// A server that ends with its connections when stopped.
struct Serving(CancellationToken, tokio::task::JoinHandle<()>);

impl Serving {
    fn start<L>(listener: L, router: axum::Router) -> Self
    where
        L: axum::serve::Listener,
        L::Addr: std::fmt::Debug,
    {
        let stop = CancellationToken::new();
        let stopped = stop.clone().cancelled_owned();
        let served = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(stopped)
                .await
                .expect("the server runs");
        });
        Self(stop, served)
    }

    async fn stop(self) {
        self.0.cancel();
        self.1.await.expect("the server stops");
    }
}

/// A relay with a throwaway database.
struct Relay {
    address: SocketAddr,
    pool: sqlx::SqlitePool,
    phones: Arc<Phones>,
    /// How many requests it got.
    requests: Arc<AtomicUsize>,
    /// Whether it is down: its proxy then answers every request 503.
    down: Arc<AtomicBool>,
}

impl Relay {
    async fn start() -> Self {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .in_memory(true)
            .foreign_keys(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("an in-memory database");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a free port");
        let relay = Self {
            address: listener.local_addr().expect("an address"),
            pool,
            phones: Arc::default(),
            requests: Arc::default(),
            down: Arc::default(),
        };
        let (requests, down) = (Arc::clone(&relay.requests), Arc::clone(&relay.down));
        let proxy = move |request: Request, next: Next| {
            requests.fetch_add(1, Ordering::Relaxed);
            let up = !down.load(Ordering::Relaxed);
            async move {
                if up {
                    next.run(request).await
                } else {
                    StatusCode::SERVICE_UNAVAILABLE.into_response()
                }
            }
        };
        let router = relay
            .open()
            .await
            .router()
            .layer(axum::middleware::from_fn(proxy));
        Serving::start(listener, router);
        relay
    }

    /// Reopens the relay on the same database and provider.
    async fn open(&self) -> piqueld_relay::Relay {
        piqueld_relay::Relay::open(self.pool.clone(), self.phones.clone())
            .await
            .expect("the relay opens")
    }

    /// The latest sequence and its deadline, if armed.
    async fn heartbeat(&self) -> Option<(i64, Option<i64>)> {
        sqlx::query_as("SELECT sequence,deadline_ms FROM heartbeats")
            .fetch_optional(&self.pool)
            .await
            .expect("the heartbeat reads")
    }

    /// Waits for a newer heartbeat with the requested monitoring state.
    async fn changed(&self, after: i64, armed: bool) -> (i64, Option<i64>) {
        until("the heartbeat change", async || {
            self.heartbeat()
                .await
                .filter(|(seq, deadline)| *seq > after && deadline.is_some() == armed)
        })
        .await
    }

    /// How many installations and subscriptions it holds.
    async fn held(&self) -> (i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM installations), (SELECT COUNT(*) FROM subscriptions)",
        )
        .fetch_one(&self.pool)
        .await
        .expect("the relay's database reads")
    }
}

/// A `piqueld` process with its own state, called over its Unix socket.
struct Daemon {
    process: tokio::process::Child,
    log: tokio::sync::mpsc::UnboundedReceiver<String>,
    client: reqwest::Client,
    database: PathBuf,
}

impl Daemon {
    /// Starts a daemon in the new directory `path`, which finds Docker at
    /// `docker` and its relay at `relay`, neither of which needs to answer.
    async fn start(path: &Path, docker: &Path, relay: &Relay) -> Self {
        let runtime = path.join("run");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&runtime)
            .expect("the runtime directory is created");
        let config = path.join("config.toml");
        let state = path.join("state");
        std::fs::write(
            &config,
            format!(
                "[server]\ndata_dir='{}'\nruntime_dir='{}'\n[docker]\nsocket='{}'\n[push]\nrelay_url='http://{}'\n[settings.updates]\ncheck=false\n",
                state.display(),
                runtime.display(),
                docker.display(),
                relay.address,
            ),
        )
        .expect("the configuration is written");
        let mut process = tokio::process::Command::new(env!("CARGO_BIN_EXE_piqueld"))
            .arg("--config")
            .arg(&config)
            .env("RUST_LOG", "info")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("piqueld starts");
        let stdout = process.stdout.take().expect("its output is piped");
        let (lines, log) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut output = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = output.next_line().await {
                if lines.send(line).is_err() {
                    return;
                }
            }
        });
        let mut daemon = Self {
            process,
            log,
            client: reqwest::Client::builder()
                .unix_socket(runtime.join("piqueld.sock"))
                .build()
                .expect("a client"),
            database: piqueld_config::DaemonConfig::load(&config)
                .expect("the configuration loads")
                .server
                .database_path(),
        };
        daemon.logs("HTTP API listening").await;
        daemon
    }

    /// Stops this process, leaving the installation on disk.
    async fn stop(mut self) {
        self.process.kill().await.expect("the daemon stops");
    }

    /// Waits until the daemon logs a line with `text`.
    async fn logs(&mut self, text: &str) {
        tokio::time::timeout(PATIENCE, async {
            while let Some(line) = self.log.recv().await {
                if line.contains(text) {
                    return;
                }
            }
            panic!("piqueld stopped before logging {text:?}");
        })
        .await
        .unwrap_or_else(|_| panic!("piqueld never logged {text:?}"));
    }

    /// Runs `sql` on the daemon's database while it runs.
    async fn execute(&self, sql: &str) {
        sqlx::raw_sql(sql)
            .execute(&mut sqlite::connect(&self.database).await)
            .await
            .expect("the statement executes");
    }

    /// The secret of the session `name`, in the form the daemon issues.
    fn secret(name: &str) -> String {
        format!("pqd_{name:x<43}")
    }

    /// Calls the API with the session `name`, or as the host operator
    /// without one.
    async fn call(
        &self,
        method: Method,
        path: &str,
        name: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = self
            .client
            .request(method, format!("http://localhost/api/v1/{path}"));
        if let Some(name) = name {
            request = request.bearer_auth(Self::secret(name));
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.expect("the daemon answers");
        (
            response.status(),
            response.json().await.expect("its answer is JSON"),
        )
    }

    /// Turns `push.enabled` on or off, as the host operator.
    async fn set_push(&self, enabled: bool) {
        self.setting("enabled", json!(enabled)).await;
    }

    /// Changes a push setting on the daemon as the host operator.
    async fn setting(&self, field: &str, value: Value) {
        let path = format!("system/settings/push.{field}");
        let change = Some(json!({ "value": value }));
        let (status, answer) = self.call(Method::PUT, &path, None, change).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    /// Signs the new account `name` in on a phone, with a session of its
    /// name, and allows alerts to `token`. Returns the profile's key.
    async fn allow(&self, name: &str, operates: bool, token: &str) -> String {
        let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(Self::secret(name)));
        self.execute(&format!(
            "INSERT INTO auth_users(id,username,display_name,created_at) VALUES('{name}','{name}','',1);
             INSERT INTO auth_credentials(id,user_id,secret_hash,kind,name,created_at,last_used_at)
             VALUES('{name}','{name}','{hash}','cli','piqueld-mobile',unixepoch(),unixepoch());"
        ))
        .await;
        if operates {
            self.execute(&format!(
                "INSERT INTO auth_grants(user_id,permission) VALUES('{name}','system:read')"
            ))
            .await;
        }
        let phone = Some(json!({ "platform": "apns_sandbox", "token": token }));
        let (status, answer) = self
            .call(Method::PUT, "auth/phone-alerts", Some(name), phone)
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer["profile"].as_str().expect("a key").to_owned()
    }

    /// Sends a test alert to the phone of the session `name`.
    async fn test(&self, name: &str) -> (StatusCode, Value) {
        self.call(Method::POST, "auth/phone-alerts/test", Some(name), None)
            .await
    }

    /// Waits until the daemon found Docker unavailable, and dates that back
    /// by the two minutes a failure lasts before it is reported.
    async fn age_failure(&self) {
        until("noticing the failure", async || {
            let aged = sqlx::query(
                "UPDATE notification_conditions SET first_seen_ms=first_seen_ms-120000
                 WHERE key='health:docker_unavailable' AND notified=0",
            )
            .execute(&mut sqlite::connect(&self.database).await)
            .await
            .expect("the statement executes");
            (aged.rows_affected() == 1).then_some(())
        })
        .await;
    }

    /// Waits until the daemon recorded the failure and its recovery.
    async fn recovered(&self) {
        until("recording the recovery", async || {
            let incidents: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM incidents")
                .fetch_one(&mut sqlite::connect(&self.database).await)
                .await
                .expect("the incidents read");
            (incidents == 2).then_some(())
        })
        .await;
    }
}

/// An engine that only answers a ping, which keeps Docker available.
fn start_docker(socket: &Path) -> Serving {
    let ping = |uri: Uri| {
        std::future::ready(if uri.path().ends_with("/_ping") {
            (StatusCode::OK, "OK")
        } else {
            (StatusCode::NOT_FOUND, "{\"message\":\"only a ping\"}")
        })
    };
    let listener = tokio::net::UnixListener::bind(socket).expect("the socket binds");
    Serving::start(listener, axum::Router::new().fallback(ping))
}

/// One phone holds the profiles of `ada` and `bob`. Both hear of the failure
/// and its recovery, once the relay is back, but not of a test alert that
/// failed meanwhile. Nobody else hears of any: `cleo` may not read the
/// daemon's state, `dan` signed out, `eve` turned alerts off and `fay` removed
/// the app. A daemon left at its defaults, failing alike, never contacts the
/// relay it is configured with.
#[tokio::test]
async fn a_failure_reaches_the_phones_that_asked_and_by_default_none() {
    let directory = tempfile::tempdir().expect("a directory");
    let docker = directory.path().join("docker.sock");
    let engine = start_docker(&docker);
    let (relay, unasked) = (Relay::start().await, Relay::start().await);
    let mut daemon = Daemon::start(&directory.path().join("on"), &docker, &relay).await;
    let quiet = Daemon::start(&directory.path().join("off"), &docker, &unasked).await;
    assert_eq!(relay.requests.load(Ordering::Relaxed), 0, "off by default");

    daemon.set_push(true).await;
    until("registering", async || {
        (relay.held().await.0 == 1).then_some(())
    })
    .await;
    daemon.logs("registered with the push relay").await;
    let (phone, other) = ("a".repeat(64), "b".repeat(64));
    let ada = daemon.allow("ada", true, &phone).await;
    let bob = daemon.allow("bob", true, &phone).await;
    for (name, operates, token) in [
        ("cleo", false, &other),
        ("dan", true, &other),
        ("eve", true, &other),
        ("fay", true, &"0".repeat(64)),
    ] {
        daemon.allow(name, operates, token).await;
    }

    assert_eq!(daemon.test("ada").await.0, StatusCode::OK);
    assert_eq!(
        relay.phones.receive(1).await,
        [(phone.clone(), ada.clone(), AlertCategory::Test)]
    );
    let (status, removed) = daemon.test("fay").await;
    assert_eq!(
        (status, &removed["profile"]),
        (StatusCode::OK, &Value::Null)
    );
    for (method, path, name) in [
        (Method::POST, "auth/logout", "dan"),
        (Method::DELETE, "auth/phone-alerts", "eve"),
    ] {
        let (status, answer) = daemon.call(method, path, Some(name), None).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    relay.down.store(true, Ordering::Relaxed);
    assert_eq!(daemon.test("ada").await.0, StatusCode::BAD_GATEWAY);
    engine.stop().await;
    std::fs::remove_file(&docker).expect("the socket is removed");
    daemon.age_failure().await;
    quiet.age_failure().await;
    daemon.logs("couldn't alert phones").await;
    relay.down.store(false, Ordering::Relaxed);
    let mut alerts = relay.phones.receive(2).await;
    let _engine = start_docker(&docker);
    alerts.extend(relay.phones.receive(2).await);
    daemon.recovered().await;
    quiet.recovered().await;
    let mut profiles = [ada, bob];
    profiles.sort();
    let expected: Vec<_> = [AlertCategory::DaemonFailed, AlertCategory::Recovered]
        .into_iter()
        .flat_map(|category| {
            profiles
                .clone()
                .map(|profile| (phone.clone(), profile, category))
        })
        .collect();
    assert_eq!(alerts, expected);

    daemon.set_push(false).await;
    until("removing the registration", async || {
        (relay.held().await == (0, 0)).then_some(())
    })
    .await;
    assert_eq!(relay.phones.0.lock().len(), 0, "nothing was sent twice");
    assert_eq!(unasked.requests.load(Ordering::Relaxed), 0);
}

/// A real daemon stops and restarts while the relay observes controlled
/// deadlines. A missed check-in reaches only a phone with system access.
#[tokio::test]
async fn missed_heartbeats_recover_once_and_disarm_independently_of_event_alerts() {
    let directory = tempfile::tempdir().expect("a directory");
    let path = directory.path();
    let socket = path.join("docker.sock");
    let _docker = start_docker(&socket);
    let relay = Relay::start().await;
    let mut daemon = Daemon::start(path, &socket, &relay).await;
    daemon.set_push(true).await;
    daemon.logs("registered with the push relay").await;
    let token = "a".repeat(64);
    let profile = daemon.allow("ada", true, &token).await;
    daemon.allow("bob", false, &"b".repeat(64)).await;
    assert_eq!(
        relay.heartbeat().await,
        None,
        "registration alone sends no heartbeat"
    );
    let test = "system/heartbeat/test";
    assert_eq!(
        daemon.call(Method::POST, test, Some("ada"), None).await.0,
        StatusCode::FORBIDDEN
    );
    daemon.setting("heartbeat", json!(true)).await;
    let (first, _) = relay.changed(0, true).await;
    let (status, answer) = daemon.call(Method::POST, test, None, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let message = answer["data"]["message"].as_str().expect("a test verdict");
    assert!(
        message.contains("last check-in") && message.contains("3 misses"),
        "{message}"
    );
    assert!(message.contains(&relay.address.to_string()));

    daemon.stop().await;
    let (before, deadline) = relay.changed(first, true).await;
    let deadline = deadline.expect("armed");
    let monitor = relay.open().await;
    monitor
        .check_heartbeats(deadline - 1)
        .await
        .expect("before the third miss");
    assert!(relay.phones.0.lock().is_empty());
    monitor
        .check_heartbeats(deadline)
        .await
        .expect("third miss");
    assert_eq!(
        relay.phones.receive(1).await,
        [(
            token.clone(),
            profile.clone(),
            AlertCategory::HeartbeatMissed
        )]
    );
    drop(monitor);
    let monitor = relay.open().await;
    monitor
        .check_heartbeats(deadline + 60_000)
        .await
        .expect("still silent after relay restart");
    assert!(relay.phones.0.lock().is_empty());

    let daemon = Daemon::start(path, &socket, &relay).await;
    let (restored, next) = relay.changed(before, true).await;
    let now = next.expect("armed again") - 180_000;
    for _ in 0..2 {
        monitor.check_heartbeats(now).await.expect("recovery");
    }
    assert_eq!(
        relay.phones.receive(1).await,
        [(
            token.clone(),
            profile.clone(),
            AlertCategory::HeartbeatResumed
        )]
    );
    daemon.setting("heartbeat_misses", json!(5)).await;
    let (raised, next) = relay.changed(restored, true).await;
    assert!(next.expect("extended") >= now + 300_000);
    daemon.setting("heartbeat_paused", json!(true)).await;
    let (paused, _) = relay.changed(raised, false).await;
    assert_eq!(
        daemon.call(Method::POST, test, None, None).await.0,
        StatusCode::CONFLICT
    );
    monitor
        .check_heartbeats(now + 600_000)
        .await
        .expect("paused");
    daemon.setting("heartbeat_paused", json!(false)).await;
    let (resumed, _) = relay.changed(paused, true).await;
    daemon.setting("heartbeat", json!(false)).await;
    relay.changed(resumed, false).await;
    monitor
        .check_heartbeats(now + 600_000)
        .await
        .expect("disarmed");
    assert!(relay.phones.0.lock().is_empty());

    daemon.execute(
        "INSERT INTO events(scope,kind,created_at_ms) VALUES('daemon','diagnostic',CAST(unixepoch('subsec')*1000 AS INTEGER));
         INSERT INTO incidents(event_id,category) VALUES(last_insert_rowid(),'daemon_failures');",
    ).await;
    assert_eq!(
        relay.phones.receive(1).await,
        [(token, profile, AlertCategory::DaemonFailed)]
    );
    for name in ["ada", "bob"] {
        assert_eq!(
            daemon
                .call(Method::DELETE, "auth/phone-alerts", Some(name), None)
                .await
                .0,
            StatusCode::OK
        );
    }
    assert_eq!(relay.held().await, (1, 0));
    daemon.set_push(false).await;
    until("full removal", async || {
        (relay.held().await == (0, 0)).then_some(())
    })
    .await;
    assert_eq!(relay.heartbeat().await, None);
    let count = relay.requests.load(Ordering::Relaxed);
    daemon.stop().await;
    let daemon = Daemon::start(path, &socket, &relay).await;
    assert_eq!(
        daemon
            .call(Method::GET, "system/status", Some("ada"), None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        daemon.call(Method::POST, test, None, None).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        relay.requests.load(Ordering::Relaxed),
        count,
        "direct use needs no relay"
    );
}
