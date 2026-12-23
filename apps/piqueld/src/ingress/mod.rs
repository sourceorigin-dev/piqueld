//! Installation-owned `HAProxy` gateway, independent of the daemon's process
//! lifetime. Public routes are served on its published listener, or on a
//! tunnel listener that only `cloudflared` reaches; private routes on a
//! private listener that only the apps tailnet node reaches.
mod backoff;
mod certificates;
mod checks;
mod configuration;
mod error;
mod gateway;
mod haproxy;
mod master;
mod node;
mod records;
mod tailnet_services;
mod tcp;
mod traffic;
mod tunnel;
mod wire;

use crate::ticker::Ticker;
pub use certificates::AcmeChange;
use certificates::Certificates;
pub use error::{ControlError, IngressError};
use futures_util::{StreamExt, stream};
pub use gateway::UnmetRequirement;
use piqueld_config::dns::Dns;
use piqueld_config::unix_socket::UnixSocket;
use piqueld_config::{DnsConfig, PrivateIngressConfig, TailnetServicesConfig, TunnelConfig};
use piqueld_core::{
    EnvironmentId, InstanceId,
    api::{
        AcmeSettings, DnsRecordState, DnsRecords, IngressStatus, PrivateIngressStatus,
        PublicIngressStatus, PublicTraffic, RouteState, RouteStatus,
    },
    manifest::{Hostname, RouteHostname, ValidatedRoute, Visibility},
    observability::DiagnosticCode,
    resource::{INGRESS_LABEL, INSTANCE_LABEL},
};
use piqueld_store::{Store, ingress::RoutingTable, now_ms};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;
pub use traffic::Traffic;
pub(crate) use tunnel::{NotRunning, Selected};
pub use wire::ResponseError;

/// What an ingress operation returns.
type Result<T> = std::result::Result<T, IngressError>;

/// Image used by the HTTP backend fixture.
#[cfg(test)]
pub const CADDY_IMAGE: &str =
    "caddy:2.11.4-alpine@sha256:6aeddd44c3078b0f9a35206472a11420648a79c184603ef95957d0a20044cb2b";
/// Tailnet client address private probes present, Tailscale's own service address.
const PROBE_CLIENT: std::net::SocketAddrV4 =
    std::net::SocketAddrV4::new(std::net::Ipv4Addr::new(100, 100, 100, 100), 0);
/// Version of the apps tailnet node released with piqueld; upgrades replace it.
pub const TAILSCALE_IMAGE: &str = "tailscale/tailscale:v1.102.5@sha256:c507f3a2a6ab1cabd8d809b98edeb41edbd5c3fb6ad9632ffd098b4c7d0b4065";
/// Version of `cloudflared` released with piqueld; upgrades replace it.
pub const CLOUDFLARED_IMAGE: &str = "cloudflare/cloudflared:2026.10.4@sha256:c6c7ae1d5dfdcb094ad344ed68ccffc26635c9c6be80965664c33baf064b0515";

/// How often [`Ingress::run_availability`] repeats the latest availability to
/// the store, however long gateway passes take.
const AVAILABILITY_PERIOD: Duration = Duration::from_secs(15);
/// The longest gap between `ingress_unavailable` observations that still
/// counts as a continuous failure: a few [`AVAILABILITY_PERIOD`]s, which is
/// also how often the notification worker samples dependency health.
pub(crate) const UNAVAILABLE_GAP_MS: i64 = 45_000;
/// How long relaying `HAProxy`'s logs may stretch a gateway pass.
const LOG_RELAY_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest one route probe's HTTPS request may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// How often [`Ingress::run_certificates`] issues and renews certificates.
const CERTIFICATE_PERIOD: Duration = Duration::from_mins(1);
/// How often [`Ingress::run_gateway`] reconciles the gateway.
const GATEWAY_PERIOD: Duration = Duration::from_secs(10);
/// How often [`Ingress::run_probes`] probes acknowledged routes.
const PROBE_PERIOD: Duration = Duration::from_secs(15);
/// Longest a probe's DNS lookup and request may take together; lookups run
/// outside the probe client's own timeout.
const PROBE_LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);

/// Path every route answers with the instance ID, which probes request.
const PROBE_PATH: &str = "/.well-known/piqueld-ingress";

/// Socket in the control mount that the gateway forwards webhook deliveries to.
const WEBHOOK_SOCKET: &str = "webhooks.sock";
/// Socket in the control mount that the gateway forwards the dashboard
/// hostname to.
const DASHBOARD_SOCKET: &str = "dashboard.sock";
/// Socket in the control mount that the gateway forwards the MCP hostname's
/// paths to.
const MCP_SOCKET: &str = "mcp.sock";

/// The daemon's end of the dashboard hostname, which the private listener
/// forwards to it.
pub struct DashboardSocket {
    /// The bound socket in the gateway's control mount.
    pub listener: tokio::net::UnixListener,
    /// `ingress.private.dashboard_hostname`.
    pub hostname: Hostname,
    /// Identifies the tailnet clients the apps node forwards.
    pub whois: Arc<crate::tailnet::Whois>,
}

/// The daemon's end of the public MCP hostname, whose MCP and OAuth paths
/// the public listener forwards to it.
pub struct McpSocket {
    /// The bound socket in the gateway's control mount.
    pub listener: tokio::net::UnixListener,
    /// `ingress.mcp_hostname`.
    pub hostname: Hostname,
}

/// Serializes gateway configuration, lifecycle, and durable route projection.
pub struct Ingress {
    tcp: parking_lot::RwLock<tcp::Tcp>,
    /// Listener switches for the current gateway pass, updated under the writer lock.
    listeners: parking_lot::RwLock<piqueld_core::settings::IngressSettings>,
    /// Store instance identity, served by the probe endpoint to verify DNS.
    instance_id: String,
    /// Gateway container and edge network name, derived from the instance identity.
    name: String,
    /// Host directory holding `HAProxy`'s data, config, and control mounts.
    directory: PathBuf,
    /// Docker Engine reads, for the gateway's containers, networks and images.
    docker: piqueld_docker::Infrastructure,
    /// Their changes, which only a journal action makes.
    changes: wire::DockerChanges,
    /// Database the gateway reads routes and records from.
    store: Arc<Store>,
    /// Gateway writer lock serializing configuration and lifecycle changes.
    update: Mutex<()>,
    /// Operation whose deployment the current gateway pass serves, set under
    /// `update`; the pass's actions record its actor. `None` for the
    /// periodic repair pass, which the daemon makes on its own.
    requester: Mutex<Option<String>>,
    /// The gateway's last reported status.
    health: RwLock<IngressStatus>,
    /// Invalidates in-flight route probes when a completed pass changes
    /// listener availability. Read and advanced under the health lock.
    probe_generation: std::sync::atomic::AtomicUsize,
    /// Unix timestamp (seconds) up to which each container's logs were relayed.
    logs_since: Mutex<BTreeMap<String, u64>>,
    /// Unix timestamp (seconds) of the daemon's start, where relaying a
    /// container's logs begins: earlier lines were relayed before a restart.
    logs_from: u64,
    /// Log relays started, which rotates the container each one reads first.
    relays: std::sync::atomic::AtomicUsize,
    /// Whether ingress failed at the latest gateway pass, `None` before the
    /// first; [`Self::run_availability`] repeats it until the next pass.
    unavailable: parking_lot::Mutex<Option<bool>>,
    /// DNS providers and the DNS-01 certificates loaded into `HAProxy`.
    certificates: Certificates,
    /// The apps tailnet node, while `[ingress.private]` is enabled.
    node: node::Node,
    /// Automatic Tailscale Service management through the Tailscale API,
    /// from `[ingress.private.services]` or stored credentials.
    tailnet_services: parking_lot::RwLock<Option<Arc<tailnet_services::TailnetServices>>>,
    /// Private hostname the gateway forwards to the daemon's dashboard
    /// socket, `ingress.private.dashboard_hostname`.
    dashboard: Option<Hostname>,
    /// The tunnel selected for public routes, if any.
    tunnel: parking_lot::RwLock<Option<Arc<Selected>>>,
    /// Whether the configuration file turns the tunnel off.
    tunnel_off: bool,
    /// Wakes the gateway after a public route mode change.
    tunnel_changed: tokio::sync::Notify,
    /// This server's public addresses, `ingress.public_addresses` or those
    /// saved in Settings, which direct public routes' managed A/AAAA records
    /// point at.
    public_addresses: parking_lot::RwLock<Vec<IpAddr>>,
    /// Each route hostname's DNS record state from the latest pass.
    records: parking_lot::RwLock<BTreeMap<RouteHostname, records::RouteDns>>,
    /// Hostnames another installation claimed at the same time as this one,
    /// whose own claim is not deleted yet; each pass retries until it is.
    withdrawing: parking_lot::Mutex<BTreeSet<RouteHostname>>,
    /// Set once the gateway has converged, or stopped, with this daemon's
    /// configuration; DNS records wait for it.
    gateway_converged: std::sync::atomic::AtomicBool,
    /// Public hostname whose webhook path the gateway forwards to the
    /// daemon's webhook socket, `ingress.webhook_hostname`.
    webhooks: Option<Hostname>,
    /// Public hostname whose MCP and OAuth paths the gateway forwards to the
    /// daemon's MCP socket, `ingress.mcp_hostname`.
    mcp: Option<Hostname>,
    #[cfg(test)]
    invalid_configuration: bool,
    #[cfg(test)]
    extra_hosts: Vec<String>,
    /// Publishes the private listener on the engine's port 8443, trusts PROXY
    /// headers from Docker bridges, and probes it on this loopback port, so
    /// tests outside the engine can reach it.
    #[cfg(test)]
    private_port: Option<u16>,
}

impl Ingress {
    /// Creates an inert manager. Startup failures are reported by its background loop.
    ///
    /// ```text
    /// name: piqueld-ingress-<first 16 hex chars of sha256(instance_id)>
    /// directory: <data_dir>/ingress
    /// ```
    /// # Errors
    /// Returns invalid local client configuration errors.
    fn configured(
        private: &PrivateIngressConfig,
        socket: &Path,
        data_dir: &Path,
        store: Arc<Store>,
    ) -> Result<Self> {
        let directory = data_dir.join("ingress");
        let certificates = Certificates::new(
            Dns::new(Vec::new())?,
            AcmeSettings::default(),
            directory.clone(),
        );
        let listeners = store.settings().ingress;
        let enabled = listeners.serves();
        let private_enabled = listeners.private;
        let public = if listeners.public {
            PublicIngressStatus::Direct
        } else {
            PublicIngressStatus::Off
        };
        Ok(Self {
            tcp: parking_lot::RwLock::default(),
            listeners: parking_lot::RwLock::new(listeners),
            node: node::Node::new(private, &directory),
            instance_id: store.instance_id().to_string(),
            name: format!(
                "piqueld-ingress-{}",
                Self::short_hash(store.instance_id().as_str().as_bytes())
            ),
            directory,
            docker: piqueld_docker::Infrastructure::connect(socket)
                .map_err(IngressError::Socket)?,
            changes: wire::DockerChanges::connect(socket)?,
            store,
            update: Mutex::new(()),
            requester: Mutex::new(None),
            health: RwLock::new(IngressStatus {
                enabled,
                healthy: false,
                gateway: false,
                message: "Waiting for gateway reconciliation".into(),
                public,
                private: PrivateIngressStatus {
                    enabled: private_enabled,
                    ..PrivateIngressStatus::default()
                },
                routes: Vec::new(),
            }),
            probe_generation: std::sync::atomic::AtomicUsize::new(0),
            logs_since: Mutex::default(),
            unavailable: parking_lot::Mutex::new(None),
            relays: std::sync::atomic::AtomicUsize::new(0),
            logs_from: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs(),
            certificates,
            tailnet_services: parking_lot::RwLock::new(None),
            dashboard: private.dashboard_hostname.clone(),
            tunnel: parking_lot::RwLock::default(),
            tunnel_off: false,
            tunnel_changed: tokio::sync::Notify::new(),
            public_addresses: parking_lot::RwLock::default(),
            records: parking_lot::RwLock::default(),
            withdrawing: parking_lot::Mutex::default(),
            gateway_converged: std::sync::atomic::AtomicBool::new(false),
            webhooks: None,
            mcp: None,
            #[cfg(test)]
            invalid_configuration: false,
            #[cfg(test)]
            extra_hosts: Vec::new(),
            #[cfg(test)]
            private_port: None,
        })
    }

    /// The ingress `config` describes: its listeners, DNS providers and ACME
    /// account.
    ///
    /// # Errors
    /// Returns invalid local client configuration errors.
    pub fn from_config(config: &piqueld_config::DaemonConfig, store: Arc<Store>) -> Result<Self> {
        Ok(Self::configured(
            &config.ingress.private,
            &config.docker.socket,
            &config.server.data_dir,
            store,
        )?
        .with_dns(&config.dns, config.ingress.acme.pinned())?
        .with_tailnet_services(&config.ingress.private.services)?
        .with_tunnel(&config.ingress.tunnel)
        .with_public_addresses(
            config
                .ingress
                .public_addresses
                .as_deref()
                .unwrap_or_default(),
        )
        .with_webhooks(config.ingress.webhook_hostname.clone())
        .with_mcp(config.ingress.mcp_hostname.clone()))
    }

    /// Stops the running ingress containers of `instance`, on the engine at
    /// `socket`, all at once, and returns how many it stopped. For
    /// `piqueld restore-compatible`, while the daemon is stopped on a
    /// database too new to open, so no journal records it. The daemon starts
    /// them again.
    ///
    /// # Errors
    /// Returns the failed Docker request.
    pub async fn stop_offline(socket: &Path, instance: &InstanceId) -> Result<usize> {
        let docker =
            piqueld_docker::Infrastructure::connect(socket).map_err(IngressError::Socket)?;
        let running = docker
            .running_containers(vec![
                format!("{INGRESS_LABEL}=true"),
                format!("{INSTANCE_LABEL}={instance}"),
            ])
            .await
            .map_err(IngressError::ListContainers)?;
        let changes =
            piqueld_docker::InfrastructureChanges::connect(socket).map_err(IngressError::Socket)?;
        futures_util::future::try_join_all(running.iter().map(async |id| {
            changes
                .stop_container(id, gateway::STOP_SECONDS)
                .await
                .map_err(|source| IngressError::StopContainer {
                    id: id.clone(),
                    source,
                })
        }))
        .await?;
        Ok(running.len())
    }

    /// Whether the current gateway pass runs the gateway: while public or
    /// private traffic is on.
    pub(crate) fn enabled(&self) -> bool {
        self.listeners.read().serves()
    }

    /// How the current gateway pass serves public routes: not at all, on
    /// the host's ports 80 and 443, or through the selected tunnel, even
    /// one that can't run, which never falls back to the ports.
    pub(crate) fn public_traffic(&self) -> PublicTraffic {
        if !self.listeners.read().public {
            PublicTraffic::Off
        } else if self.tunnel().is_some() {
            PublicTraffic::Tunnel
        } else {
            PublicTraffic::Direct
        }
    }

    /// The apps node while private traffic is on.
    fn node(&self) -> Option<&node::Node> {
        self.listeners.read().private.then_some(&self.node)
    }

    /// Whether the gateway logs each routed request for the daemon to count:
    /// the `ingress.traffic` setting in effect now, while the gateway runs. The next gateway pass applies a change.
    #[must_use]
    pub fn counts_traffic(&self) -> bool {
        self.enabled() && self.store.settings().ingress.traffic
    }

    /// Binds the socket the gateway writes its access log to while it
    /// [counts traffic](Self::counts_traffic), even before ingress is enabled,
    /// and returns its reader.
    ///
    /// # Errors
    /// Returns directory preparation or binding errors.
    pub async fn bind_traffic(&self) -> Result<Traffic> {
        let listener = Self::bind_control(&self.directory, traffic::TRAFFIC_SOCKET)
            .await
            .map_err(IngressError::BindTraffic)?;
        Ok(Traffic::new(listener, Arc::clone(&self.store)))
    }

    /// Points direct public routes' managed A/AAAA records at `addresses`.
    #[must_use]
    pub fn with_public_addresses(self, addresses: &[IpAddr]) -> Self {
        self.set_public_addresses(addresses.to_vec());
        self
    }

    /// Points direct public routes' managed A/AAAA records at `addresses`,
    /// each once and an IPv4-mapped one as IPv4, from the next DNS pass on,
    /// within ten seconds.
    pub fn set_public_addresses(&self, addresses: Vec<IpAddr>) {
        *self.public_addresses.write() =
            piqueld_core::api::PublicAddressesRequest { addresses }.unique();
    }

    /// The addresses direct public routes' managed A/AAAA records point at.
    pub fn public_addresses(&self) -> Vec<IpAddr> {
        self.public_addresses.read().clone()
    }

    /// Forwards GitHub webhook deliveries on `hostname` to the daemon.
    #[must_use]
    pub fn with_webhooks(mut self, hostname: Option<Hostname>) -> Self {
        self.webhooks = hostname;
        self
    }

    /// The public hostname the gateway forwards webhook deliveries on, while
    /// ingress is enabled.
    #[must_use]
    pub fn webhook_hostname(&self) -> Option<&Hostname> {
        self.webhooks
            .as_ref()
            .filter(|_| self.public_traffic() != PublicTraffic::Off)
    }

    /// Forwards the MCP endpoint and its OAuth paths on `hostname` to the
    /// daemon.
    #[must_use]
    pub fn with_mcp(mut self, hostname: Option<Hostname>) -> Self {
        self.mcp = hostname;
        self
    }

    /// The public hostname the gateway forwards the MCP endpoint on, while
    /// ingress is enabled.
    #[must_use]
    pub fn mcp_hostname(&self) -> Option<&Hostname> {
        self.mcp
            .as_ref()
            .filter(|_| self.public_traffic() != PublicTraffic::Off)
    }

    /// Binds the socket webhook deliveries arrive on whenever a webhook
    /// hostname is configured: the gateway forwards to it while ingress is
    /// enabled, and otherwise another proxy running as the daemon's user may.
    ///
    /// # Errors
    /// Returns directory preparation or binding errors.
    pub async fn bind_webhooks(&self) -> Result<Option<tokio::net::UnixListener>> {
        if self.webhooks.is_none() {
            return Ok(None);
        }
        Self::bind_control(&self.directory, WEBHOOK_SOCKET)
            .await
            .map(Some)
            .map_err(IngressError::from)
    }

    /// Binds the socket the public listener forwards the MCP hostname to,
    /// whenever `config` sets one: the gateway forwards to it while ingress
    /// is enabled, and otherwise another proxy running as the daemon's user
    /// may. Called once the daemon has applied its stored addresses.
    ///
    /// # Errors
    /// Returns directory preparation or binding errors.
    pub async fn bind_mcp(config: &piqueld_config::DaemonConfig) -> Result<Option<McpSocket>> {
        let Some(hostname) = config.ingress.mcp_hostname.clone() else {
            return Ok(None);
        };
        let directory = config.server.data_dir.join("ingress");
        Ok(Some(McpSocket {
            listener: Self::bind_control(&directory, MCP_SOCKET).await?,
            hostname,
        }))
    }

    /// Binds the socket the private listener forwards the dashboard hostname
    /// to, once the daemon has applied its stored addresses.
    ///
    /// # Errors
    /// Returns directory preparation or binding errors.
    pub async fn bind_dashboard(
        config: &piqueld_config::DaemonConfig,
    ) -> Result<Option<DashboardSocket>> {
        let Some(hostname) = config.ingress.private.dashboard_hostname.clone() else {
            return Ok(None);
        };
        let directory = config.server.data_dir.join("ingress");
        Ok(Some(DashboardSocket {
            listener: Self::bind_control(&directory, DASHBOARD_SOCKET).await?,
            hostname,
            whois: Arc::new(crate::tailnet::Whois::at(node::Node::socket(&directory))),
        }))
    }

    /// Binds the daemon socket `name` in the gateway's control mount, below
    /// the ingress `directory`. Only the daemon's user, which the gateway
    /// runs as, may connect. A socket left by an earlier run is replaced: the
    /// data directory lock is held.
    async fn bind_control(
        directory: &Path,
        name: &str,
    ) -> std::result::Result<tokio::net::UnixListener, ControlError> {
        let control = directory.join("control");
        for directory in [directory, &control] {
            piqueld_config::directories::prepare_data_dir(directory)
                .await
                .map_err(ControlError::Prepare)?;
        }
        let path = control.join(name);
        piqueld_config::directories::remove_file(&path)
            .await
            .map_err(|source| ControlError::RemovePrevious {
                name: name.to_owned(),
                source,
            })?;
        let socket = UnixSocket::at(&path);
        let previous = rustix::process::umask(rustix::fs::Mode::RWXG | rustix::fs::Mode::RWXO);
        let bound = socket.and_then(|socket| socket.bind());
        rustix::process::umask(previous);
        let listener = bound.map_err(|source| ControlError::Bind {
            name: name.to_owned(),
            source,
        })?;
        tracing::info!(socket = %path.display(), "control socket bound");
        Ok(listener)
    }

    /// The private hostname the gateway forwards to the daemon's dashboard
    /// socket. Configuration only allows one with private ingress enabled.
    #[must_use]
    pub fn dashboard_hostname(&self) -> Option<&Hostname> {
        self.dashboard.as_ref().filter(|_| self.node().is_some())
    }

    /// Creates and deletes Tailscale Services automatically through the
    /// Tailscale API when `[ingress.private.services]` is configured.
    ///
    /// # Errors
    /// Returns HTTP client initialization failures.
    pub fn with_tailnet_services(self, config: &TailnetServicesConfig) -> Result<Self> {
        let manager = config
            .api
            .as_ref()
            .map(|api| tailnet_services::TailnetServices::new(api, false))
            .transpose()?
            .map(Arc::new);
        *self.tailnet_services.write() = manager;
        Ok(self)
    }

    /// Points automatic Tailscale Service management at a fake Tailscale API
    /// server in tests.
    #[cfg(test)]
    pub(super) fn with_tailnet_services_api(
        self,
        api: piqueld_config::tailscale::TailscaleApi,
        tag: Option<piqueld_config::tailscale::TailnetTag>,
    ) -> Self {
        *self.tailnet_services.write() = Some(Arc::new(
            tailnet_services::TailnetServices::from_api(api, tag),
        ));
        self
    }

    /// Serves public routes through a Cloudflare Tunnel, instead of ports
    /// 80/443, when `[ingress.tunnel]` sets one.
    #[must_use]
    pub fn with_tunnel(mut self, config: &TunnelConfig) -> Self {
        self.tunnel_off = *config == TunnelConfig::Off;
        *self.tunnel.write() = config
            .credentials()
            .cloned()
            .map(Selected::from)
            .map(Arc::new);
        self.health.get_mut().public = self.public_pending();
        self
    }

    /// HTTPS client settings for route probes: bounded, and never following
    /// redirects or proxies.
    fn probe_client() -> reqwest::ClientBuilder {
        reqwest::Client::builder()
            .timeout(PROBE_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
    }

    /// Configures DNS providers, for DNS-01 certificates and route records,
    /// and the ACME account.
    ///
    /// # Errors
    /// Returns HTTP client initialization failures.
    pub fn with_dns(mut self, dns: &DnsConfig, acme: AcmeSettings) -> Result<Self> {
        self.certificates = Certificates::new(
            Dns::new(dns.providers.clone())?,
            acme,
            self.directory.clone(),
        );
        Ok(self)
    }

    /// Latest bounded background health snapshot, with the private listener
    /// `Failed` once it has been down too long; this never waits for Docker.
    pub async fn status(&self) -> IngressStatus {
        let mut status = self.health.read().await.clone();
        status.private.services_api = self.tailnet_services_status();
        if status.private.enabled && self.node.failed() {
            status.private.state = piqueld_core::tailnet::BackendState::Failed.to_string();
        }
        status
    }

    /// Reports the private listener as serving, as a pass with a logged in
    /// apps node does.
    #[cfg(test)]
    pub(crate) async fn serve_private(&self) {
        let private = &mut self.health.write().await.private;
        (private.enabled, private.healthy) = (true, true);
    }

    /// Holds the gateway writer lock, as a slow update for another application does.
    #[cfg(test)]
    pub(crate) async fn hold_updates(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.update.lock().await
    }

    /// Applies one application's deployment boundary under the gateway writer lock.
    /// Stages the routes, then synchronizes the gateway unless backends are not
    /// ready yet and no route is being withdrawn. A route whose visibility
    /// changes is withdrawn from its old listener like a removal. Fails for
    /// this application's own network failures, not for other applications'.
    pub(crate) async fn apply(
        &self,
        operation: &piqueld_core::Operation,
        routes: &[ValidatedRoute],
        ready: bool,
    ) -> Result<()> {
        let _guard = self.update.lock().await;
        *self.requester.lock().await = Some(operation.id.clone());
        let id = &operation.environment_id;
        let previous = self.store.applied_routes(id).await?;
        let staged = self
            .store
            .stage_routes(id, routes, ready, Some(&operation.id))
            .await?;
        if !ready
            && previous.iter().all(|route| staged.contains(route))
            && !self.needs_tcp_recovery().await?
        {
            if !self.has_applied_tcp(id) {
                return Ok(());
            }
            let desired = self.desired_tcp().await?;
            if self
                .tcp
                .read()
                .applied
                .iter()
                .all(|port| &port.environment != id || desired.contains(port))
            {
                return Ok(());
            }
        }
        self.refresh_listeners();
        self.synchronize_for(Some(id)).await
    }

    /// Repairs lifecycle/configuration, probes public HTTPS, and maintains
    /// certificates and DNS records, independently of deployments.
    pub async fn run(&self, cancellation: CancellationToken) {
        tokio::join!(
            self.run_gateway(&cancellation),
            self.run_probes(&cancellation),
            self.run_certificates(&cancellation),
            self.run_records(&cancellation),
            self.run_tailnet_services(&cancellation),
            self.run_availability(&cancellation)
        );
    }

    /// Every 15 s, repeats the latest gateway pass's availability to the
    /// store.
    async fn run_availability(&self, cancellation: &CancellationToken) {
        let mut ticks = Ticker::new(AVAILABILITY_PERIOD);
        while ticks.tick(cancellation).await {
            self.repeat_availability(now_ms()).await;
        }
    }

    /// Records the latest gateway pass's availability again at `now_ms`,
    /// once a pass has ended.
    async fn repeat_availability(&self, now_ms: i64) {
        let latest = *self.unavailable.lock();
        if let Some(failed) = latest {
            self.record_availability(failed, now_ms).await;
        }
    }

    /// Exact public names that can answer HTTP-01 directly on port 80.
    fn public_certificates(&self, table: &RoutingTable) -> BTreeSet<RouteHostname> {
        if self.public_traffic() != PublicTraffic::Direct {
            return BTreeSet::new();
        }
        table
            .values()
            .flatten()
            .filter(|route| {
                route.visibility == Visibility::Public
                    && route.target.serves_http()
                    && route.hostname.wildcard().is_none()
            })
            .map(|r| r.hostname.clone())
            .chain(
                self.webhook_hostname()
                    .into_iter()
                    .chain(self.mcp_hostname())
                    .cloned()
                    .map(RouteHostname::from),
            )
            .collect()
    }

    /// Private HTTP names while private ingress is enabled, the configured
    /// dashboard hostname and directly served public wildcards.
    fn dns_and_tailnet_hostnames(&self, table: &RoutingTable) -> BTreeSet<RouteHostname> {
        table
            .values()
            .flatten()
            .filter(|route| route.target.serves_http())
            .filter(|route| match route.visibility {
                Visibility::Private => self.node().is_some(),
                Visibility::Public => {
                    self.public_traffic() == PublicTraffic::Direct
                        && route.hostname.wildcard().is_some()
                }
            })
            .map(|route| route.hostname.clone())
            .chain(self.dashboard_hostname().cloned().map(RouteHostname::from))
            .collect()
    }

    /// Every minute, issues and renews the certificates deployed routes need.
    /// The gateway loop loads new certificates into `HAProxy`.
    async fn run_certificates(&self, cancellation: &CancellationToken) {
        let mut ticks = Ticker::new(CERTIFICATE_PERIOD);
        while ticks.tick(cancellation).await {
            let (desired, public) = if self.enabled() {
                match self.store.routing_table().await {
                    Ok(table) => (
                        self.dns_and_tailnet_hostnames(&table),
                        self.public_certificates(&table),
                    ),
                    Err(error) => {
                        log_error!(WARN, error, "could not read routes needing certificates");
                        continue;
                    }
                }
            } else {
                (BTreeSet::new(), BTreeSet::new())
            };
            self.maintain_certificates(&public, &desired, now_ms(), cancellation)
                .await;
        }
    }

    /// Every 10s, and as soon as any ingress setting changes,
    /// reconciles the gateway (see [`Self::refresh`]) and relays `HAProxy` logs.
    /// Failures are logged and retried on the next tick.
    async fn run_gateway(&self, cancellation: &CancellationToken) {
        let mut ticks = Ticker::new(GATEWAY_PERIOD);
        let mut settings = self.store.settings_changes();
        let mut current = settings.borrow_and_update().effective().ingress.clone();
        loop {
            tokio::select! {
                ticked = ticks.tick(cancellation) => if !ticked {
                    return;
                },
                () = self.tunnel_changed.notified() => {},
                Ok(()) = settings.changed() => {
                    let changed = settings.borrow_and_update().effective().ingress.clone();
                    if changed == current {
                        continue;
                    }
                    current = changed;
                }
            }
            let pass = async {
                if let Err(error) = self.refresh().await {
                    log_error!(WARN, error, "ingress reconciliation failed; will retry");
                }
                match tokio::time::timeout(LOG_RELAY_TIMEOUT, self.relay_logs()).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        log_error!(DEBUG, error, "could not read HAProxy diagnostics");
                    }
                    Err(_) => tracing::debug!("reading HAProxy diagnostics timed out"),
                }
            };
            if Box::pin(cancellation.run_until_cancelled(pass))
                .await
                .is_none()
            {
                return;
            }
        }
    }

    /// Every 15s, refreshes route status by probing HTTPS for acknowledged routes.
    async fn run_probes(&self, cancellation: &CancellationToken) {
        let mut ticks = Ticker::new(PROBE_PERIOD);
        while ticks.tick(cancellation).await {
            let probes = cancellation.run_until_cancelled(self.probe_routes());
            if probes.await.is_none() {
                return;
            }
        }
    }

    /// Reconciles the gateway for all applications under the writer lock,
    /// as its periodic pass does, e.g. to withdraw a stopped environment's
    /// routes before the stop is answered.
    pub(crate) async fn refresh(&self) -> Result<()> {
        let _guard = self.update.lock().await;
        *self.requester.lock().await = None;
        self.refresh_listeners();
        self.synchronize().await
    }

    /// Holds managed DNS records steady until the gateway has applied the new listeners.
    fn refresh_listeners(&self) {
        let next = self.store.settings().ingress;
        let mut current = self.listeners.write();
        if current.private != next.private {
            self.node.clear_status();
        }
        if current.public != next.public || current.private != next.private {
            self.gateway_converged
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }
        *current = next;
    }

    /// Reconciles the gateway for all applications.
    async fn synchronize(&self) -> Result<()> {
        self.synchronize_for(None).await
    }

    /// Converges the gateway with the durable routing table and updates health.
    ///
    /// When enabled: stops the tunnel if it can't run, the configuration file
    /// turns it off or public traffic is off, whatever happens to the gateway,
    /// verifies ingress networks, ensures the gateway container, applies routes
    /// and attachments, acknowledges the applied table, then ensures
    /// `cloudflared` and the apps node. When disabled: stops them and
    /// acknowledges the withdrawal. Callers must hold the writer lock. Network
    /// failures degrade health and fail the call only for `application` (or for
    /// any application when `None`). Tunnel and node failures degrade health
    /// without failing the call.
    async fn synchronize_for(&self, application: Option<&EnvironmentId>) -> Result<()> {
        let mut failures = BTreeMap::new();
        let mut stage = "read deployed routing configuration";
        let mut gateway = false;
        let mut accepted = None;
        let mut withdrawal = gateway::Withdrawal::BeforeVerification;
        let result: Result<()> = async {
            let table = accepted.insert(self.store.served_table().await?);
            if self.enabled() {
                let connects = (self.tunnel()).is_some_and(|t| t.credentials().is_some());
                let removed = match self.public_traffic() {
                    PublicTraffic::Tunnel if connects => Ok(()),
                    PublicTraffic::Direct if !self.tunnel_off => {
                        self.remove_tunnel_credentials().await
                    }
                    _ => self.remove_tunnel().await,
                };
                stage = "verify application ingress networks";
                let (routes, mut networks, rejected) = self.prepare_routes(table).await?;
                withdrawal = gateway::Withdrawal::AfterVerification;
                *table = routes;
                failures = rejected;
                stage = "prepare the HAProxy gateway";
                self.tcp.write().confirmed = false;
                self.ensure_gateway(table, &mut networks).await?;
                stage = "apply HAProxy routes and network attachments";
                self.configure_gateway(table, &networks).await?;
                stage = "record applied routes";
                self.store.acknowledge_routes(table).await?;
                gateway = true;
                self.gateway_converged
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                stage = "run cloudflared for the Cloudflare Tunnel";
                let tunnel = self.ensure_tunnel().await;
                if removed.is_err() {
                    stage = "stop the Cloudflare Tunnel";
                }
                removed.and(tunnel)?;
            } else {
                stage = "stop the disabled HAProxy gateway";
                let shutdown = self.stop_gateway().await;
                let removed = self.remove_tunnel_credentials().await;
                shutdown?;
                *self.tcp.write() = tcp::Tcp {
                    confirmed: true,
                    ..Default::default()
                };
                stage = "remove the Cloudflare Tunnel credentials";
                removed?;
                stage = "record withdrawn routes";
                self.store.acknowledge_routes(table).await?;
                gateway = true;
                self.gateway_converged
                    .store(true, std::sync::atomic::Ordering::SeqCst);
            }
            Ok(())
        }
        .await
        .map_err(|source| IngressError::Stage {
            stage,
            source: Box::new(source),
        });
        if !gateway && let Err(error) = self.withdraw_retired_listeners(withdrawal).await {
            log_error!(ERROR, error, "could not withdraw public TCP listeners");
        }
        let private = self
            .private_status(gateway, accepted.as_ref().unwrap_or(&RoutingTable::new()))
            .await;
        self.node.observe(&private);
        if (!private.enabled || !private.healthy)
            && let Some(table) = &accepted
            && let Err(error) = self.withdraw_node_ports(table).await
        {
            log_error!(ERROR, error, "could not withdraw private TCP forwards");
        }
        let public = self.public_status().await;
        let disconnected = matches!(
            public,
            PublicIngressStatus::Tunnel {
                connected: false,
                ..
            }
        );
        let healthy = result.is_ok() && failures.is_empty() && !disconnected;
        self.observe_availability(healthy, &private).await;
        let mut health = self.health.write().await;
        self.record_listener_health(&mut health, healthy, gateway, public, private);
        health.message = match &result {
            Ok(()) if !failures.is_empty() => format!(
                "Ingress degraded: {} application network(s) unavailable. See daemon logs for details.",
                failures.len()
            ),
            Ok(()) if disconnected => "HAProxy is running, but the Cloudflare Tunnel is not connected, so public routes are unreachable. See the tunnel's status".into(),
            Ok(()) if self.enabled() => {
                "HAProxy is running and routing configuration is applied".into()
            }
            Ok(()) => {
                "Public and private traffic are off in Settings; the gateway is stopped".into()
            }
            Err(error) => {
                log_error!(ERROR, *error, "managed ingress is unhealthy");
                let cause = error
                    .unmet()
                    .map_or_default(|unmet| format!(": {unmet}"));
                format!(
                    "Ingress unavailable: could not {stage}{cause}. See daemon logs for details."
                )
            }
        };
        result?;
        for (id, error) in failures {
            if application.is_none_or(|target| target == &id) {
                return Err(IngressError::ApplicationNetwork { id, message: error });
            }
        }
        Ok(())
    }

    /// Publishes the switches together with their observed health, and
    /// whether the pass applied the `gateway`. Discards stale probe results
    /// when a switch changes or shutdown is confirmed or lost.
    fn record_listener_health(
        &self,
        health: &mut IngressStatus,
        healthy: bool,
        gateway: bool,
        public: PublicIngressStatus,
        private: PrivateIngressStatus,
    ) {
        let enabled = self.enabled();
        let all = health.enabled != enabled || (!enabled && health.healthy != healthy);
        let public_changed = health.public.mode() != public.mode()
            || (public == PublicIngressStatus::Off && health.gateway != gateway);
        let private_changed = health.private.enabled != private.enabled
            || (!private.enabled && health.private.healthy != private.healthy);
        self.invalidate_probes(health, |visibility| {
            all || match visibility {
                Visibility::Public => public_changed,
                Visibility::Private => private_changed,
            }
        });
        health.enabled = enabled;
        health.healthy = healthy;
        health.gateway = gateway;
        health.public = public;
        health.private = private;
    }

    /// Marks the routes whose visibility `changed` gives pending, and drops
    /// the probes running for them. Does nothing if it gives none.
    fn invalidate_probes(&self, health: &mut IngressStatus, changed: impl Fn(Visibility) -> bool) {
        if ![Visibility::Public, Visibility::Private]
            .into_iter()
            .any(&changed)
        {
            return;
        }
        self.probe_generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        for route in &mut health.routes {
            if changed(route.visibility) {
                route.state = RouteState::Pending.into();
                route.message = "Waiting for a route check after a listener change".into();
            }
        }
    }

    /// Whether the gateway runs, or stopped, with the current listener and
    /// tunnel selection; false from a switch until a pass applies it.
    pub(crate) fn is_converged(&self) -> bool {
        self.gateway_converged
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Whether a gateway pass has finished since the daemon started, so the
    /// status reflects an observed gateway rather than the initial guess.
    pub(crate) fn reconciled(&self) -> bool {
        self.unavailable.lock().is_some()
    }

    /// Records whether ingress is available: the public side is `healthy` and
    /// the `private` listener too. Transitions become history, and sustained
    /// failures notify administrators, like other daemon dependencies.
    async fn observe_availability(&self, healthy: bool, private: &PrivateIngressStatus) {
        let failed = !(healthy && private.healthy);
        *self.unavailable.lock() = Some(failed);
        self.record_availability(failed, now_ms()).await;
    }

    /// Records whether ingress `failed` at `observed_ms` as the
    /// `ingress_unavailable` condition.
    async fn record_availability(&self, failed: bool, observed_ms: i64) {
        if let Err(error) = self
            .store
            .observe_condition(
                DiagnosticCode::IngressUnavailable.as_str(),
                None,
                failed,
                observed_ms,
                UNAVAILABLE_GAP_MS,
            )
            .await
        {
            log_error!(
                ERROR,
                error,
                "ingress health observation could not be recorded"
            );
        }
    }

    /// The private listener's health once the gateway is up: the apps node's
    /// state. Ensures the node, and once it runs, that it serves exactly the
    /// Services in `accepted`. While private traffic is off, removes a
    /// leftover node even when the gateway fails. Reports a stop once both
    /// the listener and node are gone. Callers hold the writer lock.
    async fn private_status(&self, gateway: bool, accepted: &RoutingTable) -> PrivateIngressStatus {
        let status = |healthy: bool, message: &str| PrivateIngressStatus {
            enabled: self.listeners.read().private,
            healthy,
            message: message.into(),
            ..PrivateIngressStatus::default()
        };
        if !self.enabled() {
            return if gateway {
                status(
                    true,
                    "Private traffic is off in Settings; the apps node is stopped",
                )
            } else {
                status(
                    false,
                    "Stopping the apps node is not confirmed; private routes may still be reachable from the tailnet. See ingress health",
                )
            };
        }
        let Some(node) = self.node() else {
            return match self.ensure_node(accepted).await {
                Ok(()) if gateway => status(
                    true,
                    "Private traffic is off in Settings; the apps node is stopped",
                ),
                Ok(()) => status(
                    false,
                    "Stopping the private listener is not confirmed. See ingress health",
                ),
                Err(error) => {
                    log_error!(
                        ERROR,
                        error,
                        "the disabled apps tailnet node could not be removed"
                    );
                    status(
                        false,
                        "Removing the apps node is not confirmed; private routes may still be reachable from the tailnet. See daemon logs for details.",
                    )
                }
            };
        };
        if !gateway {
            return status(
                false,
                "The gateway is unavailable, and with it the private listener. See ingress health",
            );
        }
        if let Err(error) = self.ensure_node(accepted).await {
            log_error!(ERROR, error, "apps tailnet node is unavailable");
            return status(
                false,
                "Apps node unavailable: could not run its container. See daemon logs for details.",
            );
        }
        let current = match self.node_status(node).await {
            Ok(current) => current,
            Err(error) => {
                log_error!(WARN, error, "apps tailnet node status is unavailable");
                return status(
                    false,
                    "Apps node starting: its LocalAPI did not answer yet. See daemon logs if this persists.",
                );
            }
        };
        if let Err(error) = self.configure_node(node, &current, accepted).await {
            log_error!(
                ERROR,
                error,
                "apps tailnet node's Tailscale Services are not configured"
            );
            return PrivateIngressStatus {
                healthy: false,
                message: "Apps node unavailable: could not configure its Tailscale Services. See daemon logs for details.".into(),
                ..current
            };
        }
        current
    }

    /// Recomputes per-route status, probing up to four routes concurrently. When
    /// ingress is enabled, only routes the gateway has acknowledged are probed and
    /// the rest stay pending; when disabled, routes report disabled (or failed while
    /// shutdown is unconfirmed).
    async fn probe_routes(&self) {
        let (generation, observed) = {
            let health = self.health.read().await;
            let observed = IngressStatus {
                enabled: health.enabled,
                healthy: health.healthy,
                gateway: health.gateway,
                public: health.public.clone(),
                private: health.private.clone(),
                ..IngressStatus::default()
            };
            (
                self.probe_generation
                    .load(std::sync::atomic::Ordering::Relaxed),
                observed,
            )
        };
        let (Ok(table), Ok(everything), Ok(applied)) = (
            self.store.served_table().await,
            self.store.routing_table().await,
            self.store.applied_table().await,
        ) else {
            return;
        };
        let applied = &applied;
        let Ok(exact) = self.exact_hostnames(&everything).await else {
            return;
        };
        let exact = &exact;
        let routes: Vec<_> = table
            .into_iter()
            .flat_map(|(id, routes)| routes.into_iter().map(move |route| (id.clone(), route)))
            .collect();
        let observed = &observed;
        let mut probes = stream::iter(routes)
            .map(|(id, route)| async move {
                let (state, mut message) = self
                    .route_state(&id, &route, exact, applied, observed)
                    .await;
                let dns = self.route_dns(&route.hostname);
                if let Some(problem) = dns.message.filter(|_| state != RouteState::Ready) {
                    message = format!("DNS records ({}): {problem}", dns.state);
                }
                let service = route
                    .hostname
                    .tailnet_service()
                    .filter(|_| route.visibility == Visibility::Private);
                RouteStatus {
                    tcp_ports: route.tcp_ports.clone(),
                    environment_id: id.clone(),
                    name: route.name.clone(),
                    hostname: route.hostname.to_string(),
                    visibility: route.visibility,
                    dns_state: match service {
                        Some(_) => DnsRecordState::Tailscale,
                        None => dns.state,
                    },
                    dns: match (service, route.visibility, self.tunnel()) {
                        (Some(service), ..) => DnsRecords::TailnetService {
                            service: service.to_string(),
                        },
                        (None, Visibility::Public, None) => DnsRecords::ServerAddresses {
                            addresses: self
                                .public_addresses()
                                .iter()
                                .map(ToString::to_string)
                                .collect(),
                        },
                        (None, Visibility::Public, Some(tunnel)) => DnsRecords::TunnelCname {
                            target: tunnel.hostname(),
                        },
                        (None, Visibility::Private, _) => DnsRecords::TailnetAddresses {
                            addresses: self.private_addresses(&route, &observed.private),
                        },
                    },
                    target: route.target,
                    state: state.into(),
                    message,
                }
            })
            .buffer_unordered(4);
        let mut statuses = Vec::new();
        while let Some(status) = probes.next().await {
            statuses.push(status);
        }
        statuses.sort_by(|a, b| a.hostname.cmp(&b.hostname));
        let mut health = self.health.write().await;
        if generation
            == self
                .probe_generation
                .load(std::sync::atomic::Ordering::Relaxed)
        {
            health.routes = statuses;
        }
    }

    /// One route's state and message. Private routes are disabled without
    /// private ingress, fail without a certificate, and wait for the apps
    /// node. A Tailscale Service requires a private route in the apps
    /// node's tailnet.
    async fn route_state(
        &self,
        id: &EnvironmentId,
        route: &ValidatedRoute,
        exact: &[Hostname],
        applied: &RoutingTable,
        observed: &IngressStatus,
    ) -> (RouteState, String) {
        let private = &observed.private;
        if !observed.enabled {
            return if observed.healthy {
                (
                    RouteState::Disabled,
                    "Public and private traffic are off in Settings".into(),
                )
            } else {
                (RouteState::Failed, "Gateway shutdown is not confirmed; routing may still be active. See ingress health".into())
            };
        }
        let is_private = route.visibility == Visibility::Private;
        let service = route.hostname.tailnet_service();
        if !is_private && service.is_some() {
            let message = "To use a Tailscale Service, set this route to private and redeploy";
            return (RouteState::Failed, message.into());
        }
        if is_private && !private.enabled {
            return if private.healthy {
                (
                    RouteState::Disabled,
                    "Private traffic is off in Settings, so this private route is not served"
                        .into(),
                )
            } else {
                (RouteState::Failed, private.message.clone())
            };
        }
        if !is_private && observed.public == PublicIngressStatus::Off {
            return if observed.gateway {
                (
                    RouteState::Disabled,
                    "Public traffic is off in Settings, so this public route is not served".into(),
                )
            } else {
                (RouteState::Failed, "Closing public traffic is not confirmed; this route may still be served. See ingress health".into())
            };
        }
        let managed = private
            .tailnet()
            .and_then(|tailnet| self.service_for(route, &tailnet));
        if let Some(problem) = service
            .as_ref()
            .or(managed.as_ref())
            .and_then(|service| self.tailnet_route_problem(route, service, private))
        {
            return (RouteState::Failed, problem);
        }
        if route.target.serves_http()
            && let Some(problem) = self.certificates.problem(&route.hostname)
        {
            let issuer = if service.is_some() {
                "Tailscale"
            } else if !is_private && route.hostname.wildcard().is_none() {
                "HTTP-01"
            } else {
                "DNS-01"
            };
            let message = format!("No {issuer} certificate: {problem}");
            return (RouteState::Failed, message);
        }
        if !applied
            .get(id)
            .is_some_and(|applied| applied.contains(route))
        {
            return (
                RouteState::Pending,
                "Waiting for the gateway configuration to be applied".into(),
            );
        }
        if !route.tcp_ports.is_empty() && self.node.tcp_blocked_environments.read().contains(id) {
            return (
                RouteState::Pending,
                "Waiting for the application's network before forwarding TCP".into(),
            );
        }
        if is_private && !private.healthy {
            return (RouteState::Pending, private.message.clone());
        }
        if !route.tcp_ports.is_empty() && private.tailnet().is_none() {
            return (
                RouteState::Pending,
                "Waiting for the apps node to identify its tailnet before forwarding TCP".into(),
            );
        }
        if service.is_none()
            && !route.tcp_ports.is_empty()
            && self.private_addresses(route, private).is_empty()
        {
            return (RouteState::Pending, "Waiting for a dedicated Tailscale Service. Enable automatic Service management and check the apps node.".into());
        }
        if !route.target.serves_http() {
            return (
                RouteState::Ready,
                "TCP forwarding configured. Check connectivity from an allowed tailnet device."
                    .into(),
            );
        }
        let result = tokio::time::timeout(PROBE_LOOKUP_TIMEOUT, async {
            let hostname = route
                .hostname
                .served(exact)
                .ok_or(IngressError::NoServedHostname)?;
            if service.is_some() {
                return self.probe_private_listener(&hostname).await;
            }
            let resolved = self.resolve(&route.hostname, &hostname).await?;
            if is_private {
                self.probe_private(
                    &hostname,
                    &resolved,
                    &self.private_addresses(route, private),
                )
                .await
            } else {
                self.probe_public(&hostname, &resolved).await
            }
        })
        .await
        .map_err(IngressError::RouteCheckTimedOut)
        .and_then(|result| result);
        match result {
            Ok(()) if let Some(service) = &service => (RouteState::Ready, format!("The apps node holds the certificate of {service} and the private listener serves trusted HTTPS; the tailnet hop and backend health are reported separately")),
            Ok(()) if is_private => (RouteState::Ready, "DNS matches the private addresses and the private listener serves trusted HTTPS; the tailnet hop and backend health are reported separately".into()),
            Ok(()) if self.tunnel().is_some() => (RouteState::Ready, "DNS and trusted HTTPS through the Cloudflare Tunnel verified from this daemon; backend health is reported separately".into()),
            Ok(()) => (RouteState::Ready, "DNS and trusted HTTPS verified from this daemon; backend health is reported separately".into()),
            Err(error) => {
                log_error!(
                    DEBUG,
                    error,
                    hostname=%route.hostname,
                    visibility=%route.visibility,
                    "HTTPS is not ready",
                );
                let message = match self.tunnel() {
                    _ if let Some(service) = &service => format!("Private HTTPS is not verified yet. Check that {service} is approved for the apps node in the Tailscale admin console, and certificate diagnostics in daemon logs"),
                    _ if is_private => "Private HTTPS is not verified yet. Check that DNS A/AAAA records match the route's tailnet addresses, and DNS-01 certificate diagnostics in daemon logs".into(),
                    Some(tunnel) => format!("Public HTTPS is not verified yet. Check the proxied CNAME record to {}, the tunnel's connection state, and daemon logs", tunnel.hostname()),
                    None => "Public HTTPS is not verified yet. Check DNS A/AAAA records, inbound ports 80/443, and certificate diagnostics in daemon logs".into(),
                };
                (RouteState::Pending, message)
            }
        }
    }

    /// Addresses `hostname`, served for `route`, resolves to for its check.
    /// While piqueld manages the route's records, or will once it can write
    /// them, the zone's authoritative nameservers answer, so the check sees
    /// what piqueld wrote rather than an answer this host cached before. In
    /// any other state, including before a records pass has seen the route,
    /// the host's resolver answers.
    async fn resolve(
        &self,
        route: &RouteHostname,
        hostname: &Hostname,
    ) -> Result<BTreeSet<IpAddr>> {
        if matches!(
            self.route_dns(route).state,
            DnsRecordState::Managed | DnsRecordState::Pending
        ) {
            return Ok(self
                .certificates
                .dns
                .resolve_authoritatively(hostname)
                .await?);
        }
        Ok(tokio::net::lookup_host((hostname.as_str(), 0))
            .await
            .map_err(|source| IngressError::Resolve {
                hostname: hostname.to_string(),
                source,
            })?
            .map(|address| address.ip())
            .collect())
    }

    /// Verifies a public route at its `resolved` addresses, pinned so the
    /// probe does not resolve `hostname` again.
    async fn probe_public(&self, hostname: &Hostname, resolved: &BTreeSet<IpAddr>) -> Result<()> {
        let addresses: Vec<SocketAddr> =
            resolved.iter().map(|ip| SocketAddr::new(*ip, 0)).collect();
        let client = Self::probe_client()
            .resolve_to_addrs(hostname.as_str(), &addresses)
            .build()?;
        self.probe_https(&client, &format!("https://{hostname}"))
            .await
    }

    /// Returns the dedicated Service's addresses for a domain with any TCP listeners.
    /// Otherwise returns the apps node's addresses.
    fn private_addresses(
        &self,
        route: &ValidatedRoute,
        private: &PrivateIngressStatus,
    ) -> Vec<String> {
        if route.tcp_ports.is_empty() {
            return private.addresses.clone();
        }
        self.dedicated_addresses(route, private)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    /// The virtual addresses of an owned TCP Service, empty while pending.
    fn dedicated_addresses(
        &self,
        route: &ValidatedRoute,
        private: &PrivateIngressStatus,
    ) -> Vec<IpAddr> {
        private
            .tailnet()
            .and_then(|domain| self.service_for(route, &domain))
            .and_then(|service| self.vip_addresses(&service))
            .unwrap_or_default()
    }

    /// Verifies a private route without crossing the tailnet:
    ///
    /// 1. Its `resolved` addresses must match the node or Service's tailnet
    ///    addresses.
    /// 2. The private listener, reached over the edge network with a PROXY
    ///    header naming a tailnet client and the hostname as SNI, must serve
    ///    a trusted certificate and this installation's probe endpoint.
    async fn probe_private(
        &self,
        hostname: &Hostname,
        resolved: &BTreeSet<IpAddr>,
        addresses: &[String],
    ) -> Result<()> {
        let expected: BTreeSet<IpAddr> = addresses
            .iter()
            .filter_map(|address| address.parse().ok())
            .collect();
        if expected.is_empty() || *resolved != expected {
            return Err(IngressError::DnsMismatch {
                resolved: resolved.clone(),
                expected,
            });
        }
        self.probe_private_listener(hostname).await
    }

    /// Verifies that the private listener, reached over the edge network with
    /// a PROXY header naming a tailnet client and `hostname` as SNI, serves a
    /// trusted certificate and this installation's probe endpoint.
    async fn probe_private_listener(&self, hostname: &Hostname) -> Result<()> {
        let (relay, _relay) = node::proxy_relay(self.private_listener().await?, PROBE_CLIENT)
            .await
            .map_err(IngressError::ProxyRelay)?;
        let client = Self::probe_client()
            .resolve(hostname.as_str(), relay)
            .build()?;
        self.probe_https(&client, &format!("https://{hostname}:{}", relay.port()))
            .await
    }

    /// Verifies DNS and trusted TLS by fetching the gateway's probe endpoint at
    /// `origin` and requiring this instance's identity (at most 256 bytes) as
    /// the body.
    ///
    /// ```text
    /// GET https://<hostname>/.well-known/piqueld-ingress  ->  200 "<instance_id>"
    /// ```
    async fn probe_https(&self, client: &reqwest::Client, origin: &str) -> Result<()> {
        let response = client.get(format!("{origin}{PROBE_PATH}")).send().await?;
        if !response.status().is_success() {
            return Err(IngressError::ProbeStatus(response.status()));
        }
        let mut body = response.bytes_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = body.next().await {
            let chunk = chunk?;
            if bytes.len() + chunk.len() > 256 {
                return Err(IngressError::ProbeBody);
            }
            bytes.extend(chunk);
        }
        if bytes != self.instance_id.as_bytes() {
            return Err(IngressError::OtherGateway);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
