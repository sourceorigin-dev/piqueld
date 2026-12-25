//! `HAProxy`'s master socket accepts reloads. The worker's read-only socket
//! identifies the configuration serving new connections.
use super::{Ingress, IngressError, Result, wire::Journaled};
use piqueld_config::unix_socket::UnixSocket;
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// Maximum time to connect, send a gateway command and read its response.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

impl Ingress {
    async fn gateway_command(&self, socket: &str, command: &[u8]) -> Result<String> {
        let path = self.directory.join("control").join(socket);
        tokio::time::timeout(COMMAND_TIMEOUT, async {
            let mut connection = UnixSocket::at(&path)?.connect().await?;
            connection.write_all(command).await?;
            connection.shutdown().await?;
            let mut response = String::new();
            connection.take(65536).read_to_string(&mut response).await?;
            Ok(response)
        })
        .await
        .map_err(|_| IngressError::GatewayTimeout)?
    }

    /// The configuration ID reported by the running worker.
    pub(super) async fn active_gateway(&self) -> Result<String> {
        let info = self.gateway_command("worker.sock", b"show info\n").await?;
        info.lines()
            .find_map(|line| line.strip_prefix("description: "))
            .map(str::to_owned)
            .ok_or(IngressError::GatewayNotReady)
    }

    /// Asks the master to start a new worker and checks which configuration is serving.
    pub(super) async fn reload_gateway(
        &self,
        journal: &Journaled<'_>,
        expected: &str,
    ) -> Result<()> {
        journal.request().await?;
        let response = self.gateway_command("master.sock", b"reload\n").await?;
        if response.lines().next() != Some("Success=1") {
            return Err(IngressError::ReloadRejected);
        }
        if self.active_gateway().await? != expected {
            return Err(IngressError::GatewayNotReady);
        }
        Ok(())
    }
}
