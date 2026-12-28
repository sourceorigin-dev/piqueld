//! The Swarm's nodes: this engine, its only manager, and the other machines
//! that join it, each reached through its own Docker Engine (see
//! [`piqueld_core::machines`]).
//!
//! A machine joins by hand. Before each change, the topology check finds the
//! nodes that joined without a name, asks each machine's engine for its node
//! ID, and labels the node it matches with the machine's name. Every other
//! node must be a worker carrying the name of a machine: anything else fails
//! closed with [`DockerError::IncompatibleSwarm`].
use super::{BollardDocker, BollardResult, DockerError};
use bollard::models::{Node, NodeSpecAvailabilityEnum, NodeSpecRoleEnum, Reachability};
use bollard::query_parameters::{
    DeleteNodeOptions, LeaveSwarmOptions, ListNodesOptions, UpdateNodeOptions,
};
use piqueld_core::api::{MachineHealth, NodeState, SwarmAddress};
use piqueld_core::machines::{EngineEndpoint, MachineName, NODE_LABEL};
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

/// The port the manager listens on for other machines, Docker's default.
const SWARM_PORT: u16 = 2377;
/// Longest another machine's engine gets to answer: it may be off, and the
/// topology check runs before every change.
const MACHINE_TIMEOUT: Duration = Duration::from_secs(3);

/// The other machines of the Swarm, by name, each with its Docker Engine,
/// and the address the Swarm's manager listens on and advertises to them.
/// The machines change while the daemon runs (see [`Self::set_machines`]).
#[derive(Default)]
pub struct Nodes {
    /// `docker.swarm_address`; without it, the Swarm is initialized on
    /// loopback, where no other machine can join it.
    address: Option<IpAddr>,
    /// Each machine's Docker Engine, the host left out.
    machines: parking_lot::RwLock<BTreeMap<MachineName, BollardDocker>>,
}

impl Nodes {
    /// A Swarm listening on `address`, without other machines yet.
    #[must_use]
    pub fn new(address: Option<IpAddr>) -> Self {
        Self {
            address,
            machines: parking_lot::RwLock::default(),
        }
    }

    /// Makes `machines` the other machines of the Swarm, each reached at its
    /// endpoint. A machine whose endpoint didn't change keeps its
    /// connection.
    pub fn set_machines(&self, machines: impl IntoIterator<Item = (MachineName, EngineEndpoint)>) {
        let mut current = self.machines.write();
        *current = machines
            .into_iter()
            .map(|(name, endpoint)| {
                let engine = current
                    .get(&name)
                    .filter(|engine| engine.endpoint() == Some(&endpoint))
                    .cloned()
                    .unwrap_or_else(|| BollardDocker::connect_tcp(endpoint));
                (name, engine)
            })
            .collect();
    }

    /// The other machines now, each with its engine.
    fn machines(&self) -> Vec<(MachineName, BollardDocker)> {
        self.machines
            .read()
            .iter()
            .map(|(name, engine)| (name.clone(), engine.clone()))
            .collect()
    }

    /// The request initializing a Swarm on `address`, its data path
    /// included, or only on loopback without one.
    fn init_request(&self) -> bollard::models::SwarmInitRequest {
        let address = self.address.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        bollard::models::SwarmInitRequest {
            listen_addr: Some(SocketAddr::new(address, SWARM_PORT).to_string()),
            advertise_addr: Some(address.to_string()),
            data_path_addr: self.address.map(|address| address.to_string()),
            ..Default::default()
        }
    }

    /// Checks that `nodes` are `own`, the Swarm's only manager, ready,
    /// reachable and active, and workers each carrying a distinct machine
    /// name. Returns why they aren't.
    fn check(&self, own: &str, nodes: &[Node]) -> Result<(), String> {
        if !nodes.iter().any(|node| node.id.as_deref() == Some(own)) {
            return Err("this engine is not a node of its Swarm".into());
        }
        let machines = self.machines.read();
        let mut named = BTreeMap::new();
        for node in nodes {
            let role = node.spec.as_ref().and_then(|spec| spec.role);
            if node.id.as_deref() == Some(own) {
                if !Self::ready_manager(node) {
                    return Err("this engine is not a ready, reachable, active manager".into());
                }
                continue;
            }
            let described = Self::describe(node);
            if role != Some(NodeSpecRoleEnum::WORKER) {
                return Err(format!("{described} is another manager"));
            }
            let name = Self::name(node)
                .filter(|name| machines.contains_key(name))
                .ok_or_else(|| format!("{described} is no machine, or its engine didn't answer"))?;
            if let Some(other) = named.insert(name.clone(), described.clone()) {
                return Err(format!("{described} and {other} are both {name}"));
            }
        }
        Ok(())
    }

    /// Whether `node`, this engine's, is a ready, reachable, active manager.
    fn ready_manager(node: &Node) -> bool {
        node.spec.as_ref().and_then(|spec| spec.role) == Some(NodeSpecRoleEnum::MANAGER)
            && node.spec.as_ref().and_then(|spec| spec.availability)
                == Some(NodeSpecAvailabilityEnum::ACTIVE)
            && Self::ready(node)
            && node
                .manager_status
                .as_ref()
                .and_then(|status| status.reachability)
                == Some(Reachability::REACHABLE)
    }

    /// The machine `node` is, by its label.
    fn name(node: &Node) -> Option<MachineName> {
        let labels = node.spec.as_ref()?.labels.as_ref()?;
        MachineName::parse(labels.get(NODE_LABEL)?).ok()
    }

    /// Whether Swarm hears from `node`.
    fn ready(node: &Node) -> bool {
        node.status.as_ref().and_then(|status| status.state)
            == Some(bollard::models::NodeState::READY)
    }

    /// Names `node` in messages by its hostname and ID.
    fn describe(node: &Node) -> String {
        format!(
            "node {} ({})",
            node.description
                .as_ref()
                .and_then(|description| description.hostname.as_deref())
                .unwrap_or("without a hostname"),
            node.id.as_deref().unwrap_or_default()
        )
    }
}

impl BollardDocker {
    /// Uses `nodes` as the Swarm's other machines and address.
    #[must_use]
    pub fn with_nodes(mut self, nodes: std::sync::Arc<Nodes>) -> Self {
        self.nodes = nodes;
        self
    }

    /// The Swarm's other machines and address, to change the machines as
    /// they change.
    #[must_use]
    pub fn nodes(&self) -> &std::sync::Arc<Nodes> {
        &self.nodes
    }

    /// The endpoint of another machine's engine; `None` for this host's.
    fn endpoint(&self) -> Option<&EngineEndpoint> {
        match &self.address {
            super::EngineAddress::Tcp(endpoint) => Some(endpoint),
            super::EngineAddress::Socket(_) => None,
        }
    }

    /// Whether this engine, another machine's, answers within
    /// [`MACHINE_TIMEOUT`], or why not.
    async fn answers(&self) -> Result<(), String> {
        let client = self.client().map_err(|error| error.to_string())?;
        tokio::time::timeout(MACHINE_TIMEOUT, client.ping())
            .await
            .map_err(|_elapsed| format!("no answer within {} seconds", MACHINE_TIMEOUT.as_secs()))?
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Initializes this engine as the manager of a new Swarm, on
    /// `docker.swarm_address` or loopback.
    pub(super) async fn init_swarm(&self) -> Result<(), DockerError> {
        self.client()?
            .init_swarm(self.nodes.init_request())
            .await
            .or_request("initialize Docker Swarm")?;
        Ok(())
    }

    /// Leaves the Swarm, deleting every service, network, secret and config
    /// it holds, then initializes a new one on `docker.swarm_address`.
    /// Containers stop with their services; volumes and images stay. Only
    /// `piqueld swarm recreate` calls it, while the daemon is stopped.
    ///
    /// # Errors
    /// Without `docker.swarm_address`, or when Docker refuses.
    pub async fn recreate_swarm(&self) -> Result<IpAddr, DockerError> {
        let address = self
            .nodes
            .address
            .ok_or(DockerError::Validation("read docker.swarm_address"))?;
        let swarm = self.swarm_info("inspect Docker Swarm state").await?;
        if swarm.local_node_state != Some(bollard::models::LocalNodeState::INACTIVE) {
            self.client()?
                .leave_swarm(Some(LeaveSwarmOptions { force: true }))
                .await
                .or_request("leave Docker Swarm")?;
        }
        self.init_swarm().await?;
        Ok(address)
    }

    /// The address the Swarm's manager advertises to other machines: where
    /// they reconnect after a restart, which Swarm never changes.
    ///
    /// # Errors
    /// When Docker can't be read, or this engine isn't the manager.
    pub async fn swarm_address(&self) -> Result<Option<IpAddr>, DockerError> {
        let own = self.local_node_id().await?;
        Ok(self
            .swarm_nodes()
            .await?
            .iter()
            .find(|node| node.id.as_deref() == Some(own.as_str()))
            .and_then(|node| node.manager_status.as_ref()?.addr.as_deref())
            .and_then(|address| address.parse::<SocketAddr>().ok())
            .map(|address| address.ip()))
    }

    /// Checks that the Swarm is one the daemon runs on (see
    /// [`Nodes::check`]), after naming the machines that joined since the
    /// last check.
    pub(super) async fn validate_topology(&self) -> Result<(), DockerError> {
        let own = self.local_node_id().await?;
        let mut nodes = self.swarm_nodes().await?;
        if self.name_machines(&own, &nodes).await? {
            nodes = self.swarm_nodes().await?;
        }
        self.nodes.check(&own, &nodes).map_err(|reason| {
            tracing::warn!(reason, "the Swarm has a node that is no machine");
            DockerError::IncompatibleSwarm
        })
    }

    /// Lists the Swarm's nodes.
    async fn swarm_nodes(&self) -> Result<Vec<Node>, DockerError> {
        self.client()?
            .list_nodes(None::<ListNodesOptions>)
            .await
            .or_request("list Swarm nodes")
    }

    /// Labels each machine's node, the one its engine reports, with its
    /// name, and removes every other node carrying that name: a machine that
    /// joins again gets a new ID, and the node it left keeps its name, even
    /// while Swarm still counts it ready. Returns whether any node changed.
    /// Engines are only asked while a node has no name or shares one, so a
    /// machine that's off slows nothing down.
    async fn name_machines(&self, own: &str, nodes: &[Node]) -> Result<bool, DockerError> {
        let mut names = BTreeSet::new();
        if nodes
            .iter()
            .filter(|node| node.id.as_deref() != Some(own))
            .all(|node| Nodes::name(node).is_some_and(|name| names.insert(name)))
        {
            return Ok(false);
        }
        let machines = self.nodes.machines();
        let ids = futures_util::future::join_all(machines.iter().map(async |(name, engine)| {
            let id = tokio::time::timeout(MACHINE_TIMEOUT, engine.swarm_info("identify a machine"))
                .await
                .ok()
                .and_then(Result::ok)
                .and_then(|swarm| swarm.node_id)
                .filter(|id| !id.is_empty() && id != own);
            (name, id)
        }))
        .await;
        let mut changed = false;
        for (name, id) in &ids {
            let Some(node) = nodes.iter().find(|node| id.is_some() && node.id == *id) else {
                continue;
            };
            for stale in nodes
                .iter()
                .filter(|other| other.id != *id && Nodes::name(other).as_ref() == Some(*name))
            {
                self.client()?
                    .delete_node(
                        stale.id.as_deref().unwrap_or_default(),
                        Some(DeleteNodeOptions { force: true }),
                    )
                    .await
                    .or_request("remove a machine's earlier node")?;
                tracing::info!(machine = %name, node = Nodes::describe(stale), "removed a machine's earlier node");
                changed = true;
            }
            if Nodes::name(node).as_ref() != Some(*name) {
                self.name_node(node, name).await?;
                tracing::info!(machine = %name, node = Nodes::describe(node), "matched a machine's node");
                changed = true;
            }
        }
        Ok(changed)
    }

    /// Labels `node` as the machine `name`, keeping its other settings.
    async fn name_node(&self, node: &Node, name: &MachineName) -> Result<(), DockerError> {
        let mut spec = node.spec.clone().unwrap_or_default();
        spec.labels
            .get_or_insert_default()
            .insert(NODE_LABEL.into(), name.to_string());
        let version = node
            .version
            .as_ref()
            .and_then(|version| version.index)
            .and_then(|index| i64::try_from(index).ok())
            .ok_or(DockerError::Request("read a node's version"))?;
        self.client()?
            .update_node(
                node.id.as_deref().unwrap_or_default(),
                spec,
                UpdateNodeOptions { version },
            )
            .await
            .or_request("name a machine's node")
    }

    /// The Swarm's address, and what Swarm and each machine's engine report
    /// about it, the host included, after naming the machines that joined
    /// since the last check. A machine's engine is asked whether it answers,
    /// unless Swarm reports its node down.
    pub async fn machine_health(&self) -> (SwarmAddress, BTreeMap<MachineName, MachineHealth>) {
        let read = async || {
            tokio::time::timeout(MACHINE_TIMEOUT, async {
                (
                    self.swarm_address().await.ok().flatten(),
                    self.swarm_nodes().await.ok(),
                    self.local_node_id().await.ok(),
                )
            })
            .await
            .unwrap_or_default()
        };
        let (mut advertised, mut nodes, mut own) = read().await;
        if let (Some(id), Some(listed)) = (&own, &nodes)
            && self.name_machines(id, listed).await.unwrap_or_default()
        {
            (advertised, nodes, own) = read().await;
        }
        let node_state = |node: Option<&Node>| match (nodes.is_some(), node) {
            (false, _) => NodeState::Unknown,
            (true, None) => NodeState::NotJoined,
            (true, Some(node)) if Nodes::ready(node) => NodeState::Ready,
            (true, Some(_)) => NodeState::Down,
        };
        let find =
            |predicate: &dyn Fn(&Node) -> bool| nodes.iter().flatten().find(|node| predicate(node));
        let host = find(&|node| node.id.is_some() && node.id == own);
        let mut health = BTreeMap::from([(
            MachineName::host(),
            MachineHealth {
                swarm: node_state(host),
                node_id: own.clone(),
                ..MachineHealth::default()
            },
        )]);
        for (name, engine) in self.nodes.machines() {
            let node = find(&|node| Nodes::name(node).as_ref() == Some(&name));
            let swarm = node_state(node);
            let checked = if swarm == NodeState::Down {
                None
            } else {
                Some(engine.answers().await)
            };
            health.insert(
                name,
                MachineHealth {
                    swarm,
                    node_id: node.and_then(|node| node.id.clone()),
                    engine_reachable: checked.as_ref().map(Result::is_ok),
                    message: checked.and_then(Result::err),
                },
            );
        }
        let address = SwarmAddress {
            advertised: advertised.map(|address| address.to_string()),
            configured: self.nodes.address.map(|address| address.to_string()),
        };
        (address, health)
    }
}

#[cfg(test)]
mod tests;
