//! Checks that the host ports a service is about to publish are free, so an
//! update never replaces a working service with one that can't bind.
use super::{BollardDocker, DesiredService, DockerError, ListServicesOptionsBuilder};
use crate::errors::BollardResult;
use crate::identity::SWARM_SERVICE_NAME_LABEL;
use bollard::query_parameters::ListContainersOptionsBuilder;
use piqueld_core::manifest::ValidatedPublishedPort;
use std::collections::BTreeSet;

/// The kernel's TCP socket tables: IPv4, then IPv6.
const SOCKET_TABLES: [&str; 2] = ["/proc/net/tcp", "/proc/net/tcp6"];
/// The `st` column of a listening socket in [`SOCKET_TABLES`].
const LISTEN: &str = "0A";

impl BollardDocker {
    /// Fails with [`DockerError::PortTaken`] when a host port `desired`
    /// publishes, and `current` doesn't already, is published by another
    /// Swarm service, in either mode, or by a container of another service
    /// or none, or when another program on this host listens on it. The
    /// daemon runs on the engine's host, so its socket tables are the
    /// host's.
    pub(super) async fn check_ports_free(
        &self,
        desired: &DesiredService,
        current: &[ValidatedPublishedPort],
    ) -> Result<(), DockerError> {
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
        for service in services {
            let name = service
                .spec
                .as_ref()
                .and_then(|spec| spec.name.clone())
                .unwrap_or_default();
            if name == desired.name.as_str() {
                continue;
            }
            let ports = service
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
                .filter_map(|port| port.published_port);
            if let Some(port) = ports
                .filter_map(|port| u16::try_from(port).ok())
                .find(|port| added.contains(port))
            {
                return Err(taken(port, format!("service {name}")));
            }
        }
        let containers = self
            .client()?
            .list_containers(Some(ListContainersOptionsBuilder::default().build()))
            .await
            .or_request("list containers publishing ports")?;
        for container in containers {
            if container
                .labels
                .as_ref()
                .and_then(|labels| labels.get(SWARM_SERVICE_NAME_LABEL))
                .is_some_and(|service| service == desired.name.as_str())
            {
                continue;
            }
            if let Some(port) = container
                .ports
                .iter()
                .flatten()
                .filter_map(|port| port.public_port)
                .find(|port| added.contains(port))
            {
                let name = container
                    .names
                    .iter()
                    .flatten()
                    .next()
                    .map_or("", |name| name.trim_start_matches('/'));
                return Err(taken(port, format!("container {name}")));
            }
        }
        if let Some(port) = Self::host_listeners()
            .await
            .into_iter()
            .find(|port| added.contains(port))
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
                ports.extend(Self::listening_ports(&contents));
            }
        }
        ports
    }

    /// The local ports of listening sockets in a `/proc/net/tcp` table,
    /// whose lines after the header read `sl local_address rem_address st
    /// …`, with `local_address` as `<hex address>:<hex port>`.
    ///
    /// ```text
    ///   0: 00000000:0019 00000000:0000 0A ...  -> 25
    /// ```
    pub(super) fn listening_ports(table: &str) -> impl Iterator<Item = u16> + '_ {
        table.lines().skip(1).filter_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            let local = fields.next()?;
            let state = fields.nth(1)?;
            let (_, port) = local.rsplit_once(':')?;
            (state == LISTEN)
                .then(|| u16::from_str_radix(port, 16).ok())
                .flatten()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::BollardDocker;

    #[test]
    fn only_listening_sockets_hold_a_port() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue\n   0: 00000000:0019 00000000:0000 0A 00000000:00000000\n   1: 0100007F:1F90 0100007F:D431 01 00000000:00000000\n   2: 00000000000000000000000000000000:01D1 00000000000000000000000000000000:0000 0A 00000000:00000000\n";
        assert_eq!(
            BollardDocker::listening_ports(table).collect::<Vec<_>>(),
            [25, 465]
        );
    }
}
