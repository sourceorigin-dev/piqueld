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
        let router = piqueld_relay::Relay::open(relay.pool.clone(), relay.phones.clone())
            .await
            .expect("the relay opens")
            .router()
            .layer(axum::middleware::from_fn(proxy));
        Serving::start(listener, router);
        relay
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
    _process: tokio::process::Child,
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
            _process: process,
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
        let change = Some(json!({ "value": enabled }));
        let (status, answer) = self
            .call(Method::PUT, "system/settings/push.enabled", None, change)
            .await;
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
