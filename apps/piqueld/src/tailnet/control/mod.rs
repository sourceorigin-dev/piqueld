//! piqueld's tailnet node, connected and disconnected through the API while
//! the daemon runs: the API stores the node's name, and the [`Supervisor`]
//! starts, renames or stops the node to match. A shared node an older
//! version stored never runs, and reports why.

use super::{Enrollment, Node, NodeListener, ProgramPath, TailnetError, Whois};
use parking_lot::Mutex;
use piqueld_config::DaemonConfig;
use piqueld_core::api::{SettingSource, TailnetNodeRequest, TailnetStatus, TailscaleProgram};
use piqueld_core::tailnet::BackendState;
use piqueld_store::StoredTailnetNode;
use std::future::Future;
use std::sync::Arc;
use tokio::{sync::watch, task::JoinHandle};
use tokio_util::sync::CancellationToken;

/// The API's handle on the tailnet node: its status, and, unless the
/// configuration file pins it, its desired connection.
#[derive(Clone)]
pub struct TailnetControl {
    /// The node's latest status.
    status: watch::Receiver<TailnetStatus>,
    /// Connects and disconnects the node; `None` while `[tailscale]` pins it.
    connection: Option<Connection>,
}

/// Where the API asks for the node it wants.
#[derive(Clone)]
struct Connection {
    /// Generation and stored connection, or `None` for no node.
    desired: watch::Sender<(u64, Option<StoredTailnetNode>)>,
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
    /// What to do about a stored shared node, which piqueld no longer runs.
    pub const SHARED_NODE_STEP: &str = "Move the dashboard off the shared node's address if it's there, then connect a dedicated node in Settings or with `piquelctl tailnet connect`. If nobody can sign in, roll back to the previous version and migrate there, as the Tailscale guide's \"Migrate from a shared node\" says.";

    /// A node the configuration file's `[tailscale]` sets, reporting on
    /// `status`.
    #[must_use]
    pub fn pinned(status: watch::Receiver<TailnetStatus>) -> Self {
        Self {
            status,
            connection: None,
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
            connection: Some(Connection {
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
        let request = self
            .connection
            .as_ref()
            .and_then(|connection| connection.desired.borrow().1.clone());
        let source = match (&self.connection, &request) {
            (None, _) => SettingSource::Configured,
            (Some(_), Some(_)) => SettingSource::Changed,
            (Some(_), None) => SettingSource::Default,
        };
        TailnetStatus {
            source,
            hostname: request
                .and_then(StoredTailnetNode::dedicated)
                .map(|request| request.hostname),
            missing_program: self.missing_program(),
            ..self.status.borrow().clone()
        }
    }

    /// Whether the API stored a shared node, which piqueld no longer runs.
    #[must_use]
    pub fn stores_shared_node(&self) -> bool {
        self.connection.as_ref().is_some_and(|connection| {
            matches!(
                connection.desired.borrow().1,
                Some(StoredTailnetNode::Shared { .. })
            )
        })
    }

    /// The Tailscale program a node the API connects needs but can't find,
    /// or `None` when every one is installed or the configuration file pins
    /// the node.
    #[must_use]
    pub fn missing_program(&self) -> Option<TailscaleProgram> {
        self.connection
            .as_ref()
            .and_then(|connection| connection.programs.missing())
    }

    /// Whether the daemon can tell who a connection through the node came
    /// from: a pinned node always can, and a node the API connects while it
    /// runs and forwards HTTPS.
    #[must_use]
    pub fn identifies_peers(&self) -> bool {
        self.connection.is_none() || {
            let status = self.status.borrow();
            status.enabled && status.state == BackendState::Running && status.url.is_some()
        }
    }

    /// Sets how a dedicated node without a login logs in from now on:
    /// through `enrollment`, or with `None`, through an interactive login. A
    /// dedicated node still starting or waiting for a login starts again to
    /// log in through a new `enrollment`, unless it has served before.
    pub fn enroll_with(&self, enrollment: Option<Enrollment>) {
        let Some(connection) = &self.connection else {
            return;
        };
        let enrolls = enrollment.is_some();
        *connection.enrollment.lock() = enrollment.map(Arc::new);
        let request = connection.desired.borrow().1.clone();
        let dedicated = matches!(request, Some(StoredTailnetNode::Dedicated(_)));
        let unlogged = {
            let status = self.status.borrow();
            status.login_url.is_some()
                || (status.url.is_none()
                    && matches!(
                        status.state,
                        BackendState::NoState | BackendState::Starting | BackendState::NeedsLogin
                    ))
        };
        if enrolls && dedicated && unlogged {
            let generation = connection
                .status
                .advance(Self::connecting(request.as_ref()));
            connection.desired.send_replace((generation, request));
        }
    }

    /// Whether the configuration file pins the node.
    #[must_use]
    pub fn is_pinned(&self) -> bool {
        self.connection.is_none()
    }

    /// Connects the node the store holds, `request`, or disconnects it with
    /// `None`. The node starts, renames or stops in the background; a pinned
    /// node is left alone, and for a shared one, no node runs and the status
    /// reports it failed. Repeating the same connection while the node is already
    /// running or connecting leaves it alone; connecting again retries a failed
    /// node.
    pub fn connect(&self, request: Option<StoredTailnetNode>) {
        let Some(connection) = &self.connection else {
            return;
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

    /// The status of a node starting with `request`, of a shared node,
    /// which doesn't start, or of no node.
    fn connecting(request: Option<&StoredTailnetNode>) -> TailnetStatus {
        match request {
            Some(StoredTailnetNode::Dedicated(request)) => TailnetStatus {
                enabled: true,
                state: BackendState::Starting,
                message: format!("Connecting to the tailnet as {request}"),
                ..TailnetStatus::default()
            },
            Some(StoredTailnetNode::Shared { shared_port }) => TailnetStatus {
                enabled: true,
                state: BackendState::Failed,
                message: format!(
                    "piqueld no longer serves the dashboard on a shared tailscaled, so port {shared_port} of that node doesn't serve it; that node was left as it was"
                ),
                ..TailnetStatus::default()
            },
            None => Self::disconnected(),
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
    /// Generation and stored connection.
    desired: watch::Receiver<(u64, Option<StoredTailnetNode>)>,
    /// Where the node's status is published.
    status: StatusSlot,
    /// How a new dedicated node logs in.
    enrollment: EnrollmentSlot,
}

impl Supervisor {
    /// Runs the node the API asks for until `cancellation`, stopping it
    /// before starting another. `serve` serves the website on a running
    /// node's listener, given its `MagicDNS` name and peer lookup, until
    /// the token it gets is cancelled. A node that fails publishes why and
    /// stays down until the API asks again.
    pub async fn run<R>(
        self,
        config: DaemonConfig,
        cancellation: CancellationToken,
        serve: impl Fn(String, Arc<Whois>, NodeListener, CancellationToken) -> JoinHandle<R>,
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
                let result = monitor.await;
                run.cancel();
                drop(api.await);
                result.unwrap_or_else(|error| Err(TailnetError::Supervisor(error)))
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
    /// then waits for it to stop. A failure while `stop` is not cancelled is
    /// published on `status`. No node runs for `None` or a shared node.
    async fn node<F, Fut>(
        status: &StatusSlot,
        generation: u64,
        request: Option<StoredTailnetNode>,
        stop: CancellationToken,
        run_node: &F,
    ) where
        F: Fn(TailnetNodeRequest, watch::Sender<TailnetStatus>, CancellationToken) -> Fut,
        Fut: Future<Output = Result<(), TailnetError>>,
    {
        let Some(request) = request.and_then(StoredTailnetNode::dedicated) else {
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
        if stop.is_cancelled() {
            return;
        }
        if let Err(error) = result {
            log_error!(ERROR, error, %request, "the tailnet node failed");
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
