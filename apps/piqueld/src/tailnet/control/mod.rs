//! piqueld's tailnet node, connected and disconnected through the API while
//! the daemon runs: the API stores the node name, and the
//! [`Supervisor`] starts, renames or stops the node to match.

use super::{Enrollment, Node, NodeListener, ProgramPath, TailnetError, Whois};
use parking_lot::Mutex;
use piqueld_config::DaemonConfig;
use piqueld_core::api::{SettingSource, TailnetNodeRequest, TailnetStatus, TailscaleProgram};
use piqueld_core::tailnet::BackendState;
use std::future::Future;
use std::io;
use std::sync::Arc;
use tokio::{sync::watch, task::JoinHandle};
use tokio_util::sync::CancellationToken;

/// The API's handle on the tailnet node: its status, and, unless the
/// configuration file pins it, its desired connection.
#[derive(Clone)]
pub struct TailnetControl {
    /// The node's latest status.
    status: watch::Receiver<TailnetStatus>,
    /// Who decides whether the node runs.
    mode: Mode,
}

/// Who decides whether the node runs.
#[derive(Clone)]
enum Mode {
    /// `[tailscale] enabled = true`: the configuration file's node runs.
    Pinned,
    /// `[tailscale] enabled = false`: no node runs. Reports the saved one.
    Off(watch::Sender<TailnetStatus>),
    /// The file sets neither: the API connects and disconnects the node.
    Connectable(Connection),
}

impl Mode {
    /// Connects and disconnects the node, unless the configuration file
    /// decides.
    const fn connection(&self) -> Option<&Connection> {
        match self {
            Self::Connectable(connection) => Some(connection),
            Self::Pinned | Self::Off(_) => None,
        }
    }
}

/// Where the API asks for the node it wants.
#[derive(Clone)]
struct Connection {
    /// Generation and desired connection, or `None` for no node.
    desired: watch::Sender<(u64, Option<TailnetNodeRequest>)>,
    /// The node's status, which a change resets until the new node reports.
    status: StatusSlot,
    /// Where the node's programs are found.
    programs: ProgramPath,
    /// How a new dedicated node logs in without an interactive login.
    enrollment: EnrollmentSlot,
}

/// The enrollment a dedicated node starting next uses, shared by the API and
/// the supervisor.
type EnrollmentSlot = Arc<Mutex<Option<Arc<Enrollment>>>>;

/// Publishes node status only while the publisher's generation is still
/// current, so a stopping node can't overwrite a newer connection or
/// disconnect.
#[derive(Clone)]
struct StatusSlot {
    /// Current generation and the status channel it owns.
    inner: Arc<Mutex<(u64, watch::Sender<TailnetStatus>)>>,
}

impl StatusSlot {
    /// Creates a slot holding `initial` at generation 0.
    fn new(initial: TailnetStatus) -> (Self, watch::Receiver<TailnetStatus>) {
        let sender = watch::Sender::new(initial);
        let receiver = sender.subscribe();
        let slot = Self {
            inner: Arc::new(Mutex::new((0, sender))),
        };
        (slot, receiver)
    }

    /// Advances the generation and replaces the status with `next`.
    fn advance(&self, next: TailnetStatus) -> u64 {
        let mut inner = self.inner.lock();
        inner.0 += 1;
        inner.1.send_replace(next);
        inner.0
    }

    /// Replaces the status with `next` if `generation` is still current.
    fn publish(&self, generation: u64, next: TailnetStatus) {
        let inner = self.inner.lock();
        if inner.0 == generation {
            inner.1.send_replace(next);
        }
    }
}

impl TailnetControl {
    /// How to turn the node back on.
    pub(crate) const TURN_ON: &str = "Remove tailscale.enabled = false from the configuration file and restart piqueld to manage the node in Settings.";

    /// A node the configuration file's `[tailscale]` sets, reporting on
    /// `status`.
    #[must_use]
    pub fn pinned(status: watch::Receiver<TailnetStatus>) -> Self {
        Self {
            status,
            mode: Mode::Pinned,
        }
    }

    /// No node: the configuration file's `[tailscale] enabled = false` turns
    /// it off, and keeps the API from connecting one. [`Self::connect`] only
    /// names the saved node in its status.
    #[must_use]
    pub fn off() -> Self {
        let (saved, status) = watch::channel(Self::turned_off(None));
        Self {
            status,
            mode: Mode::Off(saved),
        }
    }

    /// A node the API connects, disconnected until [`Self::connect`], and
    /// the supervisor that runs it. `programs` is where the node's programs
    /// are found, the daemon's `PATH` outside tests.
    #[must_use]
    pub fn connectable(programs: ProgramPath) -> (Self, Supervisor) {
        let (desired, desired_rx) = watch::channel((0, None));
        let (status, status_rx) = StatusSlot::new(Self::disconnected());
        let enrollment = EnrollmentSlot::default();
        let control = Self {
            status: status_rx,
            mode: Mode::Connectable(Connection {
                desired,
                status: status.clone(),
                programs,
                enrollment: Arc::clone(&enrollment),
            }),
        };
        (
            control,
            Supervisor {
                desired: desired_rx,
                status,
                enrollment,
            },
        )
    }

    /// The node's latest status.
    #[must_use]
    pub fn status(&self) -> TailnetStatus {
        let connection = self.mode.connection();
        let request = connection.and_then(|connection| connection.desired.borrow().1.clone());
        let source = match (connection, &request) {
            (None, _) => SettingSource::Configured,
            (Some(_), Some(_)) => SettingSource::Changed,
            (Some(_), None) => SettingSource::Default,
        };
        let status = self.status.borrow().clone();
        TailnetStatus {
            source,
            hostname: request.map_or(status.hostname, |request| Some(request.hostname)),
            missing_program: self.missing_program(),
            ..status
        }
    }

    /// The Tailscale program a node the API connects needs but can't find,
    /// or `None` when every one is installed or the configuration file pins
    /// the node.
    #[must_use]
    pub fn missing_program(&self) -> Option<TailscaleProgram> {
        self.mode
            .connection()
            .and_then(|connection| connection.programs.missing())
    }

    /// Whether the daemon can tell who a connection through the node came
    /// from: a pinned node always can, a node the API connects while it runs
    /// and forwards HTTPS, and one turned off never.
    #[must_use]
    pub fn identifies_peers(&self) -> bool {
        match self.mode {
            Mode::Pinned => true,
            Mode::Off(_) => false,
            Mode::Connectable(_) => {
                let status = self.status.borrow();
                status.enabled && status.state == BackendState::Running && status.url.is_some()
            }
        }
    }

    /// Sets how a dedicated node without a login logs in from now on:
    /// through `enrollment`, or with `None`, through an interactive login. A
    /// dedicated node still starting or waiting for a login starts again to
    /// log in through a new `enrollment`, unless it has served before.
    pub fn enroll_with(&self, enrollment: Option<Enrollment>) {
        let Some(connection) = self.mode.connection() else {
            return;
        };
        let enrolls = enrollment.is_some();
        *connection.enrollment.lock() = enrollment.map(Arc::new);
        let request = connection.desired.borrow().1.clone();
        let unlogged = {
            let status = self.status.borrow();
            status.login_url.is_some()
                || (status.url.is_none()
                    && matches!(
                        status.state,
                        BackendState::NoState | BackendState::Starting | BackendState::NeedsLogin
                    ))
        };
        if enrolls && request.is_some() && unlogged {
            let generation = connection
                .status
                .advance(Self::connecting(request.as_ref()));
            connection.desired.send_replace((generation, request));
        }
    }

    /// Whether the configuration file pins the node, on or off.
    #[must_use]
    pub const fn is_pinned(&self) -> bool {
        self.mode.connection().is_none()
    }

    /// Whether the configuration file turns the node off.
    #[must_use]
    pub const fn is_off(&self) -> bool {
        matches!(self.mode, Mode::Off(_))
    }

    /// Connects the node using `request`, or disconnects it with `None`. The
    /// node starts, renames or stops in the background; a pinned node is
    /// left alone, and one turned off stays off. Repeating the same connection while the node is already running
    /// or connecting leaves it alone; connecting again retries a failed node.
    pub fn connect(&self, request: Option<TailnetNodeRequest>) {
        let connection = match &self.mode {
            Mode::Pinned => return,
            Mode::Off(saved) => {
                saved.send_replace(Self::turned_off(request));
                return;
            }
            Mode::Connectable(connection) => connection,
        };
        if connection.desired.borrow().1 == request
            && (request.is_none() || self.status.borrow().state != BackendState::Failed)
        {
            return;
        }
        let generation = connection
            .status
            .advance(Self::connecting(request.as_ref()));
        connection.desired.send_replace((generation, request));
    }

    /// The status of a node starting with `request`, or of no node.
    fn connecting(request: Option<&TailnetNodeRequest>) -> TailnetStatus {
        match request {
            Some(request) => TailnetStatus {
                enabled: true,
                state: BackendState::Starting,
                message: format!("Connecting to the tailnet as {request}"),
                ..TailnetStatus::default()
            },
            None => Self::disconnected(),
        }
    }

    /// The status of a node the configuration file turns off, with the
    /// `saved` one.
    fn turned_off(saved: Option<TailnetNodeRequest>) -> TailnetStatus {
        let kept = (saved.as_ref()).map_or_default(|saved| format!(", and {saved} stays saved"));
        TailnetStatus {
            hostname: saved.map(|saved| saved.hostname),
            message: format!("The configuration file turns the dashboard node off{kept}"),
            ..Self::disconnected()
        }
    }

    /// The status of no node.
    fn disconnected() -> TailnetStatus {
        TailnetStatus {
            state: BackendState::Stopped,
            message: "Not connected to a tailnet".into(),
            ..TailnetStatus::default()
        }
    }
}

/// Runs the node the API asks for, one at a time.
pub struct Supervisor {
    /// Generation and desired connection.
    desired: watch::Receiver<(u64, Option<TailnetNodeRequest>)>,
    /// Where the node's status is published.
    status: StatusSlot,
    /// How a new dedicated node logs in.
    enrollment: EnrollmentSlot,
}

impl Supervisor {
    /// Runs the node the API asks for until `cancellation`, stopping it
    /// before starting another. `serve` serves the website on a running
    /// node's listener, given its `MagicDNS` name and peer lookup, until
    /// the token it gets is cancelled. A node that fails, or whose server does,
    /// is published as failed and stays down until the API asks again.
    pub async fn run(
        self,
        config: DaemonConfig,
        cancellation: CancellationToken,
        serve: impl Fn(
            String,
            Arc<Whois>,
            NodeListener,
            CancellationToken,
        ) -> JoinHandle<io::Result<()>>,
    ) {
        let enrollment = Arc::clone(&self.enrollment);
        self.run_with(cancellation, |request, status, run| {
            let config = &config;
            let serve = &serve;
            let enrollment = enrollment.lock().clone();
            async move {
                let enrollment = enrollment.as_deref();
                let Some(node) = Node::connect(config, &request, enrollment, status, &run).await?
                else {
                    return Ok(());
                };
                let (dns_name, whois) = (node.dns_name().to_owned(), node.whois());
                let (listener, monitor) = node.listener(run.clone());
                let api = serve(dns_name, whois, listener, run.clone());
                let monitor = async {
                    let result = monitor.await;
                    run.cancel();
                    result
                };
                let server = async {
                    let result = api.await;
                    run.cancel();
                    result
                };
                let (supervised, api) = tokio::join!(monitor, server);
                match api {
                    Ok(result) => result.map_err(TailnetError::Server)?,
                    Err(error) if error.is_cancelled() => {}
                    Err(error) => return Err(TailnetError::ServerTask(error)),
                }
                supervised.unwrap_or_else(|error| Err(TailnetError::Supervisor(error)))
            }
        })
        .await;
    }

    /// Runs `run_node` for each requested connection until `cancellation`,
    /// cancelling the current node before starting another.
    async fn run_with<F, Fut>(mut self, cancellation: CancellationToken, run_node: F)
    where
        F: Fn(TailnetNodeRequest, watch::Sender<TailnetStatus>, CancellationToken) -> Fut,
        Fut: Future<Output = Result<(), TailnetError>>,
    {
        loop {
            let (generation, request) = self.desired.borrow_and_update().clone();
            let stop = cancellation.child_token();
            let run = Self::node(&self.status, generation, request, stop.clone(), &run_node);
            tokio::pin!(run);
            tokio::select! {
                () = &mut run => {
                    tokio::select! {
                        () = cancellation.cancelled() => return,
                        changed = self.desired.changed() => if changed.is_err() { return },
                    }
                }
                () = cancellation.cancelled() => {
                    stop.cancel();
                    run.await;
                    return;
                }
                changed = self.desired.changed() => {
                    stop.cancel();
                    run.await;
                    if changed.is_err() {
                        return;
                    }
                }
            }
        }
    }

    /// Runs the node using `request` until `stop` is cancelled or it fails,
    /// then waits for it to stop. A failure is logged and published on
    /// `status`. Once `stop` is cancelled, nothing is published, and only a
    /// failure of the node's HTTP server is logged. No node runs for `None`.
    async fn node<F, Fut>(
        status: &StatusSlot,
        generation: u64,
        request: Option<TailnetNodeRequest>,
        stop: CancellationToken,
        run_node: &F,
    ) where
        F: Fn(TailnetNodeRequest, watch::Sender<TailnetStatus>, CancellationToken) -> Fut,
        Fut: Future<Output = Result<(), TailnetError>>,
    {
        let Some(request) = request else {
            return;
        };
        let (node_status, mut updates) = watch::channel(TailnetStatus::default());
        let slot = status.clone();
        let relay = tokio::spawn(async move {
            while updates.changed().await.is_ok() {
                let next = updates.borrow_and_update().clone();
                slot.publish(generation, next);
            }
        });
        let run = stop.child_token();
        let result = run_node(request.clone(), node_status, run.clone()).await;
        run.cancel();
        drop(relay.await);
        let Err(error) = result else {
            return;
        };
        let stopping = stop.is_cancelled();
        if !stopping || matches!(error, TailnetError::Server(_) | TailnetError::ServerTask(_)) {
            log_error!(ERROR, error, %request, "the tailnet node failed");
        }
        if !stopping {
            status.publish(
                generation,
                TailnetStatus {
                    enabled: true,
                    state: BackendState::Failed,
                    message: format!("The tailnet node failed: {error}"),
                    ..TailnetStatus::default()
                },
            );
        }
    }
}

#[cfg(test)]
mod tests;
