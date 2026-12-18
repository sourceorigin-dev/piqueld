//! Checks that the host ports a service is about to publish are free before
//! Docker updates it.
use super::{BollardDocker, DesiredService, DockerError, ListServicesOptionsBuilder};
use crate::errors::BollardResult;
use crate::identity::SWARM_SERVICE_ID_LABEL;
use bollard::models::{EndpointPortConfigProtocolEnum, PortSummaryTypeEnum};
use bollard::query_parameters::ListContainersOptionsBuilder;
use piqueld_core::manifest::ValidatedPublishedPort;
use piqueld_core::resource::{APPLICATION_LABEL, INSTANCE_LABEL};
use piqueld_core::tcp_state::TcpRow;
use std::collections::{BTreeSet, HashMap};

/// The kernel's TCP socket tables: IPv4, then IPv6.
const SOCKET_TABLES: [&str; 2] = ["/proc/net/tcp", "/proc/net/tcp6"];

impl BollardDocker {
    /// Fails with [`DockerError::PortTaken`] when a host port `desired`
    /// publishes, and `current` doesn't already hold, is published over TCP by a
    /// Swarm service of another environment, in either mode, or by a
    /// container of such a service or of none, or when another program on
    /// this host listens on it. A service running no replica binds nothing,
    /// so it passes. Its own environment's services and containers, a task
    /// container still stopping after its service was removed, and the
    /// listeners of the ports they publish, are left to the plan, which moves
    /// ports between them, and to Swarm, which starts a task once its port is
    /// free.
    pub(super) async fn check_ports_free(
        &self,
        desired: &DesiredService,
        current: &[ValidatedPublishedPort],
    ) -> Result<(), DockerError> {
        if desired.replicas == 0 {
            return Ok(());
        }
        let added = desired
            .published
            .iter()
            .map(|port| port.published.get())
            .filter(|port| !current.iter().any(|held| held.published.get() == *port))
            .collect::<BTreeSet<_>>();
        if added.is_empty() {
            return Ok(());
        }
        let taken = |port: u16, holder: String| DockerError::PortTaken { port, holder };
        let services = self
            .client()?
            .list_services(Some(ListServicesOptionsBuilder::default().build()))
            .await
            .or_request("list services publishing ports")?;
        let same_environment = |labels: Option<&HashMap<String, String>>| {
            [INSTANCE_LABEL, APPLICATION_LABEL]
                .iter()
                .all(|key| labels.and_then(|labels| labels.get(*key)) == desired.labels.get(*key))
        };
        let mut sibling_ports = BTreeSet::new();
        let mut service_labels = HashMap::new();
        for service in services {
            let name = service
                .spec
                .as_ref()
                .and_then(|spec| spec.name.clone())
                .unwrap_or_default();
            let mut ports = service
                .spec
                .iter()
                .filter_map(|spec| spec.endpoint_spec.as_ref())
                .chain(
                    service
                        .endpoint
                        .iter()
                        .filter_map(|endpoint| endpoint.spec.as_ref()),
                )
                .flat_map(|endpoint| endpoint.ports.iter().flatten())
                .chain(
                    service
                        .endpoint
                        .iter()
                        .flat_map(|endpoint| endpoint.ports.iter().flatten()),
                )
                .filter(|port| {
                    !matches!(
                        port.protocol,
                        Some(
                            EndpointPortConfigProtocolEnum::UDP
                                | EndpointPortConfigProtocolEnum::SCTP
                        )
                    )
                })
                .filter_map(|port| port.published_port)
                .filter_map(|port| u16::try_from(port).ok());
            if let Some(id) = &service.id {
                service_labels.insert(
                    id.clone(),
                    service
                        .spec
                        .as_ref()
                        .and_then(|spec| spec.labels.clone())
                        .unwrap_or_default(),
                );
            }
            if name == desired.name.as_str() {
                continue;
            }
            if same_environment(service.spec.as_ref().and_then(|spec| spec.labels.as_ref())) {
                let running = service
                    .spec
                    .as_ref()
                    .and_then(|spec| spec.mode.as_ref())
                    .and_then(|mode| mode.replicated.as_ref())
                    .and_then(|replicated| replicated.replicas)
                    .is_some_and(|replicas| replicas > 0);
                if running {
                    sibling_ports.extend(ports);
                }
                continue;
            }
            if let Some(port) = ports.find(|port| added.contains(port)) {
                let managed = service
                    .spec
                    .as_ref()
                    .and_then(|spec| spec.labels.as_ref())
                    .is_some_and(|labels| labels.contains_key(APPLICATION_LABEL));
                return Err(taken(
                    port,
                    if managed {
                        "a service of another environment".to_owned()
                    } else {
                        format!("service {name}")
                    },
                ));
            }
        }
        let containers = self
            .client()?
            .list_containers(Some(ListContainersOptionsBuilder::default().build()))
            .await
            .or_request("list containers publishing ports")?;
        for container in containers {
            let mut ports = container
                .ports
                .iter()
                .flatten()
                .filter(|port| {
                    !matches!(
                        port.typ,
                        Some(PortSummaryTypeEnum::UDP | PortSummaryTypeEnum::SCTP)
                    )
                })
                .filter_map(|port| port.public_port);
            let labels = Self::task_labels(container.labels.as_ref(), &service_labels);
            let stopping = labels
                .get(SWARM_SERVICE_ID_LABEL)
                .is_some_and(|id| !service_labels.contains_key(id));
            if stopping || same_environment(Some(&labels)) {
                sibling_ports.extend(ports);
                continue;
            }
            if let Some(port) = ports.find(|port| added.contains(port)) {
                let managed = labels.contains_key(APPLICATION_LABEL);
                let name = container
                    .names
                    .iter()
                    .flatten()
                    .next()
                    .map_or("", |name| name.trim_start_matches('/'));
                return Err(taken(
                    port,
                    if managed {
                        "a service of another environment".to_owned()
                    } else {
                        format!("container {name}")
                    },
                ));
            }
        }
        if let Some(port) = Self::host_listeners()
            .await
            .into_iter()
            .find(|port| added.contains(port) && !sibling_ports.contains(port))
        {
            return Err(taken(port, "another program on the host".to_owned()));
        }
        Ok(())
    }

    /// The TCP ports a socket listens on in this network namespace, from
    /// [`SOCKET_TABLES`]; a table that can't be read adds none.
    async fn host_listeners() -> BTreeSet<u16> {
        let mut ports = BTreeSet::new();
        for table in SOCKET_TABLES {
            if let Ok(contents) = tokio::fs::read_to_string(table).await {
                ports.extend(TcpRow::listening_ports(&contents));
            }
        }
        ports
    }
}
