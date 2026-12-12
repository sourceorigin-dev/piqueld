//! Reads a `tailscaled`'s state through its `LocalAPI`, the HTTP API its
//! socket serves and the `tailscale` CLI uses. The daemon's tailnet node, the
//! apps node and the Tailscale listen mode read their `tailscaled` this way;
//! the daemon still runs the CLI to log its node in and change Serve.
//!
//! ```text
//! status        GET   /localapi/v0/status?peers=false
//! whois         GET   /localapi/v0/whois?addr=<ip>
//! certificate   GET   /localapi/v0/cert/<name>?type=cert
//! key pair      GET   /localapi/v0/cert/<name>?type=pair[&min_validity=<seconds>s]
//! serve config  GET   /localapi/v0/serve-config
//! services      GET   /localapi/v0/prefs
//! advertise     PATCH /localapi/v0/prefs
//! start         POST  /localapi/v0/start
//! login         POST  /localapi/v0/login-interactive
//! ```

pub mod api;
pub use api::{TailnetTag, TailscaleApi, TailscaleApiError, VipService};

use crate::unix_http::{UnixHttp, UnixHttpError};
use hyper::Method;
use piqueld_core::tailnet::{BackendState, TailnetPeer};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    time::Duration,
};
use thiserror::Error;
use zeroize::Zeroizing;

/// The socket of the host's `tailscaled` on Linux, which the `tailscale` CLI
/// uses unless told otherwise.
pub const HOST_SOCKET: &str = "/var/run/tailscale/tailscaled.sock";

/// Why a `LocalAPI` read failed.
#[derive(Debug, Error)]
pub enum LocalApiError {
    /// `tailscaled` didn't answer, or answered with an error.
    #[error("failed to ask tailscaled at {}", socket.display())]
    Ask {
        /// The `tailscaled`'s socket.
        socket: PathBuf,
        /// The failed request.
        #[source]
        source: UnixHttpError,
    },
    /// The answer is not the expected JSON.
    #[error("invalid tailscale {what}")]
    Invalid {
        /// What was read, such as `status`.
        what: &'static str,
        /// The decoding failure.
        #[source]
        source: serde_json::Error,
    },
}

/// Client for one `tailscaled`'s `LocalAPI`. Constructing it performs no I/O.
pub struct LocalApi {
    /// The client of `LocalAPI`'s Unix socket.
    http: UnixHttp,
}

impl LocalApi {
    /// The `LocalAPI` on `socket`, bounding each request by `timeout`.
    #[must_use]
    pub fn new(socket: PathBuf, timeout: Duration) -> Self {
        Self {
            http: UnixHttp::new(socket, "local-tailscaled.sock", timeout),
        }
    }

    /// The `tailscaled`'s socket.
    #[must_use]
    pub fn socket(&self) -> &Path {
        self.http.socket()
    }

    /// Reads `/localapi/v0/<path>`, requiring a successful status.
    async fn read(&self, path: &str) -> Result<Vec<u8>, LocalApiError> {
        self.send(Method::GET, path, None).await
    }

    /// Sends `method` to `/localapi/v0/<path>` with an optional JSON `body`,
    /// requiring a successful status.
    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<Vec<u8>, LocalApiError> {
        self.http
            .checked(method, &format!("/localapi/v0/{path}"), body)
            .await
            .map_err(|source| LocalApiError::Ask {
                socket: self.socket().to_owned(),
                source,
            })
    }

    /// Reads and decodes `/localapi/v0/<path>`; `what` names it in errors.
    async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        what: &'static str,
    ) -> Result<T, LocalApiError> {
        serde_json::from_slice(&self.read(path).await?)
            .map_err(|source| LocalApiError::Invalid { what, source })
    }

    /// The node's own status, without its peers.
    ///
    /// # Errors
    /// Fails when `tailscaled` doesn't answer or answers with an error.
    pub async fn status(&self) -> Result<Status, LocalApiError> {
        self.get("status?peers=false", "status").await
    }

    /// Who the tailnet node at `address` is.
    ///
    /// # Errors
    /// Fails when `tailscaled` doesn't answer, or knows no node there.
    pub async fn whois(&self, address: IpAddr) -> Result<TailnetPeer, LocalApiError> {
        let response: WhoIs = self.get(&format!("whois?addr={address}"), "whois").await?;
        Ok(response.into_peer())
    }

    /// The PEM certificate chain for the node's DNS name `name`. Like
    /// `tailscale cert`, `tailscaled` issues it on first use and renews it
    /// before it expires.
    ///
    /// # Errors
    /// Fails when `tailscaled` doesn't answer or can't issue the certificate.
    pub async fn certificate(&self, name: &str) -> Result<Vec<u8>, LocalApiError> {
        self.read(&format!("cert/{name}?type=cert")).await
    }

    /// The PEM private key, then the certificate chain, for `name`: the
    /// node's DNS name, or the name of a Tailscale Service it hosts.
    /// `tailscaled` issues it on first use, and first renews one that expires
    /// within `min_validity`.
    ///
    /// # Errors
    /// Fails when `tailscaled` doesn't answer or can't issue the certificate,
    /// such as for a Service not approved for the node.
    pub async fn key_pair(
        &self,
        name: &str,
        min_validity: Duration,
    ) -> Result<Zeroizing<Vec<u8>>, LocalApiError> {
        let path = format!(
            "cert/{name}?type=pair&min_validity={}s",
            min_validity.as_nanos().div_ceil(1_000_000_000)
        );
        self.read(&path).await.map(Zeroizing::new)
    }

    /// The Tailscale Services the node advertises, such as `svc:notes`.
    ///
    /// # Errors
    /// Fails when `tailscaled` doesn't answer or answers with an error.
    pub async fn advertised_services(&self) -> Result<Vec<String>, LocalApiError> {
        let prefs: Prefs = self.get("prefs", "prefs").await?;
        Ok(prefs.advertise_services.unwrap_or_default())
    }

    /// Makes the node advertise exactly `services`, such as `svc:notes`.
    ///
    /// # Errors
    /// Fails when `tailscaled` doesn't answer or refuses the change.
    pub async fn advertise_services(&self, services: &[String]) -> Result<(), LocalApiError> {
        let body = json!({"AdvertiseServicesSet":true,"AdvertiseServices":services});
        self.send(Method::PATCH, "prefs", Some(&body)).await?;
        Ok(())
    }

    /// Starts the node with a Tailscale auth key so a node in `NeedsLogin`
    /// joins the tailnet without an interactive login or container restart.
    ///
    /// # Errors
    /// Fails when `tailscaled` does not answer or rejects either request.
    pub async fn start_with_auth_key(&self, auth_key: &str) -> Result<(), LocalApiError> {
        let body = json!({"AuthKey": auth_key});
        self.send(Method::POST, "start", Some(&body)).await?;
        self.send(Method::POST, "login-interactive", None).await?;
        Ok(())
    }

    /// The node's Serve configuration.
    ///
    /// # Errors
    /// Fails when `tailscaled` doesn't answer or answers with an error.
    pub async fn serve_config(&self) -> Result<ServeConfig, LocalApiError> {
        let config: Option<ServeConfig> = self.get("serve-config", "serve config").await?;
        Ok(config.unwrap_or_default())
    }
}

/// The fields piqueld reads from a `tailscaled`'s status.
#[derive(Debug, Deserialize)]
pub struct Status {
    /// The node's state.
    #[serde(rename = "BackendState")]
    pub backend_state: BackendState,
    /// Interactive login URL while the node needs login.
    #[serde(rename = "AuthURL", default)]
    pub auth_url: String,
    /// This node, once `tailscaled` reports it.
    #[serde(rename = "Self")]
    node: Option<NodeStatus>,
}

/// This node, as `tailscaled` reports it.
#[derive(Debug, Deserialize)]
struct NodeStatus {
    /// Its stable Tailscale node ID (such as `n12345CNTRL`), empty before login.
    #[serde(rename = "ID", default)]
    id: String,
    /// Its fully qualified DNS name.
    #[serde(rename = "DNSName")]
    dns_name: String,
    /// `null` until the node has logged in.
    #[serde(rename = "TailscaleIPs")]
    addresses: Option<Vec<IpAddr>>,
}

impl Status {
    /// Whether the node is logged in and connected.
    #[must_use]
    pub fn running(&self) -> bool {
        self.backend_state == BackendState::Running
    }

    /// The node's stable Tailscale device ID, once it has logged in.
    #[must_use]
    pub fn node_id(&self) -> Option<&str> {
        self.node
            .as_ref()
            .map(|node| node.id.as_str())
            .filter(|id| !id.is_empty())
    }

    /// The node's DNS name, without its trailing dot, once it has one.
    #[must_use]
    pub fn dns_name(&self) -> Option<String> {
        self.node
            .as_ref()
            .map(|node| node.dns_name.trim_end_matches('.').to_owned())
            .filter(|name| !name.is_empty())
    }

    /// The node's tailnet addresses, none before it has logged in.
    pub fn addresses(&self) -> impl Iterator<Item = IpAddr> {
        self.node
            .iter()
            .flat_map(|node| node.addresses.iter().flatten().copied())
    }
}

/// The fields piqueld reads from a `tailscaled`'s preferences.
#[derive(Deserialize)]
struct Prefs {
    /// The Tailscale Services the node advertises; `null` for none.
    #[serde(rename = "AdvertiseServices", default)]
    advertise_services: Option<Vec<String>>,
}

/// The fields piqueld reads from a `whois` answer.
#[derive(Deserialize)]
struct WhoIs {
    /// The peer's node.
    #[serde(rename = "Node")]
    node: WhoIsNode,
    /// The peer's user, if it has a profile.
    #[serde(rename = "UserProfile")]
    user: Option<WhoIsUser>,
}

/// A peer's node, as a `whois` answer describes it.
#[derive(Deserialize)]
struct WhoIsNode {
    /// Fully qualified name, e.g. `laptop.tail1234.ts.net.`.
    #[serde(rename = "Name")]
    name: String,
    /// Absent or null for untagged nodes.
    #[serde(rename = "Tags", default)]
    tags: Option<Vec<String>>,
}

/// A peer's user, as a `whois` answer describes it.
#[derive(Deserialize)]
struct WhoIsUser {
    /// The user's login name.
    #[serde(rename = "LoginName")]
    login: String,
}

impl WhoIs {
    /// Tagged nodes belong to no user, whatever profile `tailscaled` reports.
    fn into_peer(self) -> TailnetPeer {
        let node = self
            .node
            .name
            .split('.')
            .next()
            .unwrap_or_default()
            .to_owned();
        let tags = self.node.tags.unwrap_or_default();
        let login = self.user.filter(|_| tags.is_empty()).map(|user| user.login);
        TailnetPeer { login, node, tags }
    }
}

/// The node's TCP ports in its Serve configuration, by number.
#[derive(Default, Deserialize)]
pub struct ServeConfig {
    /// The Serve handler of each TCP port.
    #[serde(rename = "TCP", default)]
    tcp: BTreeMap<u16, PortHandler>,
}

/// What serves one TCP port.
#[derive(Deserialize)]
struct PortHandler {
    /// `<host>:<port>` a TCP forward sends connections to.
    #[serde(rename = "TCPForward")]
    tcp_forward: Option<String>,
}

/// How the node serves one TCP port.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PortUse {
    /// Not in the Serve configuration.
    Unserved,
    /// Forwarded to this address, such as another piqueld's listener.
    Forwarded(SocketAddr),
    /// Served some other way, such as a web handler, which piqueld can't
    /// tell is in use.
    Other,
}

impl ServeConfig {
    /// How `port` is served.
    #[must_use]
    pub fn port(&self, port: u16) -> PortUse {
        match self.tcp.get(&port) {
            None => PortUse::Unserved,
            Some(handler) => handler
                .tcp_forward
                .as_deref()
                .and_then(|target| target.parse().ok())
                .map_or(PortUse::Other, PortUse::Forwarded),
        }
    }
}

/// A stand-in `tailscaled` serving recorded `LocalAPI` answers on a socket in
/// a temporary directory, for tests. It stops when dropped.
#[cfg(any(test, feature = "testing"))]
pub struct FakeLocalApi {
    /// The socket it serves on.
    socket: PathBuf,
    /// The temporary directory holding the socket; deleted when dropped.
    _directory: tempfile::TempDir,
    /// Requests received in order, without headers or bodies.
    requests: std::sync::Arc<parking_lot::Mutex<Vec<String>>>,
    /// The serving tasks, stopped when dropped.
    _server: tokio::task::JoinSet<()>,
}

#[cfg(any(test, feature = "testing"))]
impl FakeLocalApi {
    /// Answers each `(path, status, body)`, such as
    /// `("/localapi/v0/status?peers=false", 200, "{…}")`, matching the path
    /// with its query exactly; any other path gets a 404.
    ///
    /// Must run inside a Tokio runtime.
    ///
    /// # Errors
    /// Fails when the socket can't be bound.
    pub fn serve(answers: &[(&str, u16, &str)]) -> std::io::Result<Self> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let directory = tempfile::tempdir()?;
        let socket = directory.path().join("tailscaled.sock");
        let listener = tokio::net::UnixListener::bind(&socket)?;
        let answers: Vec<(String, u16, String)> = answers
            .iter()
            .map(|&(path, status, body)| (path.to_owned(), status, body.to_owned()))
            .collect();
        let requests = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
        let received = std::sync::Arc::clone(&requests);
        let mut server = tokio::task::JoinSet::new();
        server.spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    if stream.read_exact(&mut byte).await.is_err() {
                        break;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head);
                let path = head.split(' ').nth(1).unwrap_or_default();
                received.lock().push(path.to_owned());
                let (status, body) = answers
                    .iter()
                    .find(|(answered, ..)| answered == path)
                    .map_or((404, "no such path"), |(_, status, body)| (*status, body));
                let response = format!(
                    "HTTP/1.1 {status} Fake\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                #[expect(
                    clippy::let_underscore_must_use,
                    reason = "the fake LocalAPI peer may have hung up"
                )]
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        Ok(Self {
            socket,
            _directory: directory,
            _server: server,
            requests,
        })
    }

    /// Paths received so far, in request order.
    #[must_use]
    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().clone()
    }

    /// The fake's socket.
    #[must_use]
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// A client of the fake.
    #[must_use]
    pub fn api(&self) -> LocalApi {
        LocalApi::new(self.socket.clone(), Duration::from_secs(5))
    }
}

#[cfg(test)]
mod tests;
