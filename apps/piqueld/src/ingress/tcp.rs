//! Public TCP listeners are independent of hostname routing.
use super::{
    Ingress, Result,
    haproxy::GatewayConfig,
    node::{PRIVATE_HTTP_PORT, PRIVATE_HTTPS_PORT},
};
use piqueld_core::{
    DockerServiceName, EnvironmentId, ObservedApplication,
    api::{PortBinding, PortState, PortsReport},
};
use piqueld_store::ingress::GatewayPort;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Tcp {
    pub(super) desired: Vec<GatewayPort>,
    pub(super) applied: Vec<GatewayPort>,
    pub(super) confirmed: bool,
}

impl Tcp {
    fn listener(port: u16) -> u16 {
        match port {
            PRIVATE_HTTP_PORT => 2377,
            PRIVATE_HTTPS_PORT => 7946,
            port => port,
        }
    }

    pub(super) fn bound(container: &Value, port: u16) -> bool {
        let key = format!("{}/tcp", Self::listener(port));
        container["HostConfig"]["PortBindings"][key]
            .as_array()
            .is_some_and(|bindings| {
                bindings.iter().any(|binding| {
                    binding["HostPort"]
                        .as_str()
                        .and_then(|value| value.parse::<u16>().ok())
                        == Some(port)
                })
            })
    }

    pub(super) fn publish(&self, spec: &mut Value) {
        for port in &self.desired {
            let published = port.published.get();
            let key = format!("{}/tcp", Self::listener(published));
            spec["ExposedPorts"][&key] = json!({});
            spec["HostConfig"]["PortBindings"][&key] =
                json!([{"HostIp":"","HostPort":published.to_string()}]);
        }
    }

    pub(super) fn configure(&self, config: &mut GatewayConfig) {
        config.lines.extend(self.desired.iter().map(Self::section));
    }

    const BOUNDARY: &str = "\nlisten tcp_";

    pub(super) fn retained(active: &str, desired: &[GatewayPort]) -> Option<GatewayConfig> {
        let (http, listeners) = active.split_once(Self::BOUNDARY)?;
        let mut config = GatewayConfig::default();
        config.lines.extend(
            http.lines()
                .filter(|line| !line.starts_with("  description "))
                .map(str::to_owned),
        );
        let wanted = desired
            .iter()
            .map(Self::section)
            .collect::<std::collections::BTreeSet<_>>();
        let mut removed = false;
        for listener in listeners.trim_end().split(Self::BOUNDARY) {
            let section = format!("listen tcp_{listener}");
            if wanted.contains(&section) {
                config.lines.push(section);
            } else {
                removed = true;
            }
        }
        removed.then_some(config)
    }

    pub(super) fn record_applied(&mut self) {
        self.applied.clone_from(&self.desired);
        self.confirmed = true;
    }

    /// Keeps known mappings still served and adds confirmed requests. Without
    /// a worker, only remove mappings absent from the startup configuration.
    pub(super) fn record_configured(&mut self, config: &str, requested: Option<Vec<GatewayPort>>) {
        self.applied.retain(|port| Self::configured(config, port));
        for port in requested.into_iter().flatten() {
            if !self.applied.contains(&port) && Self::configured(config, &port) {
                self.applied.push(port);
            }
        }
    }

    pub(super) fn configured(active: &str, port: &GatewayPort) -> bool {
        active.contains(&format!("\n{}\n", Self::section(port)))
    }

    pub(super) fn section(port: &GatewayPort) -> String {
        let server = DockerServiceName::for_service(&port.environment, &port.service);
        let listener = Self::listener(port.published.get());
        let header = if port.proxy_protocol {
            " send-proxy-v2"
        } else {
            ""
        };
        format!(
            r#"listen tcp_{listener}
  mode tcp
  bind :{listener}
  bind [::]:{listener} v6only
  timeout client 1h
  timeout server 1h
  server app {server}:{}{header} resolvers docker init-addr "$PIQUELD_INIT_ADDR" resolve-prefer ipv4"#,
            port.target
        )
    }
}

impl Ingress {
    /// Whether the last applied gateway still has a TCP listener for this environment.
    pub(crate) fn has_applied_tcp(&self, id: &EnvironmentId) -> bool {
        self.tcp
            .read()
            .applied
            .iter()
            .any(|port| &port.environment == id)
    }

    pub(crate) async fn needs_tcp_recovery(&self) -> Result<bool> {
        if self.tcp.read().confirmed {
            return Ok(false);
        }
        let unrecorded =
            |config: String| Tcp::retained(&config, &self.tcp.read().applied).is_some();
        Ok(self.active_configuration().await?.is_some_and(unrecorded)
            || self
                .candidate_configuration()
                .await?
                .is_some_and(unrecorded))
    }

    pub(super) async fn requested_tcp(&self) -> Result<Vec<GatewayPort>> {
        if !self.publishes() {
            return Ok(Vec::new());
        }
        Ok(self.store.gateway_ports().await?)
    }

    pub(super) async fn verified_tcp(&self) -> Result<Vec<GatewayPort>> {
        let requested = self.requested_tcp().await?;
        let mut tcp = self.tcp.write();
        tcp.desired.retain(|port| requested.contains(port));
        Ok(tcp.desired.clone())
    }

    pub(super) async fn desired_tcp(&self) -> Result<Vec<GatewayPort>> {
        let ports = self.requested_tcp().await?;
        if !ports.is_empty()
            && self.tcp.read().applied.is_empty()
            && let Some(active) = self.active_configuration().await?
            && let Some(container) = self.container().await?.filter(Self::running)
        {
            self.tcp.write().applied = ports
                .iter()
                .filter(|port| Tcp::bound(&container, port.published.get()))
                .filter(|port| Tcp::configured(&active, port))
                .cloned()
                .collect();
        }
        Ok(ports)
    }

    /// Excludes newly requested ports already in use from this gateway update.
    /// Returns an error if host listeners or Docker bindings cannot be read.
    pub(super) async fn defer_occupied_ports(&self, current: Option<&Value>) -> Result<()> {
        let held = current.filter(|container| Self::running(container));
        let new: Vec<_> = self
            .tcp
            .read()
            .desired
            .iter()
            .map(|port| port.published.get())
            .filter(|port| !held.is_some_and(|container| Tcp::bound(container, *port)))
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        let mut occupied = Self::listening(&new).await?;
        occupied.extend(self.docker.published_tcp_ports().await?);
        self.tcp.write().desired.retain(|port| {
            let number = port.published.get();
            !new.contains(&number) || !occupied.contains(&number)
        });
        Ok(())
    }

    pub(crate) async fn report_tcp(
        &self,
        id: &EnvironmentId,
        observed: &ObservedApplication,
        report: &mut PortsReport,
    ) {
        let available = self.health.read().await.gateway && self.is_converged();
        let tcp = self.tcp.read();
        for port in tcp.applied.iter().filter(|port| &port.environment == id) {
            let name = DockerServiceName::for_service(id, &port.service);
            let serving = available
                && observed.services.iter().any(|service| {
                    service.name == name.as_str()
                        && service.is_owned_by(self.store.instance_id(), id)
                        && service.healthy_replicas() > 0
                });
            let applied = PortBinding {
                published: port.published.get(),
                service: Some(port.service.clone()),
                target: Some(port.target.get()),
                proxy_protocol: port.proxy_protocol,
                state: if serving {
                    PortState::Serving
                } else {
                    PortState::Down
                },
            };
            match report
                .bindings
                .binary_search_by_key(&applied.published, |b| b.published)
            {
                Ok(index) => report.bindings[index] = applied,
                Err(index) => report.bindings.insert(index, applied),
            }
        }
    }
}
