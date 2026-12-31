//! Client for Tailscale's control-plane HTTP API (`api.tailscale.com`),
//! authenticating with an OAuth client (`client_credentials` grant) to manage
//! Tailscale Services (`vip-services`) in the client's tailnet (`-`).
//!
//! ```text
//! token    POST   /api/v2/oauth/token
//! list     GET    /api/v2/tailnet/-/vip-services
//! read     GET    /api/v2/tailnet/-/vip-services/<svc:name>
//! upsert   PUT    /api/v2/tailnet/-/vip-services/<svc:name>
//! delete   DELETE /api/v2/tailnet/-/vip-services/<svc:name>
//! ```

use crate::Credential;
use hyper::body::Bytes;
use piqueld_core::manifest::TailnetService;
pub use piqueld_core::names::{TailnetTag, TailnetTagError};
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    fmt::Display,
    time::{Duration, Instant},
};
use thiserror::Error;
use tokio::sync::Mutex;
use zeroize::Zeroizing;

/// Default Tailscale API origin.
const API_BASE: &str = "https://api.tailscale.com";
/// Longest one Tailscale API or OAuth token request may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Cached OAuth access tokens refresh this long before they expire.
const TOKEN_REFRESH_MARGIN: Duration = Duration::from_secs(60);
/// Longest an OAuth access token is cached, whatever lifetime Tailscale gives.
const MAX_TOKEN_LIFETIME: Duration = Duration::from_hours(24);
/// The OAuth token request's form, without the client's ID and secret. Their
/// encoding takes at most three bytes for each of theirs, so a buffer with
/// room for all of it never grows and leaves a copy of the secret behind.
const TOKEN_FORM: &str = "client_id=&client_secret=&grant_type=client_credentials";
/// Maximum length of an API error message kept in diagnostics.
const MAX_ERROR_BODY: usize = 256;

/// Deserializes a field that Go's JSON encoder may send as `null` or omit,
/// falling back to `T::default()`.
fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// A Tailscale Service (`VIPService`) in the Tailscale API.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VipService {
    /// Service name as Tailscale spells it, such as `svc:notes`.
    pub name: String,
    /// Virtual IPv4 and IPv6 addresses assigned by Tailscale. Updating an
    /// existing service must send back the addresses Tailscale assigned.
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub addrs: Vec<String>,
    /// Optional description shown in the Tailscale admin console.
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub comment: String,
    /// Arbitrary metadata attached to the service.
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub annotations: BTreeMap<String, String>,
    /// Ports exposed by the service, such as `tcp:443` and `tcp:80`.
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub ports: Vec<String>,
    /// ACL tags attached to the service, such as `tag:piqueld-service`.
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub tags: Vec<String>,
}

/// Envelope returned by `GET /api/v2/tailnet/-/vip-services`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VipServiceList {
    /// All services in the tailnet.
    #[serde(default, deserialize_with = "deserialize_null_default")]
    vip_services: Vec<VipService>,
}

/// Response of `POST /api/v2/oauth/token`.
#[derive(Deserialize)]
struct OAuthTokenResponse {
    /// Short-lived bearer token.
    access_token: Zeroizing<String>,
    /// Token lifetime in seconds.
    #[serde(default)]
    expires_in: u64,
}

/// Response of `POST /api/v2/tailnet/-/keys`.
#[derive(Deserialize)]
struct CreatedAuthKey {
    /// The minted `tskey-auth-…` secret.
    key: Zeroizing<String>,
}

/// Error body Tailscale API endpoints return on failure.
#[derive(Deserialize)]
struct ApiErrorBody {
    /// Human-readable error message from Tailscale.
    message: String,
}

/// Cached short-lived OAuth bearer token.
struct CachedToken {
    /// Bearer token wiped on drop.
    access_token: Zeroizing<String>,
    /// Monotonic deadline at which the token expires.
    expires_at: Instant,
}

impl CachedToken {
    /// Whether the token still has more than [`TOKEN_REFRESH_MARGIN`] left.
    fn is_fresh(&self, now: Instant) -> bool {
        self.expires_at
            .checked_duration_since(now)
            .is_some_and(|remaining| remaining > TOKEN_REFRESH_MARGIN)
    }
}

/// Why a Tailscale API request failed.
#[derive(Debug, Error)]
pub enum TailscaleApiError {
    /// The HTTP transport failed.
    #[error("Tailscale API request failed")]
    Http(#[from] reqwest::Error),
    /// The OAuth token exchange was rejected.
    #[error("Tailscale OAuth token request failed ({status}): {detail}")]
    Token {
        /// HTTP status code returned by `/api/v2/oauth/token`.
        status: u16,
        /// Safe error detail from the response.
        detail: String,
    },
    /// An API endpoint returned a non-success HTTP status.
    #[error("Tailscale API {method} {path} failed ({status}): {detail}")]
    Status {
        /// HTTP method.
        method: &'static str,
        /// Request path.
        path: String,
        /// HTTP status code.
        status: u16,
        /// Safe error detail from the response.
        detail: String,
    },
    /// The response body was not valid JSON for the expected type.
    #[error("invalid Tailscale API {what}")]
    Decode {
        /// What was being decoded, such as `OAuth token`.
        what: &'static str,
        /// JSON decoding failure.
        #[source]
        source: serde_json::Error,
    },
}

/// Authenticated client for Tailscale's control-plane API.
pub struct TailscaleApi {
    /// OAuth client ID.
    client_id: String,
    /// OAuth client secret.
    client_secret: Credential,
    /// API base URL without a trailing slash.
    base_url: String,
    /// Shared HTTP client; follows no redirects and uses no proxies.
    http: reqwest::Client,
    /// Cached OAuth access token.
    token: Mutex<Option<CachedToken>>,
}

impl TailscaleApi {
    /// Creates a client for `https://api.tailscale.com` using the OAuth
    /// client `client_id` and `client_secret`.
    ///
    /// # Errors
    /// Returns HTTP client initialization failures.
    pub fn new(client_id: String, client_secret: Credential) -> reqwest::Result<Self> {
        Self::with_base_url(client_id, client_secret, API_BASE)
    }

    /// Creates a client pointing at `base_url`, without a trailing slash.
    ///
    /// # Errors
    /// Returns HTTP client initialization failures.
    pub fn with_base_url(
        client_id: String,
        client_secret: Credential,
        base_url: impl Into<String>,
    ) -> reqwest::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()?;
        Ok(Self {
            client_id,
            client_secret,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            http,
            token: Mutex::new(None),
        })
    }

    /// Lists every Tailscale Service in the OAuth client's tailnet.
    ///
    /// # Errors
    /// Returns authentication, transport, HTTP status, or JSON errors.
    pub async fn list_services(&self) -> Result<Vec<VipService>, TailscaleApiError> {
        let path = "/api/v2/tailnet/-/vip-services";
        let bytes = self.request(Method::GET, path, None).await?;
        let list: VipServiceList = decode_json(&bytes, "service list")?;
        Ok(list.vip_services)
    }

    /// Reads one Tailscale Service by name, or `None` when it does not exist.
    ///
    /// # Errors
    /// Returns authentication, transport, HTTP status, or JSON errors.
    pub async fn get_service(
        &self,
        service: &TailnetService,
    ) -> Result<Option<VipService>, TailscaleApiError> {
        let bytes = self
            .request_optional(Method::GET, &service_path(service))
            .await?;
        bytes
            .map(|bytes| decode_json(&bytes, "service"))
            .transpose()
    }

    /// Creates or updates a Tailscale Service. When updating an existing
    /// service, callers must keep its `addrs` from [`Self::get_service`].
    ///
    /// # Errors
    /// Returns authentication, transport, HTTP status, or serialization errors.
    pub async fn upsert_service(&self, service: &VipService) -> Result<(), TailscaleApiError> {
        let path = service_path(&service.name);
        self.request_json(Method::PUT, &path, service, "service request")
            .await?;
        Ok(())
    }

    /// Deletes a Tailscale Service, succeeding if it is already absent.
    ///
    /// # Errors
    /// Returns authentication, transport, or HTTP status errors.
    pub async fn delete_service(&self, service: &TailnetService) -> Result<(), TailscaleApiError> {
        self.request_optional(Method::DELETE, &service_path(service))
            .await?;
        Ok(())
    }

    /// Approves or revokes `device_id` as a host of `service` through the
    /// Tailscale API, removing the need for `autoApprovers.services` rules.
    ///
    /// # Errors
    /// Returns authentication, transport, HTTP status, or serialization errors.
    pub async fn set_service_device_approval(
        &self,
        service: &TailnetService,
        device_id: &str,
        approved: bool,
    ) -> Result<(), TailscaleApiError> {
        let path = format!("/api/v2/tailnet/-/services/{service}/device/{device_id}/approved");
        let body = serde_json::json!({ "approved": approved });
        let what = "service device approval request";
        self.request_json(Method::POST, &path, &body, what).await?;
        Ok(())
    }

    /// Mints a short-lived, single-use, preauthorized auth key carrying `tag`
    /// so the apps node can join the tailnet without a manually created key.
    ///
    /// # Errors
    /// Returns authentication, transport, HTTP status, or JSON errors.
    pub async fn create_auth_key(
        &self,
        tag: &TailnetTag,
        description: &str,
    ) -> Result<Zeroizing<String>, TailscaleApiError> {
        let body = serde_json::json!({
            "capabilities": {
                "devices": {
                    "create": {
                        "reusable": false,
                        "ephemeral": false,
                        "preauthorized": true,
                        "tags": [tag.as_str()],
                    }
                }
            },
            "expirySeconds": 300,
            "description": description,
        });
        let path = "/api/v2/tailnet/-/keys";
        let bytes = self
            .request_json(Method::POST, path, &body, "auth key request")
            .await?;
        let created: CreatedAuthKey = decode_json(&bytes, "auth key")?;
        Ok(created.key)
    }

    /// Sends an authenticated API request, requiring a 2xx response.
    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<Zeroizing<Vec<u8>>, TailscaleApiError> {
        let (status, bytes) = self.send_with_retry(method.clone(), path, body).await?;
        if status.is_success() {
            return Ok(bytes);
        }
        Err(TailscaleApiError::Status {
            method: method_label(&method),
            path: path.to_owned(),
            status: status.as_u16(),
            detail: error_detail(&bytes),
        })
    }

    /// Sends an authenticated API request without a body, treating
    /// `404 Not Found` as `None`.
    async fn request_optional(
        &self,
        method: Method,
        path: &str,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, TailscaleApiError> {
        match self.request(method, path, None).await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(TailscaleApiError::Status { status: 404, .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Sends an authenticated API request with `body` as JSON, requiring a 2xx
    /// response. An encoding failure is tagged with `what`.
    async fn request_json(
        &self,
        method: Method,
        path: &str,
        body: &impl Serialize,
        what: &'static str,
    ) -> Result<Zeroizing<Vec<u8>>, TailscaleApiError> {
        let body = serde_json::to_vec(body)
            .map_err(|source| TailscaleApiError::Decode { what, source })?;
        self.request(method, path, Some(body)).await
    }

    /// Executes `method` on `path` with a bearer token, refreshing and
    /// retrying once if Tailscale answers `401 Unauthorized`.
    async fn send_with_retry(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(StatusCode, Zeroizing<Vec<u8>>), TailscaleApiError> {
        let token = self.access_token(false).await?;
        let response = self
            .send_once(method.clone(), path, body.as_deref(), &token)
            .await?;
        if response.0 != StatusCode::UNAUTHORIZED {
            return Ok(response);
        }
        let refreshed = self.access_token(true).await?;
        self.send_once(method, path, body.as_deref(), &refreshed)
            .await
    }

    /// Sends one authenticated HTTP request and returns its status and a copy of
    /// its body, which may hold a new auth key, wiped from memory when dropped.
    async fn send_once(
        &self,
        method: Method,
        path: &str,
        body: Option<&[u8]>,
        token: &str,
    ) -> Result<(StatusCode, Zeroizing<Vec<u8>>), TailscaleApiError> {
        let mut builder = self
            .http
            .request(method, format!("{}{path}", self.base_url))
            .bearer_auth(token);
        if let Some(body) = body {
            builder = builder
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.to_vec());
        }
        let response = builder.send().await?;
        let status = response.status();
        let bytes = Zeroizing::new(response.bytes().await?.to_vec());
        Ok((status, bytes))
    }

    /// Returns a fresh OAuth access token, exchanging the client credentials
    /// when none is cached, the cached token is near expiry, or `force` is set.
    async fn access_token(&self, force: bool) -> Result<Zeroizing<String>, TailscaleApiError> {
        let mut guard = self.token.lock().await;
        let now = Instant::now();
        if !force
            && let Some(cached) = guard.as_ref()
            && cached.is_fresh(now)
        {
            return Ok(cached.access_token.clone());
        }
        let client_secret = self.client_secret.expose();
        let encoded = 3 * (self.client_id.len() + client_secret.len());
        let mut body = Zeroizing::new(String::with_capacity(TOKEN_FORM.len() + encoded));
        url::form_urlencoded::Serializer::new(&mut *body)
            .append_pair("client_id", &self.client_id)
            .append_pair("client_secret", client_secret)
            .append_pair("grant_type", "client_credentials");
        let response = self
            .http
            .post(format!("{}/api/v2/oauth/token", self.base_url))
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(Bytes::from_owner(body))
            .send()
            .await?;
        let status = response.status();
        let bytes = response.bytes().await?;
        if !status.is_success() {
            *guard = None;
            return Err(TailscaleApiError::Token {
                status: status.as_u16(),
                detail: error_detail(&bytes),
            });
        }
        let parsed: OAuthTokenResponse = decode_json(&bytes, "OAuth token")?;
        let lifetime = Duration::from_secs(parsed.expires_in).min(MAX_TOKEN_LIFETIME);
        let expires_at = Instant::now() + lifetime;
        *guard = Some(CachedToken {
            access_token: parsed.access_token.clone(),
            expires_at,
        });
        Ok(parsed.access_token)
    }
}

/// API path for one Tailscale Service (`svc:<name>`).
fn service_path(service: impl Display) -> String {
    format!("/api/v2/tailnet/-/vip-services/{service}")
}

/// Decodes a JSON response body, tagging failures with `what`.
fn decode_json<T: DeserializeOwned>(
    bytes: &[u8],
    what: &'static str,
) -> Result<T, TailscaleApiError> {
    serde_json::from_slice(bytes).map_err(|source| TailscaleApiError::Decode { what, source })
}

/// Extracts a bounded, safe message from a Tailscale error response.
fn error_detail(bytes: &[u8]) -> String {
    if let Ok(parsed) = serde_json::from_slice::<ApiErrorBody>(bytes) {
        let message = parsed.message.trim();
        if !message.is_empty() {
            return truncate(message, MAX_ERROR_BODY);
        }
    }
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        "empty response".into()
    } else {
        truncate(trimmed, MAX_ERROR_BODY)
    }
}

/// Truncates `text` to at most `max_chars` characters.
fn truncate(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}

/// Static label for the HTTP methods this client sends.
fn method_label(method: &Method) -> &'static str {
    match *method {
        Method::GET => "GET",
        Method::PUT => "PUT",
        Method::DELETE => "DELETE",
        Method::POST => "POST",
        _ => "HTTP",
    }
}

#[cfg(test)]
mod tests;
