//! Locally managed Cloudflare Tunnels provisioned with a DNS account's token.
use super::{ApiError, Cloudflare, Envelope, Object};
use crate::{Credential, TunnelCredentials};
use hyper::body::Bytes;
use piqueld_core::api::CloudflareAccount;
use reqwest::{Client, StatusCode, header};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

/// A tunnel operation that failed, without the provider's response body.
#[derive(Debug, thiserror::Error)]
pub enum CloudflareTunnelError {
    /// A token needs access to a zone in the account.
    #[error("Choose a Cloudflare account that owns a zone visible to this DNS provider.")]
    Account,
    /// The tunnel needs a name.
    #[error("Enter a tunnel name of up to 100 characters.")]
    Name,
    /// Invalid credentials for a locally managed tunnel.
    #[error("Import the JSON credentials of a locally managed Cloudflare Tunnel.")]
    Credentials,
    /// Cloudflare returned a malformed tunnel ID.
    #[error("Cloudflare returned an invalid tunnel ID.")]
    Id(#[from] uuid::Error),
    /// The API refused the request.
    #[error("Cloudflare returned {0}. {1}")]
    Refused(StatusCode, &'static str),
    /// The Cloudflare API could not be reached or decoded.
    #[error("Cloudflare did not return a valid tunnel response.")]
    Request(#[source] ApiError),
    /// Local secret generation failed.
    #[error("Could not generate the tunnel secret.")]
    Random(#[from] openssl::error::ErrorStack),
}

impl CloudflareTunnelError {
    /// Reports an HTTP refusal with the action's recovery advice and no response body.
    fn request(error: ApiError, advice: &'static str) -> Self {
        match error {
            ApiError::Status { status, .. } => Self::Refused(status, advice),
            other => Self::Request(other),
        }
    }
}

/// A zone's owner in the Cloudflare zone list.
#[derive(Deserialize)]
struct OwnedZone {
    /// Absent if the token can't see the owner.
    account: Option<CloudflareAccount>,
}

/// The body that creates a tunnel.
#[derive(Serialize)]
struct NewTunnel<'a> {
    /// `local`: `cloudflared` reads its configuration from its own host.
    config_src: &'a str,
    /// The tunnel's name.
    name: &'a str,
    /// The base64 secret its connectors authenticate with.
    tunnel_secret: &'a str,
}

/// A connector's credentials file, with only the fields piqueld supports.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct ConnectorFile<'a> {
    /// The Cloudflare account that owns the tunnel.
    account_tag: &'a str,
    /// The tunnel's ID.
    #[serde(rename = "TunnelID")]
    tunnel_id: String,
    /// The base64 secret the connector authenticates with.
    tunnel_secret: &'a str,
}

impl Cloudflare {
    /// Lists the accounts whose zones this token can see, once per account.
    ///
    /// # Errors
    /// Returns Cloudflare request and pagination errors.
    pub async fn tunnel_accounts(
        &self,
        http: &Client,
    ) -> Result<Vec<CloudflareAccount>, CloudflareTunnelError> {
        let zones: Vec<OwnedZone> =
            self.list(http, "/zones?per_page=50")
                .await
                .map_err(|error| {
                    CloudflareTunnelError::request(
                        error,
                        "Check the token's Zone Read permission for the zones in this account.",
                    )
                })?;
        let mut accounts: Vec<_> = zones.into_iter().filter_map(|zone| zone.account).collect();
        accounts.sort_by(|a, b| a.id.cmp(&b.id));
        accounts.dedup_by(|a, b| a.id == b.id);
        Ok(accounts)
    }

    /// Whether a value is a Cloudflare account identifier.
    fn valid_account(account: &str) -> bool {
        account.len() == 32 && account.bytes().all(|byte| byte.is_ascii_hexdigit())
    }

    /// The account's tunnel collection URL.
    fn tunnels(&self, account: &str) -> Result<String, CloudflareTunnelError> {
        if !Self::valid_account(account) {
            return Err(CloudflareTunnelError::Account);
        }
        Ok(format!("{}/accounts/{account}/cfd_tunnel", self.api))
    }

    /// Creates a locally managed tunnel and returns its connector credentials.
    ///
    /// # Errors
    /// Returns invalid input, random source or Cloudflare API errors.
    pub async fn create_tunnel(
        &self,
        http: &Client,
        account: &str,
        name: &str,
    ) -> Result<TunnelCredentials, CloudflareTunnelError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
            return Err(CloudflareTunnelError::Name);
        }
        let url = self.tunnels(account)?;
        if !self
            .tunnel_accounts(http)
            .await?
            .iter()
            .any(|a| a.id == account)
        {
            return Err(CloudflareTunnelError::Account);
        }
        let mut bytes = Zeroizing::new([0_u8; 32]);
        openssl::rand::rand_bytes(bytes.as_mut())?;
        let secret = Zeroizing::new(openssl::base64::encode_block(bytes.as_ref()));
        let body = Credential::json(&NewTunnel {
            config_src: "local",
            name,
            tunnel_secret: &secret,
        })
        .map_err(|error| CloudflareTunnelError::Request(error.into()))?;
        let request = http
            .post(url)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Bytes::from_owner(body));
        let created: Envelope<Object> = self.call(request).await.map_err(|error| {
            CloudflareTunnelError::request(error,
                "Choose an unused tunnel name and check the token's Cloudflare Tunnel Edit permission for this account.")
        })?;
        let id = Uuid::parse_str(&created.result.id)?;
        TunnelCredentials::local(id, account, &secret)
    }

    /// Deletes the disconnected tunnel with this ID.
    ///
    /// # Errors
    /// Returns the Cloudflare refusal, including a tunnel still in use.
    pub async fn delete_tunnel(
        &self,
        http: &Client,
        account: &str,
        id: Uuid,
    ) -> Result<(), CloudflareTunnelError> {
        let url = format!("{}/{id}", self.tunnels(account)?);
        self.call::<serde_json::Value>(http.delete(url)).await.map_err(|error| {
            CloudflareTunnelError::request(error,
                "Wait for the connector to disconnect and check Cloudflare Tunnel Edit permission. If the tunnel is already deleted, forget it locally.")
        })?;
        Ok(())
    }
}

impl TunnelCredentials {
    /// A connector file containing only the three local tunnel fields.
    fn local(id: Uuid, account: &str, secret: &str) -> Result<Self, CloudflareTunnelError> {
        let mut file = Credential::json(&ConnectorFile {
            account_tag: account,
            tunnel_id: id.to_string(),
            tunnel_secret: secret,
        })
        .map_err(|error| CloudflareTunnelError::Request(error.into()))?;
        Ok(Self {
            id,
            file: std::mem::take(&mut *file).into(),
        })
    }

    /// Checks and normalizes a locally managed tunnel's credentials JSON.
    ///
    /// # Errors
    /// Returns a generic failure without any of the input.
    pub fn import(contents: &str) -> Result<Self, CloudflareTunnelError> {
        /// The connector fields supported by piqueld.
        #[derive(Deserialize)]
        struct Fields {
            #[serde(rename = "AccountTag")]
            account: String,
            #[serde(rename = "TunnelID")]
            id: String,
            #[serde(rename = "TunnelSecret")]
            secret: String,
        }
        let invalid = || CloudflareTunnelError::Credentials;
        let fields: Fields = serde_json::from_str(contents).map_err(|_secret_input| invalid())?;
        let secret = Zeroizing::new(fields.secret);
        let id = Uuid::parse_str(&fields.id).map_err(|_secret_input| invalid())?;
        if !Cloudflare::valid_account(&fields.account)
            || secret.len() > 1024
            || !openssl::base64::decode_block(&secret).is_ok_and(|bytes| bytes.len() >= 32)
        {
            return Err(invalid());
        }
        Self::local(id, &fields.account, &secret)
    }
}
