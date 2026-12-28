//! Manages this installation's `HAProxy` gateway container in Docker: creating and
//! starting it, connecting application networks, and loading the routes built by
//! `configuration`. Replacements keep the old container and configuration for
//! recovery if startup fails. Disabling ingress removes the managed containers,
//! including the apps tailnet node (`node`) and `cloudflared` (`tunnel`), but
//! keeps certificates, configuration and node state on disk.
//!
//! Each change is one daemon-scoped journal action (`ingress_*` phases). Methods
//! decide from reads before opening an action, so steady-state passes record no
//! history. Helpers taking a [`Journaled`] run inside their caller's action.

use super::{
    Ingress, IngressError, Result,
    haproxy::{self, GatewayConfig},
    node::{PRIVATE_HTTPS_PORT, Subnet, TailnetOverlap},
    wire::Journaled,
};
use piqueld_config::directories::PrivateFile;
use piqueld_core::ErrorChain as _;
use piqueld_core::Phase;
use piqueld_core::wait;
use piqueld_core::{
    DockerNetworkName,
    api::PublicTraffic,
    manifest::ValidatedRoute,
    resource::{APPLICATION_LABEL, INGRESS_LABEL, INSTANCE_LABEL, MANAGED_LABEL, label_flag_set},
};
use piqueld_store::ingress::RoutingTable;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

/// A host requirement of the gateway that is not met. Unlike other gateway
/// failures, its message carries no Docker response body, so the ingress
/// health message shows it.
#[derive(Debug, thiserror::Error)]
pub enum UnmetRequirement {
    /// The engine does not support the [gateway
    /// priority](piqueld_docker::EngineVersion::supports_gateway_priority)
    /// that keeps the edge network the gateway's default route.
    #[error("{0} is too old for ingress, which needs Engine 28+ with API 1.48+")]
    Docker(piqueld_docker::EngineVersion),
    /// Another listener holds a host port the gateway needs.
    #[error("another program holds a gateway port (80, 443 or a granted TCP port)")]
    Ports,
}

/// SHA-256 of the managed container spec; a mismatch triggers replacement.
pub(super) const CONFIGURATION_LABEL: &str = "io.piqueld.ingress-configuration";
/// The writable scratch space of managed containers with a temporary directory.
pub(super) const TMPFS: &str = "rw,noexec,nosuid,size=16777216";
/// How long a stopped container gets to exit before Docker kills it.
pub(super) const STOP_SECONDS: u32 = 10;
/// Log lines read from each container per relay.
const LOG_LINES: u16 = 100;
/// Longest a pinned image pull may take.
const PULL_TIMEOUT: Duration = Duration::from_mins(3);
/// Longest `HAProxy` may take after container start to open its admin socket.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
/// Pause between attempts to reach `HAProxy`'s admin socket during startup.
const STARTUP_POLL: Duration = Duration::from_millis(100);

enum GatewayUpdate {
    Reload,
    Replacement,
}

pub(super) enum Withdrawal {
    Replacement,
    BeforeVerification,
    AfterVerification,
}

impl Ingress {
    /// Ownership labels applied to the gateway container, the apps node,
    /// `cloudflared`, and the egress network.
    pub(super) fn labels(&self) -> Value {
        json!({MANAGED_LABEL:"true",INSTANCE_LABEL:self.instance_id,INGRESS_LABEL:"true"})
    }

    /// Rejects resources that exist under a managed name but were not created
    /// by this installation's gateway.
    fn check_owner(&self, labels: &Value) -> Result<()> {
        if label_flag_set(labels[MANAGED_LABEL].as_str())
            && labels[INSTANCE_LABEL] == self.instance_id
            && label_flag_set(labels[INGRESS_LABEL].as_str())
        {
            Ok(())
        } else {
            Err(IngressError::NotOwned)
        }
    }

    /// Inspects the serving gateway container, if it exists.
    pub(super) async fn container(&self) -> Result<Option<Value>> {
        self.named_container(&self.name).await
    }

    /// The container an unfinished replacement stopped serving.
    fn previous_name(&self) -> String {
        format!("{}-previous", self.name)
    }

    /// The container a replacement prepares before cutover.
    fn next_name(&self) -> String {
        format!("{}-next", self.name)
    }

    /// Whether an inspected container is running.
    pub(super) fn running(container: &Value) -> bool {
        container["State"]["Running"] == true
    }

    /// Whether an inspected container was built from `spec`, by its hash.
    fn built_from(container: &Value, spec: &Value) -> bool {
        container["Config"]["Labels"][CONFIGURATION_LABEL] == spec["Labels"][CONFIGURATION_LABEL]
    }

    /// Whether `current`, a managed container as inspected, is running and
    /// built from `spec`, after verifying its security-relevant settings
    /// (see [`Self::check_container_configuration`]).
    fn up_to_date(current: Option<&Value>, spec: &Value) -> Result<bool> {
        match current {
            Some(current) if Self::built_from(current, spec) => {
                Self::check_container_configuration(current, spec)?;
                Ok(Self::running(current))
            }
            _ => Ok(false),
        }
    }

    /// Inspects a container by name, verifying ownership when it exists.
    pub(super) async fn named_container(&self, name: &str) -> Result<Option<Value>> {
        let container = self.docker.inspect_container(name).await?;
        if let Some(container) = &container {
            self.check_owner(&container["Config"]["Labels"])?;
        }
        Ok(container)
    }

    /// Removes the serving, `-previous`, and `-next` gateway containers, the
    /// apps node and `cloudflared` in a single action when public and private
    /// traffic are off. Every removal is
    /// attempted, so a failing one never keeps another serving; the first
    /// failure is returned. Once they are all gone, removes the edge network
    /// they joined, as best-effort cleanup: the gateway is off whether or
    /// not it goes, so a failure, or a network another installation owns,
    /// is only logged. Records nothing if none of them, or the network, exist.
    pub(super) async fn stop_gateway(&self) -> Result<()> {
        let mut existing = Vec::new();
        let mut failure = None;
        for name in [
            self.node_name(),
            self.tunnel_name(),
            self.name.clone(),
            self.previous_name(),
            self.next_name(),
        ] {
            match self.named_container(&name).await {
                Ok(Some(_)) => existing.push(name),
                Ok(None) => {}
                Err(error) => {
                    failure.get_or_insert(error);
                }
            }
        }
        if !existing.is_empty() {
            let journal = self.journal(Phase::IngressStopGateway, &self.name).await?;
            let mut result = Ok(());
            for name in &existing {
                if let Err(error) = self.remove_container(&journal, name).await {
                    result = result.and(Err(error));
                }
            }
            journal.finish(result).await?;
        }
        if let Some(failure) = failure {
            return Err(failure);
        }
        if let Err(error) = self.remove_edge_network().await {
            log_error!(WARN, error, network=%self.name, "managed ingress edge network not removed");
        }
        Ok(())
    }

    /// Removes the edge network [`Self::ensure_edge_network`] created, in its
    /// own action, which records a failure. Records nothing if it doesn't
    /// exist, and refuses one this installation doesn't own.
    async fn remove_edge_network(&self) -> Result<()> {
        let Some(network) = self.docker.inspect_network(&self.name).await? else {
            return Ok(());
        };
        self.check_owner(&network["Labels"])?;
        let id = network["Id"]
            .as_str()
            .ok_or(IngressError::NetworkIdMissing)?;
        let journal = self
            .journal(Phase::IngressRemoveNetwork, &self.name)
            .await?;
        let result = journal.change(|docker| docker.remove_network(id)).await;
        journal.finish(result).await?;
        tracing::info!(network=%self.name,"removed managed ingress edge network");
        Ok(())
    }

    /// Removes a leftover container in its own action; used for best-effort cleanup.
    pub(super) async fn remove_stale_container(&self, name: &str) -> Result<()> {
        if self.named_container(name).await?.is_none() {
            return Ok(());
        }
        let journal = self.journal(Phase::IngressRemoveContainer, name).await?;
        let result = self.remove_container(&journal, name).await;
        journal.finish(result).await
    }

    /// Force-removes a container by name if it exists.
    pub(super) async fn remove_container(&self, journal: &Journaled<'_>, name: &str) -> Result<()> {
        if let Some(container) = self.named_container(name).await? {
            let id = container["Id"]
                .as_str()
                .ok_or(IngressError::ContainerIdMissing)?;
            journal.change(|docker| docker.remove_container(id)).await?;
            tracing::info!(container=%name,"removed managed ingress container");
        }
        Ok(())
    }

    /// Requires a Docker Engine that supports the [gateway
    /// priority](piqueld_docker::EngineVersion::supports_gateway_priority).
    async fn check_version(&self) -> Result<()> {
        let version = self.docker.version().await?;
        if version.supports_gateway_priority() {
            Ok(())
        } else {
            Err(UnmetRequirement::Docker(version).into())
        }
    }

    /// The subnets of the edge network: the only peers whose PROXY headers the
    /// private listener accepts. The apps node is one of them; application
    /// networks, also attached to the gateway, are not.
    pub(super) async fn edge_subnets(&self) -> Result<Vec<String>> {
        let network = self
            .docker
            .inspect_network(&self.name)
            .await?
            .ok_or(IngressError::EdgeNotReady)?;
        let subnets: Vec<String> = Self::subnets(&network).map(str::to_owned).collect();
        if subnets.is_empty() {
            return Err(IngressError::EdgeNoSubnet);
        }
        Ok(subnets)
    }

    /// The subnets of an inspected Docker `network`.
    fn subnets(network: &Value) -> impl Iterator<Item = &str> {
        network["IPAM"]["Config"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|config| config["Subnet"].as_str())
    }

    /// Where the daemon reaches the private listener: the gateway's address on
    /// the edge network, which the host routes to.
    pub(super) async fn private_listener(&self) -> Result<std::net::SocketAddr> {
        #[cfg(test)]
        if let Some(port) = self.private_port {
            return Ok(std::net::SocketAddr::from(([127, 0, 0, 1], port)));
        }
        let container = self
            .container()
            .await?
            .ok_or(IngressError::GatewayStopped)?;
        let address: std::net::IpAddr =
            container["NetworkSettings"]["Networks"][&self.name]["IPAddress"]
                .as_str()
                .ok_or(IngressError::NoEdgeAddress)?
                .parse()
                .map_err(IngressError::DecodeEdgeAddress)?;
        Ok(std::net::SocketAddr::new(address, PRIVATE_HTTPS_PORT))
    }

    /// Ensures the gateway's own non-internal bridge network (named like the
    /// container), which provides public egress for ACME and published ports.
    async fn ensure_edge_network(&self) -> Result<()> {
        if let Some(network) = self.docker.inspect_network(&self.name).await? {
            self.check_owner(&network["Labels"])?;
            if network["Driver"] != "bridge" || network["Internal"] != false {
                return Err(IngressError::EdgeConflict);
            }
        } else {
            let journal = self
                .journal(Phase::IngressCreateNetwork, &self.name)
                .await?;
            let labels = self.labels();
            let result = journal
                .change(|docker| docker.create_bridge_network(&self.name, &labels, true))
                .await;
            journal.finish(result).await?;
        }
        Ok(())
    }

    /// Whether `HAProxy` forwards HTTP to a service on the application's ingress network.
    fn proxies(routes: &[ValidatedRoute]) -> bool {
        routes.iter().any(|route| {
            matches!(
                route.target,
                piqueld_core::manifest::RouteTarget::Service { .. }
            )
        })
    }

    /// Environments whose existing network connections the gateway still needs.
    fn proxied_environments(&self, table: &RoutingTable) -> BTreeSet<piqueld_core::EnvironmentId> {
        table
            .iter()
            .filter(|(_, routes)| Self::proxies(routes))
            .map(|(id, _)| id.clone())
            .chain(
                self.tcp
                    .read()
                    .desired
                    .iter()
                    .map(|port| port.environment.clone()),
            )
            .collect()
    }

    /// Splits the desired routing table into what can safely be applied now.
    ///
    /// Returns the table to apply, the verified ingress networks to attach, and
    /// per-application network failures. Applications without proxied routes
    /// need no network and are passed through. Unavailable apps keep their
    /// accepted destinations, but withdrawals are always honored, and no new
    /// route is acknowledged for an app whose network failed validation. An
    /// app whose network overlaps the tailnet loses all its routes, as does
    /// every app with a failed network while the gateway switches between
    /// direct and tunnel mode.
    pub(super) async fn prepare_routes(
        &self,
        desired: &RoutingTable,
    ) -> Result<(
        RoutingTable,
        BTreeSet<String>,
        BTreeMap<piqueld_core::EnvironmentId, String>,
    )> {
        let mut table = desired.clone();
        let mut tcp = self.desired_tcp().await?;
        for port in &tcp {
            table.entry(port.environment.clone()).or_default();
        }
        let mut networks = BTreeSet::new();
        let mut failures = BTreeMap::new();
        let mut blocked = BTreeSet::new();
        let mut switching = None;
        for (id, routes) in &mut table {
            let gateway = Self::proxies(routes) || tcp.iter().any(|port| &port.environment == id);
            if !gateway && routes.iter().all(|route| route.tcp_ports.is_empty()) {
                continue;
            }
            let name = DockerNetworkName::for_ingress(id).to_string();
            match self.check_ingress_network(id, &name).await {
                Ok(()) => {
                    if gateway {
                        networks.insert(name);
                    }
                }
                Err(error) => {
                    let overlap = error.overlaps_tailnet();
                    if !overlap && switching.is_none() {
                        switching = Some(self.switches_mode().await.unwrap_or(false));
                    }
                    let withdraw = overlap || switching == Some(true);
                    {
                        let tcp_state = self.tcp.read();
                        tcp.retain(|port| {
                            &port.environment != id
                                || (!withdraw && tcp_state.applied.contains(port))
                        });
                    }
                    if withdraw {
                        log_error!(
                            ERROR,
                            error,
                            environment_id=%id,
                            network=%name,
                            "withdrawing the application's routes; other applications can still update",
                        );
                        routes.clear();
                    } else {
                        log_error!(
                            ERROR,
                            error,
                            environment_id=%id,
                            network=%name,
                            "preserving accepted destinations; other applications can still update",
                        );
                        let transient = matches!(error, IngressError::Docker(_));
                        let accepted: Vec<_> = self
                            .store
                            .applied_routes(id)
                            .await?
                            .into_iter()
                            .filter_map(|old| old.retained_listeners(routes, false))
                            .filter(|old| transient || old.target.serves_http())
                            .collect();
                        if !transient && accepted.iter().any(|route| !route.tcp_ports.is_empty()) {
                            blocked.insert(id.clone());
                        }
                        *routes = accepted;
                    }
                    failures.insert(id.clone(), error.chain());
                }
            }
        }
        table.retain(|id, _| desired.contains_key(id));
        self.tcp.write().desired = tcp;
        *self.node.tcp_blocked_environments.write() = blocked;
        Ok((table, networks, failures))
    }

    /// Verifies an application's ingress network exists, is owned by that
    /// application on this instance, and is an attachable overlay. With a
    /// private listener, its subnets must also lie outside the tailnet
    /// ranges, or its containers could pass for tailnet clients there: that
    /// fails with [`TailnetOverlap`].
    pub(super) async fn check_ingress_network(
        &self,
        id: &piqueld_core::EnvironmentId,
        name: &str,
    ) -> Result<()> {
        let network = self
            .docker
            .inspect_network(name)
            .await?
            .ok_or(IngressError::IngressNetworkNotReady)?;
        if !label_flag_set(network["Labels"][MANAGED_LABEL].as_str())
            || network["Labels"][INSTANCE_LABEL] != self.instance_id
            || network["Labels"][APPLICATION_LABEL] != id.as_str()
        {
            return Err(IngressError::IngressNetworkOwnership);
        }
        if network["Driver"] != "overlay" || network["Attachable"] != true {
            return Err(IngressError::IngressNetworkKind);
        }
        if self.node().is_some() {
            if Self::subnets(&network).next().is_none() {
                return Err(IngressError::IngressNetworkNoSubnet);
            }
            for subnet in Self::subnets(&network) {
                let parsed = Subnet::parse(subnet).ok_or_else(|| IngressError::DecodeSubnet {
                    subnet: subnet.to_owned(),
                })?;
                if parsed.overlaps_tailnet() {
                    let subnet = subnet.to_owned();
                    return Err(TailnetOverlap { subnet }.into());
                }
            }
        }
        Ok(())
    }

    /// The hardened base of every managed container's spec (the gateway, the
    /// apps node and `cloudflared`): `image` running `command` as the
    /// daemon's user with `environment`, `labels` and `binds`, a read-only
    /// root, no capabilities or new privileges, bounded local logs, restarted
    /// unless stopped, and only the edge network.
    pub(super) fn managed_spec(
        &self,
        image: &str,
        command: Value,
        environment: Value,
        labels: Value,
        binds: Value,
    ) -> Value {
        let uid = rustix::process::geteuid().as_raw();
        let gid = rustix::process::getegid().as_raw();
        let mut spec = json!({
            "Image":image,"User":format!("{uid}:{gid}"),
            "HostConfig":{
                "RestartPolicy":{"Name":"unless-stopped"},
                "ReadonlyRootfs":true,"CapDrop":["ALL"],"SecurityOpt":["no-new-privileges:true"],
                "LogConfig":{"Type":"local","Config":{"max-size":"10m","max-file":"3"}},
                "NetworkMode":self.name
            }
        });
        spec["Cmd"] = command;
        spec["Env"] = environment;
        spec["Labels"] = labels;
        spec["HostConfig"]["Binds"] = binds;
        spec
    }

    /// Builds the hardened `HAProxy` container spec (see [`Self::managed_spec`]),
    /// adding `NET_BIND_SERVICE`, public HTTP, HTTPS and granted TCP ports
    /// in host mode, and data, config and control directories
    /// bind-mounted from the ingress directory. The private and tunnel
    /// listeners' ports are never published. The spec's own hash is stored in
    /// `CONFIGURATION_LABEL` to detect drift, so switching modes replaces it.
    pub(super) fn container_spec(&self) -> Value {
        let binds = [
            format!("{}:/config:ro", self.gateway_config().display()),
            format!("{}:/control", self.directory.join("control").display()),
        ];
        let mut spec = self.managed_spec(
            haproxy::IMAGE,
            json!([
                "sh",
                "-ec",
                "rm -f /control/current.cfg && cp /config/active.cfg /control/current.cfg && exec haproxy -W -db -S /control/master.sock,mode,600 -f /control/current.cfg"
            ]),
            json!(["PIQUELD_INIT_ADDR=libc,none"]),
            self.labels(),
            json!(binds),
        );
        let host = &mut spec["HostConfig"];
        host["CapAdd"] = json!(["NET_BIND_SERVICE"]);
        host["Sysctls"] = json!({"net.ipv4.ip_unprivileged_port_start":"0"});
        host["Tmpfs"] = json!({"/tmp": TMPFS});
        spec["NetworkingConfig"] = json!({"EndpointsConfig":{&self.name:{"GwPriority":1}}});
        if self.publishes() {
            spec["ExposedPorts"] = json!({"80/tcp":{},"443/tcp":{}});
            spec["HostConfig"]["PortBindings"] = json!({"80/tcp":[{"HostIp":"","HostPort":"80"}],"443/tcp":[{"HostIp":"","HostPort":"443"}]});
            self.tcp.read().publish(&mut spec);
        }
        #[cfg(test)]
        if !self.extra_hosts.is_empty() {
            spec["HostConfig"]["ExtraHosts"] = json!(self.extra_hosts);
        }
        #[cfg(test)]
        if self.private_port.is_some() {
            spec["ExposedPorts"]["8443/tcp"] = json!({});
            spec["HostConfig"]["PortBindings"]["8443/tcp"] =
                json!([{"HostIp":"","HostPort":"8443"}]);
        }
        Self::label_hash(&mut spec);
        spec
    }

    /// A short SHA-256 fingerprint of a secret a container reads from a
    /// mounted file. Labelling the container with it makes a changed secret
    /// replace the container. Secrets are random, so it reveals nothing.
    pub(super) fn fingerprint(secret: &piqueld_config::Credential) -> String {
        Self::short_hash(secret.expose().as_bytes())
    }

    /// The first 16 hex digits of `bytes`' SHA-256.
    pub(super) fn short_hash(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))[..16].into()
    }

    /// Stores the SHA-256 of a container spec in its `CONFIGURATION_LABEL`.
    #[expect(
        clippy::expect_used,
        reason = "A `serde_json::Value` always serializes."
    )]
    pub(super) fn label_hash(spec: &mut Value) {
        let hash = format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&spec)
                    .expect("serde_json::Value is already valid JSON with string object keys")
            )
        );
        spec["Labels"][CONFIGURATION_LABEL] = hash.into();
    }

    fn proxied_networks(&self, table: &RoutingTable) -> BTreeSet<String> {
        self.proxied_environments(table)
            .iter()
            .map(|id| DockerNetworkName::for_ingress(id).to_string())
            .collect()
    }

    fn retain_networks(&self, table: &RoutingTable, networks: &mut BTreeSet<String>) {
        let needed = self.proxied_networks(table);
        networks.retain(|name| needed.contains(name));
    }

    /// Ensures a running gateway matching the current container spec.
    ///
    /// 1. Checks Docker compatibility and recovers any interrupted replacement.
    /// 2. Returns early when the container matches the spec hash and is running
    ///    (after verifying security-relevant settings were not altered).
    /// 3. Prepares host directories, the edge network, and the image.
    /// 4. Replaces a container with an outdated spec; otherwise creates (if
    ///    missing), attaches networks, and starts it with fresh configuration.
    pub(super) async fn ensure_gateway(
        &self,
        table: &RoutingTable,
        networks: &mut BTreeSet<String>,
    ) -> Result<()> {
        self.check_version().await?;
        self.recover_gateway().await?;
        let current = self.container().await?;
        self.tcp.write().desired.retain(|port| {
            networks.contains(&DockerNetworkName::for_ingress(&port.environment).to_string())
                || current.as_ref().is_some_and(|container| {
                    Self::running(container)
                        && super::tcp::Tcp::bound(container, port.published.get())
                })
        });
        self.defer_occupied_ports(current.as_ref()).await?;
        self.retain_networks(table, networks);
        let spec = self.container_spec();
        if Self::up_to_date(current.as_ref(), &spec)? {
            return Ok(());
        }
        for directory in [
            &self.directory,
            self.directory.join("data").as_path(),
            self.directory.join("config").as_path(),
            self.directory.join("control").as_path(),
            self.gateway_config().as_path(),
        ] {
            piqueld_config::directories::prepare_data_dir(directory).await?;
        }
        self.ensure_edge_network().await?;
        self.ensure_image(haproxy::IMAGE).await?;
        if current
            .as_ref()
            .is_some_and(|container| !Self::built_from(container, &spec))
        {
            self.replace_gateway(table, networks, &spec).await?;
            self.retain_networks(table, networks);
            return Ok(());
        }
        let journal = self.journal(Phase::IngressStartGateway, &self.name).await?;
        let result = async {
            match &current {
                None => self.create_container(&journal, &self.name, &spec).await?,
                Some(container) => {
                    for network in self.exposing_networks(container, networks).await? {
                        self.detach(&journal, &network).await?;
                    }
                }
            }
            self.attach_networks(&journal, &self.name, networks).await?;
            let desired = self.configuration(table).await?;
            self.start_gateway(&journal, &desired).await?;
            self.prune_gateway_bundles(&desired).await
        }
        .await;
        journal.finish(result).await
    }

    /// Ensures a running managed container `name` built from `spec`, such as
    /// the apps node or `cloudflared`, replacing one whose spec hash differs.
    /// `prepare` (its files and image) runs first whenever anything changes,
    /// and only then is a `phase` action opened, so steady-state passes record
    /// no history.
    pub(super) async fn ensure_container(
        &self,
        name: &str,
        spec: &Value,
        phase: Phase,
        prepare: impl Future<Output = Result<()>>,
    ) -> Result<()> {
        let current = self.named_container(name).await?;
        if Self::up_to_date(current.as_ref(), spec)? {
            return Ok(());
        }
        let matches = current
            .as_ref()
            .is_some_and(|current| Self::built_from(current, spec));
        prepare.await?;
        let journal = self.journal(phase, name).await?;
        let result = async {
            if !matches {
                self.remove_container(&journal, name).await?;
                self.create_container(&journal, name, spec).await?;
            }
            self.start_named(&journal, name).await?;
            tracing::info!(container=%name, image=%spec["Image"], "started managed ingress container");
            Ok(())
        }
        .await;
        journal.finish(result).await
    }

    /// Pulls a pinned image unless Docker already has it.
    pub(super) async fn ensure_image(&self, image: &str) -> Result<()> {
        if !self.docker.has_image(image).await? {
            self.pull_image(image).await?;
        }
        Ok(())
    }

    /// Pulls a pinned image in its own action, bounded to three minutes.
    async fn pull_image(&self, image: &str) -> Result<()> {
        let journal = self.journal(Phase::IngressPullImage, image).await?;
        let result = journal
            .change(|docker| async move {
                let pulled = tokio::time::timeout(PULL_TIMEOUT, docker.pull_image(image));
                Ok::<_, IngressError>(pulled.await.map_err(|source| {
                    IngressError::PullTimedOut {
                        image: image.to_owned(),
                        source,
                    }
                })??)
            })
            .await;
        journal.finish(result).await
    }

    /// Starts the container `name`.
    async fn start_named(&self, journal: &Journaled<'_>, name: &str) -> Result<()> {
        journal.change(|docker| docker.start_container(name)).await
    }

    /// Creates a container with the given name and spec without starting it.
    pub(super) async fn create_container(
        &self,
        journal: &Journaled<'_>,
        name: &str,
        spec: &Value,
    ) -> Result<()> {
        journal
            .change(|docker| docker.create_container(name, spec))
            .await
    }

    /// Replaces the gateway container with one built from `spec`, then removes
    /// the old container in a separate best-effort action.
    ///
    /// Reconciliation restores the old gateway after an interrupted cutover.
    /// Discarding the rollback configuration commits the replacement.
    /// Defers replacement while retained routes lack verified networks, allowing
    /// the running gateway to keep its attachments and accept other route changes,
    /// provided its public traffic mode stays the same. A stopped gateway or a
    /// requested mode change returns an error while networks are missing.
    /// New TCP listeners wait for the corresponding Docker bindings.
    pub(super) async fn replace_gateway(
        &self,
        table: &RoutingTable,
        networks: &BTreeSet<String>,
        spec: &Value,
    ) -> Result<()> {
        self.withdraw_retired_listeners(Withdrawal::Replacement)
            .await?;
        if let Some(id) = self
            .proxied_environments(table)
            .into_iter()
            .find(|id| !networks.contains(&DockerNetworkName::for_ingress(id).to_string()))
        {
            let Some(container) = self.container().await?.filter(Self::running) else {
                return Err(IngressError::ReplaceNotRunning { id });
            };
            if self.publishes() != Self::publishes_ports(&container) {
                return Err(IngressError::SwitchBlocked { id });
            }
            self.tcp
                .write()
                .desired
                .retain(|port| super::tcp::Tcp::bound(&container, port.published.get()));
            tracing::warn!(environment_id=%id,
                "deferring gateway replacement until retained route networks are repaired or routes are withdrawn");
            return Ok(());
        }
        let journal = self
            .journal(Phase::IngressReplaceGateway, &self.name)
            .await?;
        let result = self.cut_over(&journal, table, networks, spec).await;
        journal.finish(result).await?;
        if let Err(error) = self.remove_stale_container(&self.previous_name()).await {
            log_error!(
                WARN,
                error,
                gateway=%self.name,
                "replaced gateway could not be removed; recovery retries the cleanup",
            );
        }
        Ok(())
    }

    /// Removes obsolete TCP listeners without adding destinations. Before
    /// reloading, keeps the worker's configuration in the candidate file
    /// and saves only the retained listeners for the next startup.
    pub(super) async fn withdraw_retired_listeners(&self, phase: Withdrawal) -> Result<()> {
        let Some(active) = self.active_configuration().await? else {
            return Ok(());
        };
        let local_only = !matches!(phase, Withdrawal::Replacement);
        let desired = match phase {
            Withdrawal::Replacement => self.tcp.read().desired.clone(),
            Withdrawal::BeforeVerification => self.requested_tcp().await?,
            Withdrawal::AfterVerification => self.verified_tcp().await?,
        };
        let candidate = self.candidate_configuration().await?;
        let retained = super::tcp::Tcp::retained(&active, &desired);
        let staged = candidate
            .as_deref()
            .filter(|config| *config != active)
            .and_then(|config| super::tcp::Tcp::retained(config, &desired));
        if retained.is_none() && staged.is_none() {
            return Ok(());
        }
        let running = local_only || self.container().await?.as_ref().is_some_and(Self::running);
        let (served, retained) = if running {
            let worker = self.active_gateway().await?;
            if Self::matches_worker(&active, &worker) {
                (&active, retained)
            } else if let Some(config) = candidate
                .as_ref()
                .filter(|config| Self::matches_worker(config, &worker))
            {
                (config, staged)
            } else {
                return Err(IngressError::GatewayNotReady);
            }
        } else {
            (&active, retained)
        };
        self.tcp
            .write()
            .record_configured(served, running.then_some(desired));
        let journal = self
            .journal(Phase::IngressConfigureRoutes, &self.name)
            .await?;
        let result = async {
            journal.request().await?;
            if let Some(retained) = retained {
                if running && candidate.as_ref() != Some(served) {
                    PrivateFile::at(self.candidate_path())
                        .write(served.as_bytes())
                        .await?;
                }
                self.save_withdrawal(&journal, &retained, running).await?;
            } else if served != &active {
                self.save_active(&journal, served).await?;
            }
            PrivateFile::at(self.candidate_path()).remove().await?;
            Ok(())
        }
        .await;
        journal.finish(result).await
    }

    /// Performs a replacement inside the caller's action.
    async fn cut_over(
        &self,
        journal: &Journaled<'_>,
        table: &RoutingTable,
        networks: &BTreeSet<String>,
        spec: &Value,
    ) -> Result<()> {
        let next = self.next_name();
        let previous = self.previous_name();
        let desired = self.configuration(table).await?;
        self.validate_replacement(journal, &next, spec, &desired)
            .await?;
        self.create_container(journal, &next, spec).await?;
        self.attach_networks(journal, &next, networks).await?;
        let old = self.active_configuration().await?.unwrap_or_default();
        PrivateFile::at(self.rollback_path()).write(old).await?;
        let result = async {
            journal
                .change(|docker| docker.stop_container(&self.name, STOP_SECONDS))
                .await?;
            self.rename_container(journal, &self.name, &previous)
                .await?;
            self.rename_container(journal, &next, &self.name).await?;
            self.start_gateway(journal, &desired).await
        }
        .await;
        if let Err(error) = result {
            if let Err(source) = self.restore_gateway(journal).await {
                return Err(IngressError::RollbackFailed {
                    replacement: Box::new(error),
                    source: Box::new(source),
                });
            }
            return Err(IngressError::ReplacementFailed(Box::new(error)));
        }
        PrivateFile::at(self.rollback_path()).remove().await?;
        self.prune_gateway_bundles(&desired).await
    }

    /// Runs `haproxy -c` in a temporary container. Removes it on success and
    /// returns its last log lines on validation failure.
    async fn validate_replacement(
        &self,
        journal: &Journaled<'_>,
        name: &str,
        spec: &Value,
        desired: &GatewayConfig,
    ) -> Result<()> {
        self.preserve_candidate(journal, GatewayUpdate::Replacement)
            .await?;
        self.write_configuration(&self.gateway_config().join("validation.cfg"), desired)
            .await?;
        self.remove_container(journal, name).await?;
        self.create_container(journal, name, &Self::validation_spec(spec))
            .await?;
        self.start_named(journal, name).await?;
        let exited = journal.change(|docker| docker.wait_container(name)).await?;
        if exited != Some(0) {
            let diagnostics = self
                .docker
                .log_lines(name, 20, None)
                .await
                .map_err(IngressError::ValidationDiagnostics)?;
            return Err(IngressError::ValidationFailed {
                diagnostics: diagnostics.join("\n"),
            });
        }
        self.remove_container(journal, name).await
    }

    /// Builds a one-shot `haproxy -c` container spec without networking, published ports or restarts.
    pub(super) fn validation_spec(spec: &Value) -> Value {
        let mut validation = spec.clone();
        validation["Env"] = json!(["PIQUELD_INIT_ADDR=none"]);
        validation["Cmd"] = json!(["haproxy", "-c", "-f", "/config/validation.cfg"]);
        let host = &mut validation["HostConfig"];
        host["NetworkMode"] = json!("none");
        host["PortBindings"] = json!({});
        host["RestartPolicy"] = json!({"Name":"no"});
        if let Some(host) = host.as_object_mut() {
            host.remove("ExtraHosts");
        }
        if let Some(validation) = validation.as_object_mut() {
            validation.remove("NetworkingConfig");
            validation.remove("ExposedPorts");
        }
        validation
    }

    /// Renames a container.
    async fn rename_container(&self, journal: &Journaled<'_>, from: &str, to: &str) -> Result<()> {
        journal
            .change(|docker| docker.rename_container(from, to))
            .await
    }

    /// Whether the gateway, running or stopped, was built for the other mode
    /// than this daemon's settings, so replacing it opens or closes the
    /// host's ports.
    async fn switches_mode(&self) -> Result<bool> {
        Ok(self
            .container()
            .await?
            .is_some_and(|container| Self::publishes_ports(&container) != self.publishes()))
    }

    /// Whether the gateway publishes the host's ports 80 and 443: only while
    /// public traffic arrives on them.
    pub(super) fn publishes(&self) -> bool {
        self.public_traffic() == PublicTraffic::Direct
    }

    /// Whether an inspected gateway publishes host ports, as in direct mode.
    pub(super) fn publishes_ports(container: &Value) -> bool {
        container["HostConfig"]["PortBindings"]
            .as_object()
            .is_some_and(|bindings| !bindings.is_empty())
    }

    /// Finishes or reverts a replacement interrupted by cancellation or a crash.
    pub(super) async fn recover_gateway(&self) -> Result<()> {
        let previous = self.previous_name();
        let committed = self.replacement_committed().await?;
        if self.named_container(&previous).await?.is_some() {
            if committed {
                return self.remove_stale_container(&previous).await;
            }
        } else if committed && self.named_container(&self.next_name()).await?.is_none() {
            return Ok(());
        }
        let journal = self
            .journal(Phase::IngressRecoverGateway, &self.name)
            .await?;
        let result = self.restore_gateway(&journal).await;
        journal.finish(result).await
    }

    /// Restores the gateway that an unfinished replacement stopped.
    async fn restore_gateway(&self, journal: &Journaled<'_>) -> Result<()> {
        let previous = self.previous_name();
        let next = self.next_name();
        if self.named_container(&previous).await?.is_some() {
            self.remove_container(journal, &self.name).await?;
            self.restore_configuration().await?;
            self.rename_container(journal, &previous, &self.name)
                .await?;
            self.start_restored_gateway(journal).await?;
            self.remove_container(journal, &next).await?;
            tracing::warn!(gateway=%self.name, "restored gateway after interrupted replacement");
        } else {
            if let Some(container) = self.container().await?
                && !Self::running(&container)
            {
                self.start_restored_gateway(journal).await?;
            }
            self.remove_container(journal, &next).await?;
        }
        PrivateFile::at(self.legacy_rollback_path())
            .remove()
            .await?;
        PrivateFile::at(self.rollback_path()).remove().await?;
        Ok(())
    }

    /// Saves the configuration Docker uses on the next gateway start.
    async fn save_active(&self, journal: &Journaled<'_>, config: &str) -> Result<()> {
        journal.request().await?;
        PrivateFile::at(self.active_path())
            .write(config.as_bytes())
            .await?;
        Ok(())
    }

    async fn start_restored_gateway(&self, journal: &Journaled<'_>) -> Result<()> {
        if let Some(active) = self.active_configuration().await? {
            let verified = self.verified_tcp().await?;
            if let Some(retained) = super::tcp::Tcp::retained(&active, &verified) {
                self.save_active(journal, &retained.render().1).await?;
            }
            self.tcp.write().applied.retain(|port| {
                verified.contains(port) && super::tcp::Tcp::configured(&active, port)
            });
        } else {
            self.tcp.write().applied.clear();
        }
        self.start_container(journal, None).await
    }

    fn gateway_config(&self) -> std::path::PathBuf {
        self.directory.join("config/haproxy")
    }

    fn rollback_path(&self) -> std::path::PathBuf {
        self.gateway_config().join("rollback.cfg")
    }

    fn legacy_rollback_path(&self) -> std::path::PathBuf {
        self.directory.join("config/caddy/rollback.json")
    }

    async fn replacement_committed(&self) -> Result<bool> {
        Ok(!tokio::fs::try_exists(self.rollback_path()).await?
            && !tokio::fs::try_exists(self.legacy_rollback_path()).await?)
    }

    async fn restore_configuration(&self) -> Result<()> {
        if !tokio::fs::try_exists(self.rollback_path()).await? {
            let path = self.directory.join("config/caddy");
            PrivateFile::at(path.join("autosave.json"))
                .write(tokio::fs::read(self.legacy_rollback_path()).await?)
                .await?;
            return Ok(());
        }
        let bytes = tokio::fs::read(self.rollback_path()).await?;
        let active = PrivateFile::at(self.active_path());
        if bytes.is_empty() {
            active.remove().await?;
        } else {
            active.write(bytes).await?;
        }
        Ok(())
    }

    async fn write_configuration(
        &self,
        file: &std::path::Path,
        configuration: &GatewayConfig,
    ) -> Result<String> {
        let directory = self.gateway_config();
        for (name, pem) in &configuration.certificates {
            let path = directory.join(name);
            PrivateFile::at(path).write(pem.as_bytes()).await?;
        }
        PrivateFile::at(directory.join("restarting.html"))
            .write(super::configuration::DASHBOARD_RESTARTING_HTML.as_bytes())
            .await?;
        let (id, contents) = configuration.render();
        PrivateFile::at(file).write(contents.into_bytes()).await?;
        Ok(id)
    }

    /// Removes copies of certificate bundles no longer used by the active gateway.
    async fn prune_gateway_bundles(&self, desired: &GatewayConfig) -> Result<()> {
        let mut files = tokio::fs::read_dir(self.gateway_config()).await?;
        while let Some(entry) = files.next_entry().await? {
            let file = entry.file_name();
            if let Some(name) = file.to_str()
                && name
                    .strip_suffix(".pem")
                    .is_some_and(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                && !desired.certificates.contains_key(name)
            {
                PrivateFile::at(entry.path()).remove().await?;
            }
        }
        Ok(())
    }

    fn active_path(&self) -> std::path::PathBuf {
        self.gateway_config().join("active.cfg")
    }

    fn candidate_path(&self) -> std::path::PathBuf {
        self.gateway_config().join("candidate.cfg")
    }

    fn matches_worker(config: &str, worker: &str) -> bool {
        config
            .lines()
            .any(|line| line.strip_prefix("  description ") == Some(worker))
    }

    /// Saves the reduced startup configuration before reloading a running worker.
    async fn save_withdrawal(
        &self,
        journal: &Journaled<'_>,
        retained: &GatewayConfig,
        running: bool,
    ) -> Result<()> {
        let (expected, startup) = retained.render();
        self.save_active(journal, &startup).await?;
        if running {
            self.reload_configuration(journal, &expected, &startup)
                .await?;
        }
        self.tcp.write().record_configured(&startup, None);
        Ok(())
    }

    /// Saves the worker's candidate or finishes withdrawing its retired TCP
    /// listeners before reusing the candidate file.
    async fn preserve_candidate(
        &self,
        journal: &Journaled<'_>,
        update: GatewayUpdate,
    ) -> Result<()> {
        if let Some(candidate) = self.candidate_configuration().await?
            && let Some(active) = self.active_configuration().await?
            && candidate != active
        {
            match self.active_gateway().await {
                Ok(worker) if Self::matches_worker(&candidate, &worker) => {
                    let desired = self.tcp.read().desired.clone();
                    let retained = super::tcp::Tcp::retained(&candidate, &desired);
                    self.tcp
                        .write()
                        .record_configured(&candidate, Some(desired));
                    if let Some(retained) = retained {
                        self.save_withdrawal(journal, &retained, true).await?;
                    } else {
                        self.save_active(journal, &candidate).await?;
                    }
                }
                Ok(worker) if Self::matches_worker(&active, &worker) => {
                    let mut tcp = self.tcp.write();
                    let desired = tcp.desired.clone();
                    tcp.record_configured(&active, Some(desired));
                }
                Err(error) if matches!(update, GatewayUpdate::Replacement) => {
                    log_error!(
                        DEBUG,
                        error,
                        "using saved startup configuration for rollback"
                    );
                }
                Err(error) => return Err(error),
                Ok(_) => {}
            }
        }
        Ok(())
    }

    pub(super) async fn candidate_configuration(&self) -> Result<Option<String>> {
        Self::read_configuration(self.candidate_path()).await
    }

    pub(super) async fn active_configuration(&self) -> Result<Option<String>> {
        Self::read_configuration(self.active_path()).await
    }

    async fn read_configuration(path: std::path::PathBuf) -> Result<Option<String>> {
        match tokio::fs::read_to_string(path).await {
            Ok(active) => Ok(Some(active)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) async fn apply_gateway(
        &self,
        journal: &Journaled<'_>,
        desired: &GatewayConfig,
    ) -> Result<()> {
        journal.request().await?;
        let (expected, config) = desired.render();
        self.preserve_candidate(journal, GatewayUpdate::Reload)
            .await?;
        self.write_configuration(&self.candidate_path(), desired)
            .await?;
        self.reload_configuration(journal, &expected, &config)
            .await?;
        self.save_active(journal, &config).await
    }

    /// Sends the rendered configuration to the master and verifies the worker ID.
    async fn reload_configuration(
        &self,
        journal: &Journaled<'_>,
        expected: &str,
        config: &str,
    ) -> Result<()> {
        PrivateFile::at(self.directory.join("control/current.cfg"))
            .write(config.as_bytes())
            .await?;
        self.reload_gateway(journal, expected).await
    }

    /// Writes the startup configuration for `desired` and starts the gateway.
    async fn start_gateway(&self, journal: &Journaled<'_>, desired: &GatewayConfig) -> Result<()> {
        let expected = self
            .write_configuration(&self.active_path(), desired)
            .await?;
        self.start_container(journal, Some(&expected)).await?;
        self.tcp.write().record_applied();
        Ok(())
    }

    /// Starts the gateway and waits up to 10 seconds for the expected `HAProxy`
    /// configuration ID. With `None`, any worker ID or a running Caddy container
    /// confirms that the restored gateway started.
    async fn start_container(&self, journal: &Journaled<'_>, expected: Option<&str>) -> Result<()> {
        self.start_named(journal, &self.name)
            .await
            .map_err(|error| match error {
                IngressError::Docker(piqueld_docker::DockerError::PortInUse(_)) => {
                    UnmetRequirement::Ports.into()
                }
                error => error,
            })?;
        if expected.is_none()
            && let Some(container) = self.container().await?
            && container["Config"]["Cmd"][0] == "caddy"
        {
            return if Self::running(&container) {
                Ok(())
            } else {
                Err(IngressError::GatewayStopped)
            };
        }
        wait::poll_until(STARTUP_TIMEOUT, STARTUP_POLL, || async {
            match self.active_gateway().await {
                Ok(id) => expected.is_none_or(|expected| id == expected).then_some(()),
                Err(error) => {
                    log_error!(DEBUG, error, "waiting for HAProxy administration");
                    None
                }
            }
        })
        .await
        .ok_or(IngressError::GatewayNotReady)?;
        tracing::info!(gateway=%self.name,image=haproxy::IMAGE,"started managed ingress");
        Ok(())
    }

    /// Verifies an existing container with a matching spec hash still has the
    /// managed image, user, command, host security settings, port bindings, and
    /// environment, rather than trusting the hash label alone. Settings the spec
    /// leaves unset must be empty, as Docker reports them `null`, `[]` or `{}`.
    pub(super) fn check_container_configuration(current: &Value, spec: &Value) -> Result<()> {
        fn same(current: &Value, spec: &Value) -> bool {
            let empty = |value: &Value| {
                value.is_null()
                    || value.as_array().is_some_and(Vec::is_empty)
                    || value.as_object().is_some_and(serde_json::Map::is_empty)
            };
            current == spec || (empty(current) && empty(spec))
        }
        for field in ["Image", "User", "Cmd"] {
            if current["Config"][field] != spec[field] {
                return Err(IngressError::ContainerField { field });
            }
        }
        let host_field = |field: &'static str| {
            if same(&current["HostConfig"][field], &spec["HostConfig"][field]) {
                Ok(())
            } else {
                Err(IngressError::HostConfiguration { field })
            }
        };
        host_field("Binds")?;
        if current["HostConfig"]["RestartPolicy"]["Name"] != "unless-stopped" {
            return Err(IngressError::RestartPolicy);
        }
        for field in [
            "ReadonlyRootfs",
            "CapDrop",
            "CapAdd",
            "SecurityOpt",
            "Sysctls",
            "Tmpfs",
            "NetworkMode",
        ] {
            host_field(field)?;
        }
        if !same(
            &current["HostConfig"]["PortBindings"],
            &spec["HostConfig"]["PortBindings"],
        ) {
            return Err(IngressError::PortBindings);
        }
        let environment = current["Config"]["Env"]
            .as_array()
            .ok_or(IngressError::EnvironmentAbsent)?;
        for expected in spec["Env"]
            .as_array()
            .ok_or(IngressError::SpecEnvironmentAbsent)?
        {
            if !environment.contains(expected) {
                return Err(IngressError::EnvironmentConflict);
            }
        }
        if current["HostConfig"]["Privileged"] == true {
            return Err(IngressError::Privileged);
        }
        Ok(())
    }

    /// Connects the named container to each desired network it is not yet on.
    /// Application networks get `GwPriority` 0 so the edge network stays default.
    async fn attach_networks(
        &self,
        journal: &Journaled<'_>,
        name: &str,
        desired: &BTreeSet<String>,
    ) -> Result<()> {
        let container = self
            .named_container(name)
            .await?
            .ok_or(IngressError::GatewayDisappeared)?;
        for network in Self::missing_networks(&container, desired) {
            journal
                .change(|docker| docker.connect_network(network, name))
                .await?;
        }
        Ok(())
    }

    /// The networks the gateway `container` is attached to, besides the edge
    /// network.
    fn attached_networks<'a>(&'a self, container: &'a Value) -> impl Iterator<Item = &'a String> {
        container["NetworkSettings"]["Networks"]
            .as_object()
            .into_iter()
            .flat_map(serde_json::Map::keys)
            .filter(move |name| *name != &self.name)
    }

    /// Attached networks, other than the verified `networks`, whose
    /// containers could pass for tailnet clients while a private listener is
    /// configured: their subnets overlap the tailnet ranges or are unknown.
    /// They must be detached before the private listener serves, even when
    /// their application's routes are retained.
    async fn exposing_networks(
        &self,
        container: &Value,
        networks: &BTreeSet<String>,
    ) -> Result<Vec<String>> {
        let mut exposing = Vec::new();
        if self.node().is_none() {
            return Ok(exposing);
        }
        for name in self
            .attached_networks(container)
            .filter(|name| !networks.contains(*name))
        {
            let Some(network) = self.docker.inspect_network(name).await? else {
                continue;
            };
            let mut subnets = Self::subnets(&network).peekable();
            let known = subnets.peek().is_some();
            if !known
                || !subnets
                    .all(|subnet| Subnet::parse(subnet).is_some_and(|s| !s.overlaps_tailnet()))
            {
                exposing.push(name.clone());
            }
        }
        Ok(exposing)
    }

    /// Detaches the gateway from `network`.
    async fn detach(&self, journal: &Journaled<'_>, network: &str) -> Result<()> {
        journal
            .change(|docker| docker.disconnect_network(network, &self.name))
            .await
    }

    /// Desired networks the inspected container is not attached to.
    fn missing_networks<'a>(
        container: &Value,
        desired: &'a BTreeSet<String>,
    ) -> impl Iterator<Item = &'a String> {
        let attached = container["NetworkSettings"]["Networks"].clone();
        desired
            .iter()
            .filter(move |network| attached.get(network.as_str()).is_none())
    }

    /// Converges attachments and routes; a matching gateway records no action.
    /// Attaches new networks before loading routes, and detaches stale networks
    /// only after the new configuration no longer references them, except
    /// those exposing the private listener, which go first. When removing
    /// that listener, loads the new configuration before any new attachment.
    pub(super) async fn configure_gateway(
        &self,
        table: &RoutingTable,
        networks: &BTreeSet<String>,
    ) -> Result<()> {
        let container = self
            .container()
            .await?
            .ok_or(IngressError::GatewayDisappeared)?;
        let desired = self.configuration(table).await?;
        let current = self.active_gateway().await?;
        let (expected, startup) = desired.render();
        let reload = current != expected;
        let repair = !reload && self.active_configuration().await?.as_deref() != Some(&startup);
        if !reload && !repair {
            self.tcp.write().record_applied();
        }
        let removing_private = self.node().is_none() && current.starts_with("private-");
        let exposing = self.exposing_networks(&container, networks).await?;
        let mut retained = self.proxied_networks(table);
        retained.retain(|name| !exposing.contains(name));
        let stale: Vec<String> = self
            .attached_networks(&container)
            .filter(|name| !networks.contains(*name) && !retained.contains(*name))
            .cloned()
            .collect();
        if !reload
            && !repair
            && stale.is_empty()
            && Self::missing_networks(&container, networks)
                .next()
                .is_none()
        {
            return Ok(());
        }
        let journal = self
            .journal(Phase::IngressConfigureRoutes, &self.name)
            .await?;
        let result = async {
            for network in &exposing {
                self.detach(&journal, network).await?;
            }
            let attach = || self.attach_networks(&journal, &self.name, networks);
            if !removing_private {
                attach().await?;
            }
            if reload {
                self.apply_gateway(&journal, &desired).await?;
                tracing::info!(
                    applications = table.len(),
                    "applied ingress routing configuration"
                );
            }
            if repair {
                self.save_active(&journal, &startup).await?;
            }
            if reload || repair {
                self.tcp.write().record_applied();
                self.prune_gateway_bundles(&desired).await?;
            }
            if removing_private {
                attach().await?;
            }
            for network in stale.iter().filter(|name| !exposing.contains(name)) {
                self.detach(&journal, network).await?;
            }
            Ok(())
        }
        .await;
        journal.finish(result).await
    }

    /// The containers the next log relay reads, starting with a different one
    /// each relay: a slow engine can use up a relay's time budget on the
    /// first, and the others must still get their turn. A relay that times
    /// out has already taken its turn.
    pub(super) fn relay_order(&self) -> [String; 3] {
        let mut order = [self.name.clone(), self.node_name(), self.tunnel_name()];
        let relay = self
            .relays
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let first = relay % order.len();
        order.rotate_left(first);
        order
    }

    /// Forwards `HAProxy`'s and `cloudflared`'s log lines emitted since the
    /// previous relay, or since the daemon started, into daemon logs, and the
    /// apps node's at debug level since `tailscaled` is verbose. At most
    /// [`LOG_LINES`] lines per container and pass are read; a warning says
    /// when that cut a burst short.
    pub(super) async fn relay_logs(&self) -> Result<()> {
        if !self.enabled() {
            return Ok(());
        }
        let order = self.relay_order();
        let mut since = self.logs_since.lock().await;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        for name in order {
            if self.named_container(&name).await?.is_none() {
                continue;
            }
            let from = since.get(&name).copied().unwrap_or(self.logs_from);
            let lines = self
                .docker
                .log_lines(&name, LOG_LINES, Some((from, now)))
                .await?;
            if lines.len() >= usize::from(LOG_LINES) {
                tracing::warn!(container=%name, "more than {LOG_LINES} log lines in one pass; only the latest are relayed");
            }
            for line in lines {
                if line.contains(super::traffic::ACCESS_LOGGER) {
                    continue;
                }
                if name == self.name {
                    tracing::info!(gateway=%name,haproxy=%line,"HAProxy diagnostic");
                } else if name == self.tunnel_name() {
                    tracing::info!(tunnel=%name,cloudflared=%line,"cloudflared diagnostic");
                } else if let crate::tailnet::Diagnostic::Message(line) =
                    crate::tailnet::Diagnostic::from(line.as_str())
                {
                    tracing::debug!(node=%name,tailscale=%line,"apps tailnet node diagnostic");
                }
            }
            since.insert(name, now);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::UnmetRequirement;
    use crate::ingress::tests::Engine;

    /// Docker refusing the gateway start over a taken host port is named as
    /// the cause.
    #[tokio::test]
    async fn a_taken_host_port_is_an_unmet_requirement() {
        let engine = Engine::serving(|_| {
            axum::Router::new().fallback(|| async {
                (
                    hyper::StatusCode::INTERNAL_SERVER_ERROR,
                    axum::Json(serde_json::json!({"message": "driver failed programming external connectivity on endpoint piqueld-ingress: Bind for 0.0.0.0:80 failed: port is already allocated"})),
                )
            })
        })
        .await;
        let ingress = engine.ingress(true);
        let journal = ingress
            .journal(piqueld_core::Phase::IngressStartGateway, "gateway")
            .await
            .expect("the journal records the phase");
        let result = ingress.start_container(&journal, None).await;
        let error = journal
            .finish(result)
            .await
            .expect_err("the journal rejects a failing phase");
        assert!(
            matches!(error.unmet(), Some(UnmetRequirement::Ports)),
            "{error:?}"
        );
    }
}
