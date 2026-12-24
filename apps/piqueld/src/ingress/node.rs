//! The apps tailnet node: a Tailscale container on the gateway's edge network
//! that carries private routes' traffic. Unlike the daemon's own node
//! (`crate::tailnet`), it passes raw TLS through to Caddy.
//!
//! Its serve configuration forwards tailnet TCP 443 and 80 to the gateway's
//! private listener behind a PROXY v2 header carrying the client's address,
//! on its own addresses and on each Tailscale Service it advertises:
//!
//! ```text
//! tailnet :443 -> <gateway>:8443 (HTTPS)    tailnet :80 -> <gateway>:8081 (HTTP -> HTTPS)
//! ```
//!
//! It runs as the daemon's user with no capabilities and a read-only root, and
//! survives daemon restarts. Its files live under `<data_dir>/ingress/tailscale`:
//!
//! ```text
//! state/                  node identity and preferences
//! run/tailscaled.sock     LocalAPI, read for status and peer identities
//! config/serve.json       serve configuration, owned by piqueld
//! config/auth-key         first-login auth key (0600), when configured
//! ```
//!
//! Changes are daemon-scoped journal actions; a container whose spec hash differs
//! is replaced.

use super::{Ingress, TAILSCALE_IMAGE, gateway::TMPFS};
use super::{IngressError, Result};
use crate::tailnet::ProxyListener;
use piqueld_config::directories::PrivateFile;
use piqueld_config::tailscale::LocalApi;
use piqueld_config::{Credential, PrivateIngressConfig};
use piqueld_core::Phase;
use piqueld_core::api::PrivateIngressStatus;
use piqueld_core::manifest::{Hostname, TailnetService, Visibility};
use piqueld_core::tailnet::BackendState;
use piqueld_store::ingress::RoutingTable;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    path::PathBuf,
};
use tokio::{net::TcpListener, task::JoinSet};

/// Ports of the gateway's private listener, never published on the host.
pub(super) const PRIVATE_HTTPS_PORT: u16 = 8443;
/// Port the private listener serves plain HTTP on, from inside the edge network.
pub(super) const PRIVATE_HTTP_PORT: u16 = 8081;
/// Tailscale's address ranges. The private listener completes TLS only for
/// clients in them, which only a PROXY header from the edge network can claim.
pub(super) const TAILNET_RANGES: [&str; 2] = ["100.64.0.0/10", "fd7a:115c:a1e0::/48"];
/// Marks the node container with a fingerprint of its auth key, so a changed
/// key replaces the container. Auth keys are random, so it reveals nothing.
const AUTH_KEY_LABEL: &str = "io.piqueld.ingress-auth-key";

/// The configured apps node.
pub(super) struct Node {
    /// Node name, which becomes `<hostname>.<tailnet>.ts.net`.
    hostname: String,
    /// Auth key for the first login.
    auth_key: Option<Credential>,
    /// The node's `LocalAPI`, over the socket in its `run` directory.
    api: LocalApi,
    /// Pending login link for settings managers.
    login_url: parking_lot::Mutex<Option<String>>,
    /// Stable Tailscale device ID reported by `LocalAPI` status once logged in.
    device_id: parking_lot::RwLock<Option<String>>,
    /// When the private listener was first seen down without waiting for a
    /// person (see [`Self::observe`]); `None` while it isn't.
    down_since: parking_lot::Mutex<Option<tokio::time::Instant>>,
}

/// How long the gateway and the node may take to come up, over several
/// gateway passes, before the private listener has failed.
const START_GRACE: std::time::Duration = std::time::Duration::from_mins(1);

impl Node {
    /// The node for `[ingress.private]`.
    /// `directory` is the ingress directory.
    pub(super) fn new(config: &PrivateIngressConfig, directory: &std::path::Path) -> Self {
        Self {
            hostname: config.hostname.clone(),
            auth_key: config.auth_key.clone(),
            api: LocalApi::new(
                Self::socket(directory),
                piqueld_docker::DockerTimeout::Request.duration(),
            ),
            login_url: parking_lot::Mutex::new(None),
            device_id: parking_lot::RwLock::new(None),
            down_since: parking_lot::Mutex::new(None),
        }
    }

    /// The node's `LocalAPI` socket, below the ingress `directory`.
    pub(super) fn socket(directory: &std::path::Path) -> PathBuf {
        directory.join("tailscale/run/tailscaled.sock")
    }

    /// This node's `LocalAPI` socket.
    pub(super) fn socket_path(&self) -> &std::path::Path {
        self.api.socket()
    }

    /// Notes the private listener's `status` after a gateway pass. A login
    /// waits for a person once it has a link, unless the node has a static
    /// auth key.
    pub(super) fn observe(&self, status: &PrivateIngressStatus) {
        let mut down_since = self.down_since.lock();
        let awaits_person = match BackendState::from(status.state.clone()) {
            BackendState::NeedsLogin => {
                !self.has_static_auth_key() && self.login_url.lock().is_some()
            }
            state => state == BackendState::NeedsMachineAuth,
        };
        if !status.enabled || status.healthy || awaits_person {
            *down_since = None;
        } else {
            down_since.get_or_insert_with(tokio::time::Instant::now);
        }
    }

    /// Whether the private listener has been down for [`START_GRACE`] without
    /// waiting for a person.
    pub(super) fn failed(&self) -> bool {
        self.down_since
            .lock()
            .is_some_and(|since| since.elapsed() >= START_GRACE)
    }

    /// Drops the login, device identity and failure when the listener changes.
    pub(super) fn clear_status(&self) {
        *self.down_since.lock() = None;
        *self.device_id.write() = None;
        *self.login_url.lock() = None;
    }

    /// Stable Tailscale device ID last reported by `LocalAPI` status.
    pub(super) fn node_id(&self) -> Option<String> {
        self.device_id.read().clone()
    }

    /// Records the node's stable Tailscale device ID in tests.
    #[cfg(test)]
    pub(super) fn set_node_id(&self, id: impl Into<String>) {
        *self.device_id.write() = Some(id.into());
    }

    /// Whether `[ingress.private] auth_key_file` provides a static auth key.
    pub(super) fn has_static_auth_key(&self) -> bool {
        self.auth_key.is_some()
    }

    /// Logs a `NeedsLogin` node into the tailnet using a minted auth key.
    pub(super) async fn login_with_auth_key(&self, auth_key: &str) -> Result<()> {
        self.api
            .start_with_auth_key(auth_key)
            .await
            .map_err(IngressError::NodeLogin)
    }
}

impl Ingress {
    /// The node's container name.
    pub(super) fn node_name(&self) -> String {
        format!("{}-tailscale", self.name)
    }

    /// `<data_dir>/ingress/tailscale`.
    fn node_directory(&self) -> PathBuf {
        self.directory.join("tailscale")
    }

    /// `<data_dir>/ingress/tailscale/config/serve.json`.
    fn serve_file(&self) -> PathBuf {
        self.node_directory().join("config/serve.json")
    }

    /// Forwards tailnet TCP 443 and 80 to the private listener with PROXY v2,
    /// on the node's own addresses and on each of `services`.
    ///
    /// ```text
    /// {"TCP":{"443":{"TCPForward":"<gateway>:8443","ProxyProtocol":2},"80":{...:8081}},
    ///  "Services":{"svc:notes":{"TCP":{"443":{...},"80":{...}}}}}
    /// ```
    pub(super) fn serve_configuration(&self, services: &BTreeSet<TailnetService>) -> Value {
        let forward =
            |port: u16| json!({"TCPForward":format!("{}:{port}", self.name),"ProxyProtocol":2});
        let tcp = json!({"443":forward(PRIVATE_HTTPS_PORT),"80":forward(PRIVATE_HTTP_PORT)});
        let mut configuration = json!({"TCP":tcp});
        if !services.is_empty() {
            configuration["Services"] = services
                .iter()
                .map(|service| (service.to_string(), json!({"TCP":tcp})))
                .collect();
        }
        configuration
    }

    /// The Tailscale Services the private routes of `table` name in the apps
    /// node's tailnet, once the node has reported its DNS name. A service in
    /// another tailnet is never advertised; its route reports why.
    pub(super) async fn tailnet_services(&self, table: &RoutingTable) -> BTreeSet<TailnetService> {
        let Some(tailnet) = self.health.read().await.private.tailnet() else {
            return BTreeSet::new();
        };
        Self::services_in(table, &tailnet)
    }

    /// Lists the Services in `table` that belong to `tailnet`.
    pub(super) fn services_in(
        table: &RoutingTable,
        tailnet: &Hostname,
    ) -> BTreeSet<TailnetService> {
        table
            .values()
            .flatten()
            .filter(|route| route.visibility == Visibility::Private)
            .filter_map(|route| route.hostname.tailnet_service())
            .filter(|service| service.tailnet() == tailnet)
            .collect()
    }

    /// Builds the hardened node container spec (see [`Self::managed_spec`]):
    /// userspace networking, and the node's directories bind-mounted. Like
    /// the gateway's, the spec's own hash is stored in `CONFIGURATION_LABEL`
    /// to detect drift.
    pub(super) fn node_spec(&self, node: &Node) -> Value {
        let directory = self.node_directory();
        let binds: Vec<_> = [("state", ""), ("run", ""), ("config", ":ro")]
            .into_iter()
            .map(|(name, mode)| format!("{}:/{name}{mode}", directory.join(name).display()))
            .collect();
        let mut environment = vec![
            "TS_STATE_DIR=/state".to_owned(),
            "TS_SOCKET=/run/tailscaled.sock".to_owned(),
            "TS_USERSPACE=true".to_owned(),
            format!("TS_HOSTNAME={}", node.hostname),
            "TS_SERVE_CONFIG=/config/serve.json".to_owned(),
            "TS_ACCEPT_DNS=false".to_owned(),
            "TS_AUTH_ONCE=true".to_owned(),
            "TS_BOOT_TIMEOUT=24h".to_owned(),
        ];
        let mut labels = self.labels();
        if let Some(key) = &node.auth_key {
            environment.push("TS_AUTHKEY=file:/config/auth-key".to_owned());
            labels[AUTH_KEY_LABEL] = Self::fingerprint(key).into();
        }
        let mut spec = self.managed_spec(
            TAILSCALE_IMAGE,
            json!(["/usr/local/bin/containerboot"]),
            json!(environment),
            labels,
            json!(binds),
        );
        spec["HostConfig"]["Tmpfs"] = json!({"/tmp": TMPFS});
        Self::label_hash(&mut spec);
        spec
    }

    /// Ensures a running node matching the current spec for `accepted`,
    /// or none while private traffic is off. Runs after the gateway,
    /// whose edge network the node joins.
    pub(super) async fn ensure_node(&self, accepted: &RoutingTable) -> Result<()> {
        let name = self.node_name();
        let Some(node) = self.node() else {
            return self.remove_stale_container(&name).await;
        };
        self.ensure_container(
            &name,
            &self.node_spec(node),
            Phase::IngressStartTailnet,
            self.prepare_node(node, accepted),
        )
        .await
    }

    /// Configures and advertises the accepted routes in the running node's
    /// current tailnet. Leaves both unchanged until the node reports its name.
    pub(super) async fn configure_node(
        &self,
        node: &Node,
        current: &PrivateIngressStatus,
        accepted: &RoutingTable,
    ) -> Result<()> {
        let Some(tailnet) = current.tailnet().filter(|_| current.healthy) else {
            return Ok(());
        };
        let services = Self::services_in(accepted, &tailnet);
        let serve = serde_json::to_vec(&self.serve_configuration(&services))?;
        let served = tokio::fs::read(self.serve_file()).await.ok().as_ref() == Some(&serve);
        let wanted: Vec<String> = services.iter().map(ToString::to_string).collect();
        let advertised: BTreeSet<String> = (node.api.advertised_services().await)
            .map_err(IngressError::AdvertiseServices)?
            .into_iter()
            .collect();
        let advertising = advertised.iter().eq(&wanted);
        if served && advertising {
            return Ok(());
        }
        let journal = self
            .journal(Phase::IngressConfigureRoutes, &self.node_name())
            .await?;
        let result = async {
            journal.request().await?;
            if !served {
                PrivateFile::at(self.serve_file()).write(serve).await?;
            }
            if !advertising {
                (node.api.advertise_services(&wanted).await)
                    .map_err(IngressError::AdvertiseServices)?;
            }
            tracing::info!(services=?wanted, "configured the apps node's Tailscale Services");
            Ok(())
        }
        .await;
        journal.finish(result).await
    }

    /// Prepares the node's directories, serve configuration for `accepted`,
    /// auth key, and image.
    async fn prepare_node(&self, node: &Node, accepted: &RoutingTable) -> Result<()> {
        let directory = self.node_directory();
        for name in ["", "state", "run", "config"] {
            piqueld_config::directories::prepare_data_dir(&directory.join(name)).await?;
        }
        let config = directory.join("config");
        let services = self.tailnet_services(accepted).await;
        PrivateFile::at(self.serve_file())
            .write(serde_json::to_vec(&self.serve_configuration(&services))?)
            .await?;
        let key = PrivateFile::at(config.join("auth-key"));
        match &node.auth_key {
            Some(key_value) => key.write(key_value.expose()).await?,
            None => key.remove().await.map_err(IngressError::RemoveAuthKey)?,
        }
        self.ensure_image(TAILSCALE_IMAGE).await
    }

    /// The current apps-node login link for a settings manager; `None` once
    /// the node has failed.
    pub(crate) fn apps_login_url(&self) -> Option<String> {
        let node = self.node().filter(|node| !node.failed())?;
        node.login_url.lock().clone()
    }

    /// The node's login state and tailnet addresses from its `LocalAPI`.
    pub(super) async fn node_status(&self, node: &Node) -> Result<PrivateIngressStatus> {
        let status = node.api.status().await.map_err(IngressError::NodeStatus)?;
        *node.device_id.write() = status.node_id().map(str::to_owned);
        *node.login_url.lock() = (status.backend_state == BackendState::NeedsLogin
            && !status.auth_url.is_empty())
        .then(|| status.auth_url.clone());
        let running = status.running();
        Ok(PrivateIngressStatus {
            enabled: true,
            healthy: running,
            message: if running {
                "The apps node is on the tailnet and forwards to the private listener".into()
            } else if status.backend_state == BackendState::NeedsLogin && node.has_static_auth_key()
            {
                "Tailscale hasn't accepted the apps node's key in `[ingress.private] auth_key_file`"
                    .into()
            } else if status.backend_state == BackendState::NeedsLogin && status.auth_url.is_empty()
            {
                "The apps node waits for a login link from Tailscale".into()
            } else if status.backend_state == BackendState::NeedsLogin {
                "The apps node needs login: open Settings → Connections → Tailscale".into()
            } else if status.backend_state == BackendState::NeedsMachineAuth {
                format!("The apps node {}", crate::tailnet::MACHINE_APPROVAL)
            } else {
                format!("The apps node is {}", status.backend_state)
            },
            dns_name: status.dns_name(),
            addresses: status
                .addresses()
                .map(|address| address.to_string())
                .collect(),
            state: status.backend_state.to_string(),
            services_api: None,
        })
    }
}

/// A loopback relay that prefixes every connection to `target` with a PROXY v2
/// header naming `client` (see [`ProxyListener::header`]), as the apps node
/// does. An IPv6 `target` is announced as the unspecified IPv4 address. It
/// stops when the returned set is dropped.
pub(super) async fn proxy_relay(
    target: SocketAddr,
    client: SocketAddrV4,
) -> std::io::Result<(SocketAddr, JoinSet<()>)> {
    use tokio::io::AsyncWriteExt;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let address = listener.local_addr()?;
    let destination = match target.ip() {
        IpAddr::V4(ip) => ip,
        IpAddr::V6(_) => Ipv4Addr::UNSPECIFIED,
    };
    let header = ProxyListener::header(client, SocketAddrV4::new(destination, target.port()));
    let mut relay = JoinSet::new();
    relay.spawn(async move {
        let mut connections = JoinSet::new();
        while let Ok((mut inbound, _)) = listener.accept().await {
            while connections.try_join_next().is_some() {}
            let header = header.clone();
            connections.spawn(async move {
                let result = async {
                    let mut outbound = tokio::net::TcpStream::connect(target).await?;
                    outbound.write_all(&header).await?;
                    tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await
                }
                .await;
                if let Err(error) = result {
                    log_error!(DEBUG, error, %target, "PROXY relay connection ended");
                }
            });
        }
    });
    Ok((address, relay))
}

/// An IP subnet such as `10.0.3.0/24`, as Docker reports network ranges.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Subnet {
    /// Network address of the subnet.
    address: IpAddr,
    /// Length of the subnet's prefix, in bits.
    prefix: u8,
}

/// An ingress network's subnet overlaps the tailnet ranges, so its
/// containers could pass for tailnet clients on the private listener.
#[derive(Debug, thiserror::Error)]
#[error(
    "ingress network subnet {subnet} overlaps the tailnet ranges the private listener trusts; this environment's routes are withdrawn until Swarm allocates its network outside 100.64.0.0/10 and fd7a:115c:a1e0::/48"
)]
pub struct TailnetOverlap {
    /// The overlapping subnet, as Docker reported it.
    pub subnet: String,
}

impl Subnet {
    /// Parses `<address>/<prefix length>`.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let (address, prefix) = text.split_once('/')?;
        let address: IpAddr = address.parse().ok()?;
        let prefix: u8 = prefix.parse().ok()?;
        let bits = if address.is_ipv4() { 32 } else { 128 };
        (prefix <= bits).then_some(Self { address, prefix })
    }

    /// Whether the subnets share an address: the shorter prefix of the two
    /// selects the same network in both.
    fn overlaps(self, other: Self) -> bool {
        let prefix = u32::from(self.prefix.min(other.prefix));
        match (self.address, other.address) {
            (IpAddr::V4(a), IpAddr::V4(b)) => {
                let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
                u32::from(a) & mask == u32::from(b) & mask
            }
            (IpAddr::V6(a), IpAddr::V6(b)) => {
                let mask = u128::MAX.checked_shl(128 - prefix).unwrap_or(0);
                u128::from(a) & mask == u128::from(b) & mask
            }
            _ => false,
        }
    }

    /// Whether any address of the subnet lies in [`TAILNET_RANGES`].
    pub(super) fn overlaps_tailnet(self) -> bool {
        TAILNET_RANGES
            .iter()
            .filter_map(|range| Self::parse(range))
            .any(|range| self.overlaps(range))
    }
}

#[cfg(test)]
mod tests {
    use super::Subnet;

    #[test]
    fn subnets_overlapping_the_tailnet_ranges_are_detected() {
        for (subnet, overlaps) in [
            ("10.0.3.0/24", false),
            ("172.18.0.0/16", false),
            ("100.64.5.0/24", true),
            ("100.0.0.0/8", true),
            ("100.128.0.0/16", false),
            ("0.0.0.0/0", true),
            ("fd7a:115c:a1e0:ab12::/64", true),
            ("fd00::/8", true),
            ("fd7b::/16", false),
        ] {
            let parsed = Subnet::parse(subnet).expect("the subnet parses");
            assert_eq!(parsed.overlaps_tailnet(), overlaps, "{subnet}");
        }
        for invalid in ["10.0.0.0", "10.0.0.0/33", "::/129", "nonsense/8"] {
            assert_eq!(Subnet::parse(invalid), None, "{invalid}");
        }
    }
}
