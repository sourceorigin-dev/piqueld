//! Optional loopback HTTP listeners.

use super::{ListenMode, ServerConfig};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use thiserror::Error;
use tokio::net::TcpListener;

/// A loopback address could not be bound.
#[derive(Debug, Error)]
#[error("failed to bind HTTP API on {address}")]
pub struct ListenError {
    /// The address.
    address: SocketAddr,
    /// The bind failure.
    #[source]
    source: std::io::Error,
}

impl ServerConfig {
    /// Binds both loopback addresses on the configured port, or none when HTTP is off.
    ///
    /// # Errors
    /// Any bind failure aborts startup and releases listeners already bound.
    pub async fn bind_tcp(&self) -> Result<Vec<TcpListener>, ListenError> {
        let mut listeners = Vec::new();
        if self.listen_mode == ListenMode::Localhost {
            for ip in [
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                IpAddr::V6(Ipv6Addr::LOCALHOST),
            ] {
                let address = SocketAddr::new(ip, self.port);
                listeners.push(
                    TcpListener::bind(address)
                        .await
                        .map_err(|source| ListenError { address, source })?,
                );
            }
        }
        Ok(listeners)
    }
}

#[cfg(test)]
mod tests;
