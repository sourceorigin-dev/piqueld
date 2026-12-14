//! A `tailscaled` owns the node. It terminates HTTPS on the configured port
//! with the tailnet certificate and forwards plain TCP, prefixed with a PROXY
//! v2 header, to a loopback listener that the website is served on.
//!
//! piqueld normally starts a dedicated `tailscaled`. With `tailscale.socket`,
//! it shares one that is already logged in, which several daemons can serve
//! from, each on its own port.

use super::{Diagnostic, ProxyListener, Tailscaled};
use super::{Enrollment, ProgramPath, TailnetError};
use axum::serve::{ListenerExt, TapIo};
use piqueld_config::tailscale::PortUse;
use piqueld_config::{CredentialFile, DaemonConfig};
use piqueld_core::api::{TailnetNodeRequest, TailnetStatus};
use piqueld_core::tailnet::BackendState;
use piqueld_core::wait;
use std::{
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    sync::watch,
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

/// tailscaled renews certificates itself; refreshing keeps the reported
/// certificate expiry and login state current.
const REFRESH_INTERVAL: Duration = Duration::from_mins(1);
/// tailscaled normally opens its socket well within a second.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
/// Pause between checks for tailscaled's socket during startup.
const STARTUP_POLL: Duration = Duration::from_millis(100);
/// How long after tailscaled exits a shutdown still explains the exit.
const SHUTDOWN_RACE: Duration = Duration::from_secs(1);

/// A logged-in tailnet node forwarding its HTTPS port to piqueld.
pub struct Node {
    /// The `tailscaled` behind the node.
    daemon: Daemon,
    /// Supervises `tailscaled` and publishes the node's status.
    monitor: Monitor,
    /// Loopback listener the HTTPS port forwards to.
    listener: TcpListener,
}

/// The `tailscaled` behind the node.
enum Daemon {
    /// Started by piqueld, which stops it on exit and exits if it does.
    Owned(Child),
    /// Shared with other processes. piqueld only removes its HTTPS port from
    /// the Serve configuration on exit, if it still forwards to piqueld.
    Shared,
}

impl Daemon {
    /// Kills and awaits an owned `tailscaled`; leaves a shared one alone.
    async fn stop(&mut self) {
        if let Self::Owned(child) = self {
            stop_child(child).await;
        }
    }
}

/// Kills and awaits `child`, logging a warning if killing fails.
async fn stop_child(child: &mut Child) {
    if let Err(error) = child.kill().await {
        log_error!(WARN, error, "failed to stop tailscaled");
    }
}

/// Resolves when `cancellation` fires, or stays pending when `None`.
async fn cancelled(cancellation: Option<&CancellationToken>) {
    match cancellation {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

/// The node's HTTPS listener. The no-op `tap_io` wrapper is what lets axum
/// supply `ConnectInfo<SocketAddr>`, which authentication throttling needs;
/// axum otherwise derives it only for TCP listeners.
pub type NodeListener = TapIo<ProxyListener, fn(&mut TcpStream)>;

impl Node {
    /// Returns the dedicated node's pending login link while startup waits.
    ///
    /// # Errors
    /// Returns an error when the node is unreachable or has no login pending.
    pub async fn login_url(config: &DaemonConfig) -> Result<String, TailnetError> {
        let status = Tailscaled::dedicated(config).api.status().await?;
        if status.auth_url.is_empty() {
            return Err(TailnetError::NoLoginPending(status.backend_state));
        }
        Ok(status.auth_url)
    }

    /// Starts the node when `tailscale.enabled` is set and waits until it is
    /// logged in, holds a certificate, and forwards `tailscale.https_port` to
    /// piqueld. An unset `auth.public_url` becomes the node's HTTPS origin.
    ///
    /// Without an auth key or saved state, a dedicated node needs an
    /// interactive login; `piqueld tailnet-login-url` shows the link while startup waits. A
    /// shared node must already be logged in.
    ///
    /// # Errors
    /// Returns state directory, tailscaled, login, certificate, or forwarding
    /// errors. A shared node fails when the port is already served, unless it
    /// forwards to an address that refuses connections.
    pub async fn join(config: &mut DaemonConfig) -> Result<Option<Self>, TailnetError> {
        if !config.tailscale.enabled {
            return Ok(None);
        }
        let status = watch::Sender::new(TailnetStatus::default());
        let (daemon, tailscaled) = if let Some(socket) = &config.tailscale.socket {
            (Daemon::Shared, Tailscaled::at(socket.clone()))
        } else {
            let auth_key = config.tailscale.auth_key_file.as_ref();
            let Some(started) = Self::start(
                config,
                &config.tailscale.hostname,
                auth_key,
                None,
                &status,
                None,
            )
            .await?
            else {
                return Ok(None);
            };
            started
        };
        let https_port = config.tailscale.https_port.get();
        let public_url = config.auth.public_url.as_deref();
        let Some(node) =
            Self::forward(daemon, tailscaled, https_port, public_url, status, None).await?
        else {
            return Ok(None);
        };
        config
            .auth
            .public_url
            .get_or_insert_with(|| node.monitor.url.clone());
        Ok(Some(node))
    }

    /// Starts a dedicated node or shares a running node and waits until it
    /// forwards HTTPS to piqueld. Each step is published on
    /// `status`, with the login URL while the node waits for one, and the
    /// node keeps publishing there once it runs. Returns `Ok(None)` when
    /// `cancellation` stops startup, after killing and waiting for
    /// `tailscaled`. A dedicated node without a login logs in through
    /// `enrollment`, when set, instead of waiting for an interactive login.
    ///
    /// # Errors
    /// Returns state directory, tailscaled, login, certificate, or forwarding
    /// errors.
    pub async fn connect(
        config: &DaemonConfig,
        request: &TailnetNodeRequest,
        enrollment: Option<&Enrollment>,
        status: watch::Sender<TailnetStatus>,
        cancellation: &CancellationToken,
    ) -> Result<Option<Self>, TailnetError> {
        request.check_name(&config.ingress.private.hostname)?;
        let (daemon, tailscaled, https_port) = match request {
            TailnetNodeRequest::Dedicated { hostname } => {
                let Some((daemon, tailscaled)) = Self::start(
                    config,
                    hostname.as_str(),
                    None,
                    enrollment,
                    &status,
                    Some(cancellation),
                )
                .await?
                else {
                    return Ok(None);
                };
                (daemon, tailscaled, config.tailscale.https_port.get())
            }
            TailnetNodeRequest::Shared { shared_port } => {
                let socket = config
                    .tailscale
                    .socket
                    .clone()
                    .unwrap_or_else(|| piqueld_config::tailscale::HOST_SOCKET.into());
                (Daemon::Shared, Tailscaled::at(socket), shared_port.get())
            }
        };
        let public_url = config.public_url();
        Self::forward(
            daemon,
            tailscaled,
            https_port,
            Some(&public_url),
            status,
            Some(cancellation),
        )
        .await
    }

    /// Forwards `https_port` of the logged-in `tailscaled` to a new loopback
    /// listener, and returns the node publishing its status on `status`.
    /// `public_url`, when set, is the origin passkeys belong to, which the
    /// status compares with the node's. Returns `Ok(None)` when `cancellation`
    /// stops setup, after stopping an owned `tailscaled` or removing the shared forward.
    async fn forward(
        mut daemon: Daemon,
        tailscaled: Tailscaled,
        https_port: u16,
        public_url: Option<&str>,
        status: watch::Sender<TailnetStatus>,
        cancellation: Option<&CancellationToken>,
    ) -> Result<Option<Self>, TailnetError> {
        let setup = tokio::select! {
            () = cancelled(cancellation) => {
                daemon.stop().await;
                return Ok(None);
            }
            setup = Self::prepare_forward(&daemon, &tailscaled, https_port) => setup,
        };
        let (state, dns_name, expires_at_ms, listener, address) = match setup {
            Ok(ready) => ready,
            Err(error) => {
                daemon.stop().await;
                return Err(error);
            }
        };

        let url = match https_port {
            443 => format!("https://{dns_name}"),
            port => format!("https://{dns_name}:{port}"),
        };
        let public_url_matches = public_url.is_none_or(|public_url| {
            piqueld_config::AuthConfig::validate_origin(public_url)
                .is_ok_and(|origin| origin.origin().ascii_serialization() == url)
        });
        let observation = Observation {
            state: Some(state),
            shared_port: if matches!(daemon, Daemon::Shared) {
                std::num::NonZeroU16::new(https_port)
            } else {
                None
            },
            certificate_error: false,
            expires_at_ms,
        };
        let node = Self {
            daemon,
            monitor: Monitor {
                tailscaled,
                dns_name,
                url,
                https_port,
                public_url_matches,
                expires_at_ms,
                address,
                status,
            },
            listener,
        };
        let monitor = &node.monitor;
        let result = monitor.configure_forward(cancellation).await;
        if !matches!(result, Ok(Some(()))) {
            node.leave().await;
            return result.map(|_| None);
        }
        if !public_url_matches {
            tracing::warn!(public_url, node = %monitor.url,
                "auth.public_url is not the tailnet node's origin; passkeys only work on auth.public_url");
        }
        tracing::info!(url = %monitor.url, "tailnet node is serving HTTPS");
        monitor.status.send_replace(observation.report(
            &monitor.dns_name,
            &monitor.url,
            public_url_matches,
            piqueld_store::now_ms(),
        ));
        Ok(Some(node))
    }

    /// Reads the logged-in node's DNS name and HTTPS certificate, binds a
    /// loopback listener, and checks whether `https_port` is available.
    async fn prepare_forward(
        daemon: &Daemon,
        tailscaled: &Tailscaled,
        https_port: u16,
    ) -> Result<(BackendState, String, i64, TcpListener, SocketAddr), TailnetError> {
        if matches!(daemon, Daemon::Shared) {
            ProgramPath::check(true)?;
            tailscaled.check_shared_user().await?;
        }
        let backend = tailscaled.api.status().await?;
        if !backend.running() {
            return Err(TailnetError::NotRunning {
                socket: tailscaled.api.socket().to_owned(),
                state: backend.backend_state.to_string(),
            });
        }
        let dns_name = backend.dns_name().ok_or(TailnetError::NoDnsName)?;
        let expires_at_ms = tailscaled.certificate_expiry_ms(&dns_name).await?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(TailnetError::BindForwarder)?;
        let address = listener
            .local_addr()
            .map_err(TailnetError::ForwarderAddress)?;
        if matches!(daemon, Daemon::Shared) {
            Tailscaled::check_takeover(https_port, tailscaled.serving(https_port).await?).await?;
        }
        Ok((
            backend.backend_state,
            dns_name,
            expires_at_ms,
            listener,
            address,
        ))
    }

    /// Starts a dedicated tailscaled with state in the data directory and
    /// logs it in as `hostname`, with `auth_key` when set, or else a key
    /// `enrollment` mints when the node has no login, publishing the
    /// login URL on `status` while it waits for one. Returns `Ok(None)` if
    /// `cancellation` fires while waiting for startup or login, after stopping
    /// `tailscaled`.
    async fn start(
        config: &DaemonConfig,
        hostname: &str,
        auth_key: Option<&CredentialFile>,
        enrollment: Option<&Enrollment>,
        status: &watch::Sender<TailnetStatus>,
        cancellation: Option<&CancellationToken>,
    ) -> Result<Option<(Daemon, Tailscaled)>, TailnetError> {
        ProgramPath::check(false)?;
        let dir = config.server.tailscale_dir();
        piqueld_config::directories::prepare_data_dir(&dir)
            .await
            .map_err(|source| TailnetError::PrepareState {
                dir: dir.clone(),
                source,
            })?;
        let tailscaled = Tailscaled::dedicated(config);
        let Some(mut daemon) = Self::spawn(&dir, tailscaled.api.socket(), cancellation).await?
        else {
            return Ok(None);
        };

        let minted = match enrollment {
            Some(enrollment) if auth_key.is_none() => tokio::select! {
                () = cancelled(cancellation) => {
                    Enrollment::forget(&dir).await;
                    stop_child(&mut daemon).await;
                    return Ok(None);
                }
                minted = enrollment.key_file(&tailscaled.api, &dir) => minted,
            },
            _ => None,
        };
        let hostname = format!("--hostname={hostname}");
        let auth_key = (auth_key.map(CredentialFile::path))
            .or(minted.as_deref())
            .map(|path| format!("--auth-key=file:{}", path.display()));
        let mut up = vec!["up", "--reset", &hostname];
        up.extend(auth_key.as_deref());
        let login = tokio::select! {
            () = cancelled(cancellation) => None,
            exit = daemon.wait() => Some(Err(match exit {
                Ok(exit) => TailnetError::ExitedDuringLogin(exit),
                Err(error) => TailnetError::Process(error),
            })),
            result = tailscaled.run(&up) => Some(result.map_err(TailnetError::Login)),
            never = tailscaled.report_login(status) => match never {},
        };
        if minted.is_some() {
            Enrollment::forget(&dir).await;
        }
        match login {
            None => {
                stop_child(&mut daemon).await;
                return Ok(None);
            }
            Some(Err(error @ TailnetError::Login(_))) => {
                stop_child(&mut daemon).await;
                return Err(error);
            }
            Some(Err(error)) => return Err(error),
            Some(Ok(_)) => {}
        }
        status.send_replace(TailnetStatus {
            enabled: true,
            state: BackendState::Starting,
            message: "Getting the HTTPS certificate".into(),
            ..TailnetStatus::default()
        });
        Ok(Some((Daemon::Owned(daemon), tailscaled)))
    }

    /// Starts tailscaled with private state and waits for its socket. Its logs
    /// are forwarded at debug level. It shares piqueld's process group, so
    /// terminal interrupts stop both, and is killed when piqueld drops it.
    /// Returns `Ok(None)` when `cancellation` fires before the socket opens.
    async fn spawn(
        dir: &Path,
        socket: &Path,
        cancellation: Option<&CancellationToken>,
    ) -> Result<Option<Child>, TailnetError> {
        piqueld_config::directories::remove_file(socket)
            .await
            .map_err(TailnetError::RemoveStaleSocket)?;
        let mut daemon = Command::new("tailscaled")
            .arg("--tun=userspace-networking")
            .arg("--port=0")
            .arg("--no-logs-no-support")
            .arg(format!("--statedir={}", dir.display()))
            .arg(format!("--socket={}", socket.display()))
            .env("TS_LOGS_DIR", dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(TailnetError::Start)?;
        let Some(stderr) = daemon.stderr.take() else {
            stop_child(&mut daemon).await;
            return Err(TailnetError::CaptureLogs);
        };
        let mut logs = BufReader::new(stderr).lines();
        tokio::spawn(async move {
            while let Ok(Some(line)) = logs.next_line().await {
                if let Diagnostic::Message(line) = Diagnostic::from(line.as_str()) {
                    tracing::debug!("tailscaled: {line}");
                }
            }
        });
        let ready = tokio::select! {
            () = cancelled(cancellation) => {
                stop_child(&mut daemon).await;
                return Ok(None);
            }
            ready = wait::poll_until(STARTUP_TIMEOUT, STARTUP_POLL, || {
                let started = if socket.exists() {
                    Some(Ok(()))
                } else {
                    match daemon.try_wait() {
                        Ok(None) => None,
                        Ok(Some(exit)) => Some(Err(TailnetError::ExitedDuringStartup(exit))),
                        Err(error) => Some(Err(TailnetError::Process(error))),
                    }
                };
                async move { started }
            }) => ready,
        };
        match ready {
            Some(Ok(())) => Ok(Some(daemon)),
            Some(Err(error)) => {
                stop_child(&mut daemon).await;
                Err(error)
            }
            None => {
                stop_child(&mut daemon).await;
                Err(TailnetError::StartupTimedOut {
                    socket: socket.to_owned(),
                    timeout: STARTUP_TIMEOUT,
                })
            }
        }
    }

    /// Subscribes to the node's periodically refreshed status.
    #[must_use]
    pub fn status(&self) -> watch::Receiver<TailnetStatus> {
        self.monitor.status.subscribe()
    }

    /// Identifies peers connecting through this node.
    #[must_use]
    pub fn whois(&self) -> std::sync::Arc<super::Whois> {
        std::sync::Arc::new(super::Whois::at(
            self.monitor.tailscaled.api.socket().to_owned(),
        ))
    }

    /// The node's `MagicDNS` name, without the trailing dot.
    #[must_use]
    pub fn dns_name(&self) -> &str {
        &self.monitor.dns_name
    }

    /// Leaves the node when startup fails before [`Node::listener`]: a shared
    /// tailscaled stops forwarding the HTTPS port, and a dedicated one is
    /// stopped and reaped.
    pub async fn leave(mut self) {
        match self.daemon {
            Daemon::Shared => self.monitor.remove_port().await,
            Daemon::Owned(_) => self.daemon.stop().await,
        }
    }

    /// Starts accepting forwarded connections and refreshing status until
    /// cancellation. Returns the listener and the supervisor task, which
    /// cancels the daemon and fails if its own tailscaled exits, so piqueld
    /// exits with an error and the service manager restarts both.
    #[must_use]
    pub fn listener(
        self,
        cancellation: CancellationToken,
    ) -> (NodeListener, JoinHandle<Result<(), TailnetError>>) {
        let listener =
            ProxyListener::spawn(self.listener, self.monitor.address, cancellation.clone());
        let supervisor = tokio::spawn(self.monitor.run(self.daemon, cancellation));
        let tap: fn(&mut TcpStream) = |_| {};
        (listener.tap_io(tap), supervisor)
    }
}

/// Supervises tailscaled and keeps the reported status current.
struct Monitor {
    /// The node's `tailscaled`.
    tailscaled: Tailscaled,
    /// The node's name on the tailnet.
    dns_name: String,
    /// The node's HTTPS URL.
    url: String,
    /// Port the node serves HTTPS on.
    https_port: u16,
    /// Whether `auth.public_url` is the node's URL.
    public_url_matches: bool,
    /// When the node's certificate expires, in Unix milliseconds.
    expires_at_ms: i64,
    /// The loopback listener the HTTPS port forwards to.
    address: SocketAddr,
    /// Where the node's status is published.
    status: watch::Sender<TailnetStatus>,
}

impl Monitor {
    /// Installs the forward and verifies its target. Let the bounded Serve
    /// command finish before cancellation so cleanup sees its final state.
    async fn configure_forward(
        &self,
        cancellation: Option<&CancellationToken>,
    ) -> Result<Option<()>, TailnetError> {
        let https_port = self.https_port;
        let address = self.address;
        self.tailscaled
            .run(&[
                "serve",
                "--bg",
                &format!("--tls-terminated-tcp={https_port}"),
                "--proxy-protocol=2",
                &format!("tcp://{address}"),
            ])
            .await
            .map_err(TailnetError::Forward)?;
        let serving = tokio::select! {
            biased;
            () = cancelled(cancellation) => return Ok(None),
            serving = self.tailscaled.serving(https_port) => serving?,
        };
        if serving != PortUse::Forwarded(address) {
            return Err(TailnetError::PortTakenOver { port: https_port });
        }
        Ok(Some(()))
    }

    /// Owns a dedicated tailscaled until cancellation, then kills it and
    /// waits for it to exit, failing if it exits on its own. A shared tailscaled keeps
    /// running, so its HTTPS port is removed instead.
    async fn run(
        mut self,
        daemon: Daemon,
        cancellation: CancellationToken,
    ) -> Result<(), TailnetError> {
        match daemon {
            Daemon::Owned(daemon) => {
                Self::supervise(daemon, cancellation, self.refresh_loop()).await
            }
            Daemon::Shared => {
                tokio::select! {
                    () = cancellation.cancelled() => {}
                    () = self.refresh_loop() => {}
                }
                self.remove_port().await;
                Ok(())
            }
        }
    }

    /// Stops forwarding this daemon's HTTPS port from a shared tailscaled,
    /// which would otherwise keep forwarding it to a closed listener. A port
    /// another daemon has taken over since is left alone.
    async fn remove_port(&self) {
        let result: Result<(), TailnetError> = async {
            let serving = self.tailscaled.serving(self.https_port).await?;
            if serving != PortUse::Forwarded(self.address) {
                tracing::info!(
                    port = self.https_port,
                    "the tailnet HTTPS port no longer forwards to this daemon; leaving it"
                );
                return Ok(());
            }
            let port = format!("--tls-terminated-tcp={}", self.https_port);
            self.tailscaled
                .run(&["serve", &port, "off"])
                .await
                .map(drop)
                .map_err(TailnetError::from)
        }
        .await;
        if let Err(error) = result {
            log_error!(WARN, error, "failed to remove the tailnet HTTPS port");
        }
    }

    /// Keep supervision active even while a refresh waits for tailscaled.
    async fn supervise(
        mut daemon: Child,
        cancellation: CancellationToken,
        refresh: impl Future<Output = ()>,
    ) -> Result<(), TailnetError> {
        tokio::select! {
            () = cancellation.cancelled() => {
                if let Err(error) = daemon.kill().await {
                    log_error!(WARN, error, "failed to stop tailscaled");
                }
                Ok(())
            }
            exit = daemon.wait() => {
                if tokio::time::timeout(SHUTDOWN_RACE, cancellation.cancelled()).await.is_ok() {
                    return Ok(());
                }
                tracing::error!(?exit, "tailscaled exited unexpectedly");
                cancellation.cancel();
                Err(TailnetError::Exited(exit.map_err(TailnetError::Process)?))
            }
            () = refresh => Ok(()),
        }
    }

    /// Refreshes the status every refresh interval, forever.
    async fn refresh_loop(&mut self) {
        let mut ticker = wait::ticks(REFRESH_INTERVAL);
        ticker.reset();
        loop {
            ticker.tick().await;
            self.refresh().await;
        }
    }

    /// Reads the node's login state and certificate expiry and publishes the status.
    async fn refresh(&mut self) {
        let state = match self.tailscaled.api.status().await {
            Ok(status) => Some(status.backend_state),
            Err(error) => {
                log_error!(WARN, error, "tailnet status refresh failed");
                None
            }
        };
        let certificate_error = match self.tailscaled.certificate_expiry_ms(&self.dns_name).await {
            Ok(expires_at_ms) => {
                self.expires_at_ms = expires_at_ms;
                false
            }
            Err(error) => {
                log_error!(WARN, error, "tailnet certificate refresh failed");
                true
            }
        };
        let observation = Observation {
            state,
            certificate_error,
            expires_at_ms: self.expires_at_ms,
            shared_port: self.status.borrow().shared_port,
        };
        self.status.send_replace(observation.report(
            &self.dns_name,
            &self.url,
            self.public_url_matches,
            piqueld_store::now_ms(),
        ));
    }
}

/// One refresh of the node's login state and certificate.
struct Observation {
    /// The reserved Serve port on a shared node.
    shared_port: Option<std::num::NonZeroU16>,
    /// The node's backend state; `None` when it couldn't be read.
    state: Option<BackendState>,
    /// Whether reading the certificate failed.
    certificate_error: bool,
    /// When the node's certificate expires, in Unix milliseconds.
    expires_at_ms: i64,
}

impl Observation {
    /// Builds the status to publish at `now_ms`, listing what is wrong with the node.
    fn report(
        self,
        dns_name: &str,
        url: &str,
        public_url_matches: bool,
        now_ms: i64,
    ) -> TailnetStatus {
        let mut problems = Vec::new();
        let state = self
            .state
            .clone()
            .unwrap_or_else(|| BackendState::Unknown("Unknown".to_owned()));
        if self.state != Some(BackendState::Running) {
            problems.push(format!("Tailscale is {state}"));
        }
        if self.expires_at_ms <= now_ms {
            problems.push("the HTTPS certificate has expired".into());
        }
        if self.certificate_error {
            problems.push("certificate refresh failed; see daemon logs".into());
        }
        let healthy = problems.is_empty();
        if !public_url_matches {
            problems.push(format!(
                "auth.public_url is not {url}, so passkeys do not work on this origin"
            ));
        }
        TailnetStatus {
            enabled: true,
            healthy,
            state,
            shared_port: self.shared_port,
            dns_name: Some(dns_name.to_owned()),
            url: Some(url.to_owned()),
            certificate_expires_at_ms: Some(self.expires_at_ms),
            public_url_matches,
            message: if problems.is_empty() {
                format!("Serving HTTPS at {url}")
            } else {
                problems.join("; ")
            },
            ..TailnetStatus::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stalled_refresh_does_not_block_shutdown_or_child_exit() {
        for child_exits in [false, true] {
            let mut daemon = Command::new("sh")
                .args(["-c", "read ignored"])
                .stdin(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .expect("spawn succeeds");
            let stdin = daemon.stdin.take().expect("the daemon's stdin is piped");
            let cancellation = CancellationToken::new();
            let refresh_dropped = CancellationToken::new();
            let guard = refresh_dropped.clone().drop_guard();
            let (started, running) = tokio::sync::oneshot::channel();
            let supervisor = tokio::spawn(Monitor::supervise(
                daemon,
                cancellation.clone(),
                async move {
                    let _guard = guard;
                    started.send(()).expect("the request is sent");
                    std::future::pending::<()>().await;
                },
            ));
            running.await.expect("the task joins");
            if child_exits {
                drop(stdin);
            } else {
                cancellation.cancel();
            }
            let result = tokio::time::timeout(Duration::from_secs(5), supervisor)
                .await
                .expect("a stalled refresh must not block supervision")
                .expect("the supervisor returns");
            if child_exits {
                assert!(
                    result
                        .expect_err("the supervisor fails")
                        .to_string()
                        .contains("tailscaled exited unexpectedly")
                );
            } else {
                result.expect("the supervisor succeeds");
            }
            assert!(cancellation.is_cancelled());
            assert!(refresh_dropped.is_cancelled());
        }
    }

    fn observe(
        state: Option<BackendState>,
        certificate_error: bool,
        expires_at_ms: i64,
    ) -> Observation {
        Observation {
            state,
            shared_port: None,
            certificate_error,
            expires_at_ms,
        }
    }

    /// A running node with a valid certificate is healthy, even when the
    /// public URL is another origin, which is only reported; login and
    /// certificate problems, and a state that couldn't be read, make it
    /// unhealthy.
    #[test]
    fn reports_follow_login_certificate_and_public_url() {
        let url = "https://piqueld.tail.ts.net:8443";
        for (observation, public_url_matches, healthy, message) in [
            (
                observe(Some(BackendState::Running), false, 2_000),
                true,
                true,
                "Serving HTTPS at https://piqueld.tail.ts.net:8443",
            ),
            (
                observe(Some(BackendState::Running), false, 2_000),
                false,
                true,
                url,
            ),
            (
                observe(Some(BackendState::NeedsLogin), false, 2_000),
                true,
                false,
                "Tailscale is NeedsLogin",
            ),
            (
                observe(None, false, 2_000),
                true,
                false,
                "Tailscale is Unknown",
            ),
            (
                observe(Some(BackendState::Running), false, 1_000),
                true,
                false,
                "certificate has expired",
            ),
            (
                observe(Some(BackendState::Running), true, 2_000),
                true,
                false,
                "refresh failed",
            ),
        ] {
            let status = observation.report("piqueld.tail.ts.net", url, public_url_matches, 1_000);
            assert!(status.enabled);
            assert_eq!(status.healthy, healthy, "{}", status.message);
            assert_eq!(status.public_url_matches, public_url_matches);
            assert!(status.message.contains(message), "{}", status.message);
        }
        let status = observe(Some(BackendState::Running), false, 2_000).report(
            "piqueld.tail.ts.net",
            url,
            true,
            1_000,
        );
        assert_eq!(status.certificate_expires_at_ms, Some(2_000));
    }

    /// Cancelling while forwarding waits on `LocalAPI` returns `Ok(None)`
    /// promptly and stops the owned `tailscaled` child instead of waiting out
    /// the request timeout.
    #[tokio::test]
    async fn cancelling_forward_stops_tailscaled_promptly() {
        let dir = tempfile::tempdir().expect("tempdir is created");
        let socket = dir.path().join("tailscaled.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("socket binds");
        let (connected, wait_connected) = tokio::sync::oneshot::channel();
        let _server = tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.expect("accepts LocalAPI request");
            connected.send(()).expect("signal sends");
            std::future::pending::<()>().await;
        });

        let mut daemon = Command::new("sh")
            .args(["-c", "read ignored"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn succeeds");
        let _stdin = daemon.stdin.take().expect("stdin is piped");
        let mut stdout = daemon.stdout.take().expect("stdout is piped");
        let cancellation = CancellationToken::new();
        let status = watch::Sender::new(TailnetStatus::default());
        let forward = tokio::spawn({
            let cancellation = cancellation.clone();
            async move {
                Node::forward(
                    Daemon::Owned(daemon),
                    Tailscaled::at(socket),
                    443,
                    None,
                    status,
                    Some(&cancellation),
                )
                .await
            }
        });

        wait_connected.await.expect("LocalAPI request arrived");
        cancellation.cancel();
        let result = tokio::time::timeout(Duration::from_secs(2), forward)
            .await
            .expect("cancellation stops Node::forward promptly")
            .expect("task joins")
            .expect("cancellation is not an error");
        assert!(result.is_none());

        let mut tail = Vec::new();
        tokio::time::timeout(
            Duration::from_secs(1),
            tokio::io::AsyncReadExt::read_to_end(&mut stdout, &mut tail),
        )
        .await
        .expect("owned tailscaled child exited promptly")
        .expect("stdout reads to EOF");
    }
}
