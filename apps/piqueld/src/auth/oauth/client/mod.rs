//! OAuth clients, registered by Client ID Metadata Documents: a client's ID
//! is the `https` URL of a JSON document naming it and listing where it may
//! send people back. The daemon fetches each document from public addresses
//! only, so a client ID can't make it reach the host, the tailnet or a
//! private network.
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use serde::Deserialize;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use url::Url;

/// Largest client metadata document read.
const DOCUMENT_LIMIT: usize = 64 * 1024;
/// Longest fetching a document may take, connecting included.
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a fetched document is used before it is fetched again.
const CACHE_LIFETIME: Duration = Duration::from_mins(10);
/// Most documents kept at once.
const CACHE_LIMIT: usize = 256;

/// Why a client, or where it sends people back, is refused.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The client ID is no `https` URL with a DNS host and a path.
    #[error(
        "client_id must be an https URL with a DNS hostname and a path, without credentials or a fragment: {id:?}"
    )]
    InvalidId {
        /// The client ID sent.
        id: String,
        /// Why it doesn't parse as a URL, if it doesn't.
        #[source]
        cause: Option<url::ParseError>,
    },
    /// The redirect URI is not an `https` URL, or `http` on a loopback
    /// address, written canonically, without credentials or a fragment.
    #[error(
        "redirect_uri must be an https URL, or http on localhost, 127.0.0.1 or [::1], written canonically, without credentials or a fragment: {uri:?}"
    )]
    InvalidRedirect {
        /// The redirect URI sent.
        uri: String,
        /// Why it doesn't parse as a URL, if it doesn't.
        #[source]
        cause: Option<url::ParseError>,
    },
    /// The client ID's host couldn't be resolved.
    #[error("{host} could not be resolved")]
    Resolve {
        /// The client ID's host.
        host: String,
        /// Why the lookup failed.
        #[source]
        cause: std::io::Error,
    },
    /// The client's host resolves to an address that isn't public.
    #[error("{host} resolves to an address that is not public")]
    PrivateAddress {
        /// The client ID's host.
        host: String,
    },
    /// The document couldn't be fetched.
    #[error("the client's metadata document could not be fetched")]
    Fetch(#[source] reqwest::Error),
    /// The document's response wasn't a success.
    #[error("the client's metadata document answered {0}")]
    Status(reqwest::StatusCode),
    /// The document is over [`DOCUMENT_LIMIT`].
    #[error("the client's metadata document is over {DOCUMENT_LIMIT} bytes")]
    TooLarge,
    /// The document isn't client metadata.
    #[error("the client's metadata document is not valid client metadata")]
    Malformed(#[source] serde_json::Error),
    /// The document names another client ID than its own URL.
    #[error("the client's metadata document names client_id {0:?}, not its own URL")]
    Mismatch(String),
    /// The client authenticates itself at the token endpoint.
    #[error(
        "the client uses token_endpoint_auth_method {0:?}, but piqueld accepts only public clients (none)"
    )]
    AuthMethod(String),
    /// The redirect URI isn't one the document lists.
    #[error("the client's metadata document does not list redirect_uri {0:?}")]
    UnlistedRedirect(String),
}

/// A client ID: the `https` URL of the client's metadata document, with a
/// DNS host and a path, exactly as the client sent it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClientId(Url);

impl ClientId {
    /// The ID, as the client sent it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// The host, which names a client whose document gives no name.
    fn host(&self) -> &str {
        self.0.host_str().unwrap_or_default()
    }
}

impl TryFrom<&str> for ClientId {
    type Error = ClientError;

    /// Refuses anything but a canonical `https` URL with a DNS host, a path
    /// other than `/`, and no credentials or fragment.
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        let invalid = |cause| ClientError::InvalidId {
            id: value.to_owned(),
            cause,
        };
        let url = Url::parse(value).map_err(|error| invalid(Some(error)))?;
        let valid = url.scheme() == "https"
            && matches!(url.host(), Some(url::Host::Domain(_)))
            && url.path() != "/"
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && url.as_str() == value;
        valid.then_some(Self(url)).ok_or_else(|| invalid(None))
    }
}

/// Where a client sends people back: an `https` URL, or `http` on a
/// loopback address, without credentials or a fragment, exactly as the
/// client sent it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedirectUri(Url);

impl RedirectUri {
    /// The URI, as the client sent it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Its host, with its port if it has one, such as `localhost:53123`.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.0[url::Position::BeforeHost..url::Position::AfterPort]
    }

    /// The URI with `pairs` added to its query.
    pub fn with_query<'a>(&self, pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
        let mut url = self.0.clone();
        url.query_pairs_mut().extend_pairs(pairs);
        url.into()
    }

    /// Whether it is a loopback address over plain HTTP, such as Claude
    /// Code's `http://localhost:<port>/callback`, whose port changes.
    fn loopback(url: &Url) -> bool {
        url.scheme() == "http"
            && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
    }

    /// Whether it is `listed`: the same string, or, for a loopback address,
    /// the same URI on any port.
    fn matches(&self, listed: &str) -> bool {
        if listed == self.as_str() {
            return true;
        }
        let Ok(mut listed) = Url::parse(listed) else {
            return false;
        };
        Self::loopback(&self.0)
            && Self::loopback(&listed)
            && listed.set_port(self.0.port()).is_ok()
            && listed == self.0
    }
}

impl TryFrom<&str> for RedirectUri {
    type Error = ClientError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        let invalid = |cause| ClientError::InvalidRedirect {
            uri: value.to_owned(),
            cause,
        };
        let url = Url::parse(value).map_err(|error| invalid(Some(error)))?;
        let valid = url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && (url.scheme() == "https" || Self::loopback(&url))
            && url.as_str() == value;
        valid.then_some(Self(url)).ok_or_else(|| invalid(None))
    }
}

/// The fields of a client metadata document piqueld reads.
#[derive(Deserialize)]
struct Document {
    /// Must equal the document's URL.
    client_id: String,
    /// The client's name, for people.
    client_name: Option<String>,
    /// Every redirect URI the client may use.
    redirect_uris: Vec<String>,
    /// How the client authenticates at the token endpoint; only `none`.
    token_endpoint_auth_method: Option<AuthMethod>,
}

/// How a client authenticates at the token endpoint.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum AuthMethod {
    /// Not at all: a public client, the only kind piqueld accepts.
    None,
    /// Any other method.
    #[serde(untagged)]
    Other(String),
}

/// A client whose metadata document was fetched and checked.
#[derive(Clone, Debug)]
pub struct Client {
    /// Its ID.
    pub id: ClientId,
    /// Its name, or its ID's host without one.
    pub name: String,
    /// The redirect URIs its document lists.
    redirect_uris: Vec<String>,
}

impl Client {
    /// The client `id`'s `document`, checked: it names `id` and asks for no
    /// client authentication.
    fn checked(id: ClientId, document: Document) -> Result<Self, ClientError> {
        if document.client_id != id.as_str() {
            return Err(ClientError::Mismatch(document.client_id));
        }
        if let Some(AuthMethod::Other(method)) = document.token_endpoint_auth_method {
            return Err(ClientError::AuthMethod(method));
        }
        let name = document
            .client_name
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| id.host().to_owned());
        Ok(Self {
            id,
            name: name.chars().take(100).collect(),
            redirect_uris: document.redirect_uris,
        })
    }

    /// Requires `uri` to be one of its redirect URIs.
    ///
    /// # Errors
    /// [`ClientError::UnlistedRedirect`] otherwise.
    pub fn redirects_to(&self, uri: &RedirectUri) -> Result<(), ClientError> {
        if self.redirect_uris.iter().any(|listed| uri.matches(listed)) {
            Ok(())
        } else {
            Err(ClientError::UnlistedRedirect(uri.as_str().to_owned()))
        }
    }
}

/// Resolves names to public addresses only, refusing a name with any other,
/// so fetching a document never reaches a private network.
struct PublicResolver;

impl PublicResolver {
    /// Whether `address` is publicly routable: for IPv4, not loopback,
    /// private, link local, shared (such as the tailnet's), multicast or
    /// reserved; for IPv6, global unicast outside the ranges that embed IPv4
    /// or are set aside for special purposes or documentation.
    fn public(address: IpAddr) -> bool {
        match address {
            IpAddr::V4(address) => Self::public_v4(address),
            IpAddr::V6(address) => match address.to_ipv4_mapped() {
                Some(mapped) => Self::public_v4(mapped),
                None => Self::public_v6(address),
            },
        }
    }

    /// [`Self::public`] for IPv4.
    fn public_v4(address: Ipv4Addr) -> bool {
        let [first, second, ..] = address.octets();
        !(address.is_private()
            || address.is_loopback()
            || address.is_link_local()
            || address.is_unspecified()
            || address.is_broadcast()
            || address.is_multicast()
            || address.is_documentation()
            || first == 0
            || first >= 240
            || (first == 100 && (64..128).contains(&second))
            || (first == 198 && (18..20).contains(&second))
            || (first == 192 && second == 0))
    }

    /// [`Self::public`] for IPv6: within `2000::/3`, but not 6to4
    /// (`2002::/16`), the IETF's special-purpose `2001::/23` (Teredo among
    /// them), or documentation (`2001:db8::/32`, `3fff::/20`).
    fn public_v6(address: Ipv6Addr) -> bool {
        let [first, second, ..] = address.segments();
        (first & 0xe000) == 0x2000
            && first != 0x2002
            && !(first == 0x2001 && (second < 0x200 || second == 0xdb8))
            && !(first == 0x3fff && second < 0x1000)
    }

    /// The addresses of `host`, all public.
    async fn lookup(host: String) -> Result<Vec<SocketAddr>, ClientError> {
        let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
            .await
            .map_err(|cause| ClientError::Resolve {
                host: host.clone(),
                cause,
            })?
            .collect();
        if addresses.iter().all(|address| Self::public(address.ip())) {
            Ok(addresses)
        } else {
            Err(ClientError::PrivateAddress { host })
        }
    }
}

impl Resolve for PublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addresses = Self::lookup(host).await?;
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

/// Fetches clients' metadata documents and keeps each for
/// [`CACHE_LIFETIME`].
pub struct Clients {
    /// Fetches over `https` from public addresses only, without following
    /// redirects or proxies.
    http: reqwest::Client,
    /// Checked clients by ID, with when each was fetched.
    cache: parking_lot::Mutex<HashMap<ClientId, (Instant, Arc<Client>)>>,
}

impl Clients {
    /// A registry with an empty cache.
    ///
    /// # Errors
    /// Returns the HTTP client's construction failure.
    pub fn new() -> Result<Self, reqwest::Error> {
        let http = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(FETCH_TIMEOUT)
            .user_agent(concat!("piqueld/", env!("CARGO_PKG_VERSION")))
            .dns_resolver(PublicResolver)
            .build()?;
        Ok(Self {
            http,
            cache: parking_lot::Mutex::default(),
        })
    }

    /// The client `id`, from the cache or its metadata document.
    ///
    /// # Errors
    /// Returns why the document couldn't be fetched or was refused.
    pub async fn get(&self, id: &ClientId) -> Result<Arc<Client>, ClientError> {
        if let Some((fetched, client)) = self.cache.lock().get(id)
            && fetched.elapsed() < CACHE_LIFETIME
        {
            return Ok(Arc::clone(client));
        }
        let client = Arc::new(Client::checked(id.clone(), self.fetch(id).await?)?);
        self.remember(Arc::clone(&client));
        Ok(client)
    }

    /// Keeps `client`, dropping expired entries, and the oldest when full.
    fn remember(&self, client: Arc<Client>) {
        let mut cache = self.cache.lock();
        cache.retain(|_, (fetched, _)| fetched.elapsed() < CACHE_LIFETIME);
        if cache.len() >= CACHE_LIMIT
            && let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (fetched, _))| *fetched)
                .map(|(id, _)| id.clone())
        {
            cache.remove(&oldest);
        }
        cache.insert(client.id.clone(), (Instant::now(), client));
    }

    /// Fetches and parses `id`'s document, reading at most
    /// [`DOCUMENT_LIMIT`] bytes.
    async fn fetch(&self, id: &ClientId) -> Result<Document, ClientError> {
        let mut response = self
            .http
            .get(id.0.clone())
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(Self::refusal)?;
        if !response.status().is_success() {
            return Err(ClientError::Status(response.status()));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(ClientError::Fetch)? {
            if body.len() + chunk.len() > DOCUMENT_LIMIT {
                return Err(ClientError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&body).map_err(ClientError::Malformed)
    }

    /// The refusal behind a failed request: the resolver's, when it refused
    /// the host, else the request's own failure.
    fn refusal(error: reqwest::Error) -> ClientError {
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            if let Some(ClientError::PrivateAddress { host }) = cause.downcast_ref() {
                return ClientError::PrivateAddress { host: host.clone() };
            }
            source = cause.source();
        }
        ClientError::Fetch(error)
    }

    /// Trusts the client `id`, named `name`, with `redirect_uris`, as if its
    /// document had just been fetched, for tests that can't serve one from a
    /// public address.
    ///
    /// # Errors
    /// Returns why `id` isn't a valid client ID.
    #[cfg(any(test, feature = "fake-docker"))]
    pub fn trust(&self, id: &str, name: &str, redirect_uris: &[&str]) -> Result<(), ClientError> {
        let document = Document {
            client_id: id.to_owned(),
            client_name: Some(name.to_owned()),
            redirect_uris: redirect_uris.iter().map(|uri| (*uri).to_owned()).collect(),
            token_endpoint_auth_method: None,
        };
        let client = Client::checked(ClientId::try_from(id)?, document)?;
        self.remember(Arc::new(client));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
