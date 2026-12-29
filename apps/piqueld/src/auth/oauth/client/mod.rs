//! OAuth clients, registered by Client ID Metadata Documents or by
//! themselves. A metadata document's client ID is the `https` URL of a JSON
//! document naming it and listing where it may send people back. The daemon
//! fetches each document from public addresses only, so a client ID can't
//! make it reach the host, the tailnet or a private network. A client that
//! registers itself (RFC 7591, [`Registration`]) gets a client ID carrying
//! its registration, so registering stores nothing.
use piqueld_core::auth::oauth::ClientRegistration;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    str::FromStr,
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
/// Most redirect URIs a client may register.
const REDIRECT_LIMIT: usize = 8;
/// Longest client ID registration gives, in bytes.
const REGISTERED_ID_LIMIT: usize = 4096;

/// Why a client, or where it sends people back, is refused.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The client ID is no `https` URL with a DNS host and a path, nor one
    /// registration gave.
    #[error(
        "client_id must be an https URL with a DNS hostname and a path, without credentials or a fragment, or one registration gave: {id:?}"
    )]
    InvalidId {
        /// The client ID sent.
        id: String,
        /// Why it doesn't parse as a URL, if it doesn't.
        #[source]
        cause: Option<url::ParseError>,
    },
    /// The redirect URI is not an `https` URL, or `http` on a loopback
    /// address, written canonically, without credentials, a fragment or
    /// an `iss` query parameter.
    #[error(
        "redirect_uri must be an https URL, or http on localhost, 127.0.0.1 or [::1], written canonically, without credentials, a fragment or an iss query parameter: {uri:?}"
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
    /// The client lists no public token exchange method.
    #[error(
        "the client's token_endpoint_auth_methods_supported must include \"none\" for public clients"
    )]
    NoPublicMethod,
    /// The redirect URI isn't one the client's metadata lists.
    #[error("the client's metadata does not list redirect_uri {0:?}")]
    UnlistedRedirect(String),
    /// The registration body could not be decoded as client metadata.
    #[error("the body must contain client metadata as JSON")]
    Registration(#[source] axum::extract::rejection::JsonRejection),
    /// A registration lists no redirect URI, or more than
    /// [`REDIRECT_LIMIT`].
    #[error("a registration must list 1 to {REDIRECT_LIMIT} redirect_uris")]
    RedirectCount,
    /// A registration's client ID would be over [`REGISTERED_ID_LIMIT`].
    #[error("the registration is over {REGISTERED_ID_LIMIT} bytes")]
    RegistrationTooLarge,
}

impl ClientError {
    /// The RFC 7591 `error` code refusing a registration for this reason.
    #[must_use]
    pub const fn registration_code(&self) -> &'static str {
        match self {
            Self::InvalidRedirect { .. } => "invalid_redirect_uri",
            Self::InvalidId { .. }
            | Self::Resolve { .. }
            | Self::PrivateAddress { .. }
            | Self::Fetch(_)
            | Self::Status(_)
            | Self::TooLarge
            | Self::Malformed(_)
            | Self::Mismatch(_)
            | Self::AuthMethod(_)
            | Self::NoPublicMethod
            | Self::UnlistedRedirect(_)
            | Self::Registration(_)
            | Self::RedirectCount
            | Self::RegistrationTooLarge => "invalid_client_metadata",
        }
    }
}

/// A client ID, exactly as the client sent it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ClientId {
    /// The `https` URL of the client's metadata document, with a DNS host
    /// and a path.
    Document(Url),
    /// The ID registration gave a client, and the registration it carries,
    /// checked.
    Registered(String, ClientRegistration),
}

impl ClientId {
    /// The ID, as the client sent it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Document(url) => url.as_str(),
            Self::Registered(id, _) => id,
        }
    }

    /// Checks every callback before issuing a new client ID.
    fn registered(registration: &ClientRegistration) -> Result<Self, ClientError> {
        Self::parse_registered(&registration.client_id(), RedirectUri::from_str)
    }

    /// Checks the ID and each listed URL against the rules for issuing or reusing it.
    fn parse_registered<T>(
        value: &str,
        parse_redirect: fn(&str) -> Result<T, ClientError>,
    ) -> Result<Self, ClientError> {
        if value.len() > REGISTERED_ID_LIMIT {
            return Err(ClientError::RegistrationTooLarge);
        }
        let registration =
            ClientRegistration::parse(value).ok_or_else(|| ClientError::InvalidId {
                id: value.to_owned(),
                cause: None,
            })?;
        if !(1..=REDIRECT_LIMIT).contains(&registration.redirect_uris().len()) {
            return Err(ClientError::RedirectCount);
        }
        for uri in registration.redirect_uris() {
            parse_redirect(uri)?;
        }
        Ok(Self::Registered(value.to_owned(), registration))
    }
}

impl FromStr for ClientId {
    type Err = ClientError;

    /// Refuses anything but a registration's ID, or a canonical `https` URL
    /// with a DNS host, a path other than `/`, and no credentials or
    /// fragment.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.starts_with(ClientRegistration::PREFIX) {
            return Self::parse_registered(value, RedirectUri::registered_url);
        }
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
        valid
            .then_some(Self::Document(url))
            .ok_or_else(|| invalid(None))
    }
}

/// Where a client sends people back: an `https` URL, or `http` on a
/// loopback address, exactly as the client sent it. Credentials, fragments
/// and a query parameter named `iss` are refused.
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

    /// Checks the URL as listed in an existing client ID. Older registrations
    /// may list an unused callback with an `iss` parameter.
    fn registered_url(value: &str) -> Result<Url, ClientError> {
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
        valid.then_some(url).ok_or_else(|| invalid(None))
    }
}

impl FromStr for RedirectUri {
    type Err = ClientError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let url = Self::registered_url(value)?;
        if url.query_pairs().any(|(key, _)| key == "iss") {
            return Err(ClientError::InvalidRedirect {
                uri: value.to_owned(),
                cause: None,
            });
        }
        Ok(Self(url))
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
    /// The client's preferred method, used when the supported methods list is absent.
    token_endpoint_auth_method: Option<AuthMethod>,
    /// Methods the client supports at the token endpoint, in any order.
    token_endpoint_auth_methods_supported: Option<Vec<AuthMethod>>,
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

/// A dynamic client registration request (RFC 7591 §2): the fields piqueld
/// reads. It ignores the rest, such as `grant_types` and `response_types`,
/// and answers with the metadata it holds the client to instead.
#[derive(Deserialize)]
pub struct Registration {
    /// The client's name, for people.
    client_name: Option<String>,
    /// Every redirect URI the client may use.
    #[serde(default)]
    redirect_uris: Vec<String>,
    /// How the client authenticates at the token endpoint; only `none`.
    token_endpoint_auth_method: Option<AuthMethod>,
}

/// A client's registration (RFC 7591 §3.2.1): its new ID and the metadata
/// piqueld holds it to.
#[derive(Serialize)]
pub struct Registered {
    /// The client's ID, which carries its registration.
    client_id: String,
    /// When the ID was issued, in seconds since the epoch.
    client_id_issued_at: i64,
    /// The client's name, at most [`ClientRegistration::NAME_LIMIT`]
    /// characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    client_name: Option<String>,
    /// Every redirect URI the client may use.
    redirect_uris: Vec<String>,
    /// `authorization_code` and `refresh_token`.
    grant_types: [&'static str; 2],
    /// `code`.
    response_types: [&'static str; 1],
    /// `none`: the client is public.
    token_endpoint_auth_method: &'static str,
}

impl Registration {
    /// Registers the client at `now`, if it is a public client with 1 to
    /// [`REDIRECT_LIMIT`] valid redirect URIs, as one using the
    /// authorization code flow, whatever grants it asked for.
    ///
    /// # Errors
    /// Returns why the registration is refused.
    pub fn register(self, now: i64) -> Result<Registered, ClientError> {
        if let Some(AuthMethod::Other(method)) = self.token_endpoint_auth_method {
            return Err(ClientError::AuthMethod(method));
        }
        let registration = ClientRegistration::new(self.client_name.as_deref(), self.redirect_uris);
        let id = ClientId::registered(&registration)?;
        Ok(Registered {
            client_id: id.as_str().to_owned(),
            client_id_issued_at: now,
            client_name: registration.client_name().map(str::to_owned),
            redirect_uris: registration.redirect_uris().to_vec(),
            grant_types: ["authorization_code", "refresh_token"],
            response_types: ["code"],
            token_endpoint_auth_method: "none",
        })
    }
}

/// A client whose metadata document was fetched and checked, or whose ID
/// carries its registration.
#[derive(Clone, Debug)]
pub struct Client {
    /// Its ID.
    pub id: ClientId,
    /// Its name, defaulting to the host of its metadata document or first redirect URI.
    pub name: String,
    /// The redirect URIs the client lists.
    redirect_uris: Vec<String>,
}

impl Client {
    /// The client `id`, named `name`, else `host`, with `redirect_uris`.
    fn named(id: ClientId, name: Option<&str>, host: &str, redirect_uris: Vec<String>) -> Self {
        let name = name.map(str::trim).filter(|name| !name.is_empty());
        let name = name.unwrap_or(host).chars();
        Self {
            id,
            name: name.take(ClientRegistration::NAME_LIMIT).collect(),
            redirect_uris,
        }
    }

    /// The `document` fetched from `url`, checked: it names `url` as its
    /// client ID and supports public token exchange. Without a name, it
    /// is named by `url`'s host.
    fn checked(url: Url, document: Document) -> Result<Self, ClientError> {
        if document.client_id != url.as_str() {
            return Err(ClientError::Mismatch(document.client_id));
        }
        if let Some(methods) = document.token_endpoint_auth_methods_supported {
            if !methods
                .iter()
                .any(|method| matches!(method, AuthMethod::None))
            {
                return Err(ClientError::NoPublicMethod);
            }
        } else if let Some(AuthMethod::Other(method)) = document.token_endpoint_auth_method {
            return Err(ClientError::AuthMethod(method));
        }
        let host = url.host_str().unwrap_or_default().to_owned();
        let id = ClientId::Document(url);
        Ok(Self::named(
            id,
            document.client_name.as_deref(),
            &host,
            document.redirect_uris,
        ))
    }

    /// The client whose ID carries `registration`. Without a name, it is
    /// named by its first redirect URI's host.
    fn registered(id: ClientId, registration: &ClientRegistration) -> Self {
        let uris = registration.redirect_uris();
        let url = uris.first().and_then(|uri| Url::parse(uri).ok());
        let host = url.as_ref().and_then(Url::host_str).unwrap_or_default();
        Self::named(id, registration.client_name(), host, uris.to_vec())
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

    /// Reads the registration in `id` or looks up its metadata document,
    /// using the cached copy while it is fresh.
    ///
    /// # Errors
    /// Returns why the document couldn't be fetched or was refused.
    pub async fn get(&self, id: &ClientId) -> Result<Arc<Client>, ClientError> {
        let url = match id {
            ClientId::Document(url) => url,
            ClientId::Registered(_, registration) => {
                let client = Client::registered(id.clone(), registration);
                return Ok(Arc::new(client));
            }
        };
        if let Some((fetched, client)) = self.cache.lock().get(id)
            && fetched.elapsed() < CACHE_LIFETIME
        {
            return Ok(Arc::clone(client));
        }
        let document = self.fetch(url).await?;
        let client = Arc::new(Client::checked(url.clone(), document)?);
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

    /// Fetches and parses the document at `url`, reading at most
    /// [`DOCUMENT_LIMIT`] bytes.
    async fn fetch(&self, url: &Url) -> Result<Document, ClientError> {
        let mut response = self
            .http
            .get(url.clone())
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
            token_endpoint_auth_methods_supported: None,
        };
        let ClientId::Document(url) = id.parse()? else {
            return Err(ClientError::InvalidId {
                id: id.to_owned(),
                cause: None,
            });
        };
        let client = Client::checked(url, document)?;
        self.remember(Arc::new(client));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
