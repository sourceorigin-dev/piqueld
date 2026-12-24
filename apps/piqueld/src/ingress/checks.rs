//! Installation checks owned by ingress: Docker compatibility and the host
//! ports the gateway publishes.

use super::{Ingress, gateway::UnmetRequirement};
use crate::tcp_state::TcpRow;
use piqueld_core::ErrorChain as _;
use piqueld_core::api::{CheckState, PublicTraffic, SystemCheck, SystemCheckId};
use std::collections::BTreeSet;

impl Ingress {
    /// Reports the Docker Engine's versions and, while ingress is enabled,
    /// whether they meet its requirements.
    pub(crate) async fn docker_check(&self) -> SystemCheck {
        let check =
            |state, message: String| SystemCheck::new(SystemCheckId::Docker, state, message);
        let version = match self.docker.version().await {
            Ok(version) => version,
            Err(error) => {
                return check(
                    CheckState::Blocked,
                    format!(
                        "Docker Engine did not report its version: {}",
                        error.chain()
                    ),
                )
                .next_step(
                    "Start Docker and make sure the daemon's user can reach docker.socket.",
                );
            }
        };
        let found = version.to_string();
        match (self.enabled(), version.supports_gateway_priority()) {
            (false, _) => check(
                CheckState::Ready,
                format!("{found}; public and private traffic are off, so no minimum applies"),
            ),
            (true, true) => check(CheckState::Ready, format!("{found} supports ingress")),
            (true, false) => check(
                CheckState::Blocked,
                UnmetRequirement::Docker(version).to_string(),
            )
            .next_step("Upgrade Docker Engine, or turn public and private traffic off."),
        }
    }

    /// Checks that ports 80 and 443 are available to the gateway: held by
    /// the running managed gateway that publishes them, or without a listener on any host
    /// address. Skipped unless public traffic arrives on them.
    pub(crate) async fn ports_check(&self) -> SystemCheck {
        let check =
            |state, message: &str| SystemCheck::new(SystemCheckId::IngressPorts, state, message);
        match self.public_traffic() {
            PublicTraffic::Off => {
                return check(CheckState::Disabled, "public traffic is off");
            }
            PublicTraffic::Tunnel => {
                return check(
                    CheckState::Disabled,
                    "the Cloudflare Tunnel is selected for public routes, so the gateway opens no host ports",
                );
            }
            PublicTraffic::Direct => {}
        }
        match self.container().await {
            Ok(Some(container))
                if Self::running(&container) && Self::publishes_ports(&container) =>
            {
                return check(
                    CheckState::Ready,
                    "held by piqueld's managed Caddy gateway, which is running",
                );
            }
            Ok(_) => {}
            Err(error) => {
                return check(
                    CheckState::Blocked,
                    &format!("could not inspect the managed gateway: {}", error.chain()),
                )
                .next_step("Check Docker; daemon logs have details.");
            }
        }
        let occupied = match Self::listening(&[80, 443]).await {
            Ok(occupied) => occupied,
            Err(error) => {
                return check(
                    CheckState::Degraded,
                    &format!("could not list this host's listening sockets: {error}"),
                )
                .next_step("Check that nothing else listens on ports 80 and 443.");
            }
        };
        if occupied.is_empty() {
            check(
                CheckState::Ready,
                "nothing listens on them, so they are free for the managed gateway, which does not hold them yet; the ingress status explains why",
            )
        } else {
            check(
                CheckState::Blocked,
                &format!(
                    "{} another listener while the managed gateway does not hold {}",
                    match occupied
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .as_slice()
                    {
                        [port] => format!("port {port} has"),
                        ports => format!("ports {} have", ports.join(" and ")),
                    },
                    if occupied.len() == 1 { "it" } else { "them" },
                ),
            )
            .next_step(
                "Stop the other web server, or route public traffic through [ingress.tunnel].",
            )
        }
    }

    /// Which of `ports` have a listening TCP socket on any host address,
    /// from `/proc/net/tcp` and `/proc/net/tcp6`. A table the kernel lacks,
    /// such as `tcp6` without IPv6, has no listeners.
    async fn listening(ports: &[u16]) -> std::io::Result<BTreeSet<u16>> {
        let mut listening = BTreeSet::new();
        for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
            match tokio::fs::read_to_string(table).await {
                Ok(table) => listening.extend(Self::listening_in(&table, ports)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(listening)
    }

    /// The `ports` listening in one `/proc/net/tcp*` table, whose rows read
    /// `sl local_address rem_address st …` with hexadecimal addresses, ports
    /// and states, `0A` being `LISTEN`:
    ///
    /// ```text
    ///   0: 00000000:0050 00000000:0000 0A …
    /// ```
    fn listening_in<'a>(table: &'a str, ports: &'a [u16]) -> impl Iterator<Item = u16> + 'a {
        TcpRow::rows(table).filter_map(|row| {
            let port = u16::from_str_radix(row.local()?.rsplit_once(':')?.1, 16).ok()?;
            (row.state() == Some(TcpRow::LISTEN) && ports.contains(&port)).then_some(port)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Ingress;

    #[test]
    fn listeners_on_any_address_are_found() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue\n\
            0: 0100007F:1F90 00000000:0000 0A 00000000:00000000\n\
            1: 0A00000A:01BB 00000000:0000 0A 00000000:00000000\n\
            2: 0100007F:0050 0100007F:9C40 01 00000000:00000000\n";
        assert_eq!(
            Ingress::listening_in(table, &[80, 443]).collect::<Vec<_>>(),
            [443],
            "a listener on a public address counts; an established connection does not"
        );
    }
}
