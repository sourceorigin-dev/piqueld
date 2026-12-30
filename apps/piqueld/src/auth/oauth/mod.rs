//! The OAuth 2.1 authorization server MCP clients sign agents in through:
//! the authorization code flow with PKCE (S256), for public clients
//! registered by Client ID Metadata Documents or by themselves (see
//! [`client`]). Approving a request creates an agent and a single-use code;
//! the code, then each refresh token, exchanges for a short-lived access
//! token and a new refresh token, all bound to the MCP endpoint they were
//! issued for.
mod client;

pub use client::{Client, ClientError, ClientId, Clients, RedirectUri, Registration};

use super::{Auth, AuthError, Bearer, Identity, Secret, now_secs};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use piqueld_core::ApiErrorCode;
use piqueld_core::access::Denied;
use piqueld_core::auth::{
    CredentialKind,
    oauth::{AuthorizationParams, OAuthApproval},
};
use piqueld_store::{AuditRequest, NewAuthorizationCode, NewTokens};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{str::FromStr, sync::Arc};
use zeroize::Zeroizing;

/// The MCP endpoint, the protected resource.
pub(crate) const MCP_PATH: &str = "/api/v1/mcp";
/// Protected resource metadata for the MCP endpoint, where RFC 9728 puts it.
pub(crate) const PROTECTED_RESOURCE_MCP_PATH: &str =
    "/.well-known/oauth-protected-resource/api/v1/mcp";
/// Authorization server metadata, for an issuer without a path.
pub(crate) const AUTHORIZATION_SERVER_PATH: &str = "/.well-known/oauth-authorization-server";
/// The authorization endpoint, which sends the browser to the consent page.
pub(crate) const AUTHORIZE_PATH: &str = "/oauth/authorize";
/// The token endpoint.
pub(crate) const TOKEN_PATH: &str = "/oauth/token";
/// The dynamic client registration endpoint (RFC 7591).
pub(crate) const REGISTER_PATH: &str = "/oauth/register";

/// Returns a Bearer challenge pointing to the MCP resource metadata on `origin`.
pub(crate) fn mcp_challenge(origin: &str) -> String {
    format!("Bearer resource_metadata=\"{origin}{PROTECTED_RESOURCE_MCP_PATH}\"")
}

/// Seconds an authorization code stays redeemable.
const CODE_LIFETIME: i64 = 60;
/// Seconds an access token lasts.
const ACCESS_LIFETIME: i64 = 3600;
/// Longest `state` passed through, in bytes.
const STATE_LIMIT: usize = 1024;

/// Why an OAuth request is refused, by its RFC 6749 error code.
#[derive(Debug, thiserror::Error)]
pub enum OAuthError {
    /// A parameter is missing or invalid.
    #[error("{0}")]
    InvalidRequest(&'static str),
    /// The authorization request's query could not be decoded.
    #[error("the query must contain authorization parameters")]
    Query(#[source] axum::extract::rejection::QueryRejection),
    /// The token request's body isn't a form.
    #[error("the body must be a form of token parameters")]
    Form(#[source] axum::extract::rejection::FormRejection),
    /// The client, or where it sends people back, is refused.
    #[error(transparent)]
    Client(#[from] ClientError),
    /// The code or refresh token is unknown, expired, already used, issued
    /// to another client or resource, or its agent is gone.
    #[error("the authorization code or refresh token is invalid, expired or revoked")]
    InvalidGrant,
    /// A grant type other than `authorization_code` or `refresh_token`.
    #[error("unsupported grant_type {0:?}")]
    UnsupportedGrantType(String),
    /// Creating the agent or storing the tokens failed or was refused.
    #[error(transparent)]
    Auth(#[from] AuthError),
}

impl From<piqueld_store::StoreError> for OAuthError {
    fn from(error: piqueld_store::StoreError) -> Self {
        Self::Auth(error.into())
    }
}

impl OAuthError {
    /// The RFC 6749 `error` code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) | Self::Query(_) | Self::Form(_) | Self::Client(_) => {
                ApiErrorCode::InvalidRequest.as_str()
            }
            Self::InvalidGrant => "invalid_grant",
            Self::UnsupportedGrantType(_) => "unsupported_grant_type",
            Self::Auth(_) => "server_error",
        }
    }
}

/// A PKCE S256 code challenge: the unpadded base64url SHA-256 of the
/// client's code verifier, 43 characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeChallenge(String);

impl CodeChallenge {
    /// Whether `verifier` is the one this challenge was made from.
    fn verified_by(challenge: &str, verifier: &str) -> bool {
        URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) == challenge
    }
}

impl FromStr for CodeChallenge {
    type Err = OAuthError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let decoded = URL_SAFE_NO_PAD.decode(value).ok();
        match decoded {
            Some(digest) if digest.len() == 32 => Ok(Self(value.to_owned())),
            _ => Err(OAuthError::InvalidRequest(
                "code_challenge must be the base64url SHA-256 of the code verifier",
            )),
        }
    }
}

/// A validated authorization request: a code for `client_id`, sent to
/// `redirect_uri`, answering `challenge`, for `resource`.
#[derive(Clone, Debug)]
pub struct AuthorizationRequest {
    /// The client asking.
    pub client_id: ClientId,
    /// Where the browser returns. The client must list this URI.
    pub redirect_uri: RedirectUri,
    /// The PKCE S256 challenge the code's redemption must answer.
    pub challenge: CodeChallenge,
    /// Passed back to the client with the code.
    pub state: Option<String>,
    /// The MCP endpoint's URL the tokens are for.
    pub resource: String,
}

impl AuthorizationRequest {
    /// Validates `params` as a request for one of `resources`, the MCP
    /// endpoint URLs this daemon serves, defaulting to the first.
    ///
    /// # Errors
    /// Returns the first parameter refused.
    pub fn parse(params: &AuthorizationParams, resources: &[String]) -> Result<Self, OAuthError> {
        let client_id = params.client_id.parse::<ClientId>()?;
        let redirect_uri = params.redirect_uri.parse::<RedirectUri>()?;
        if params.response_type != "code" {
            return Err(OAuthError::InvalidRequest("response_type must be code"));
        }
        if params.code_challenge_method != "S256" {
            return Err(OAuthError::InvalidRequest(
                "code_challenge_method must be S256",
            ));
        }
        let challenge = params.code_challenge.parse()?;
        if params
            .state
            .as_ref()
            .is_some_and(|state| state.len() > STATE_LIMIT)
        {
            return Err(OAuthError::InvalidRequest("state is over 1024 bytes"));
        }
        let resource = match &params.resource {
            Some(resource) => resources.iter().find(|served| *served == resource),
            None => resources.first(),
        }
        .ok_or(OAuthError::InvalidRequest(
            "resource must be this daemon's MCP endpoint",
        ))?;
        Ok(Self {
            client_id,
            redirect_uri,
            challenge,
            state: params.state.clone(),
            resource: resource.clone(),
        })
    }

    /// The request's parameters, normalized, with its resource.
    #[must_use]
    pub fn params(&self) -> AuthorizationParams {
        AuthorizationParams {
            response_type: "code".into(),
            client_id: self.client_id.as_str().into(),
            redirect_uri: self.redirect_uri.as_str().into(),
            code_challenge: self.challenge.0.clone(),
            code_challenge_method: "S256".into(),
            state: self.state.clone(),
            resource: Some(self.resource.clone()),
            scope: None,
        }
    }

    /// The request's parameters as a query string, for the consent page.
    #[must_use]
    pub fn query(&self) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.extend_pairs([
            ("response_type", "code"),
            ("client_id", self.client_id.as_str()),
            ("redirect_uri", self.redirect_uri.as_str()),
            ("code_challenge", &self.challenge.0),
            ("code_challenge_method", "S256"),
            ("resource", &self.resource),
        ]);
        if let Some(state) = &self.state {
            query.append_pair("state", state);
        }
        query.finish()
    }

    /// The HTTPS issuer to return in authorization responses for this MCP resource.
    pub(crate) fn response_issuer(resource: &str) -> Option<&str> {
        let origin = resource.strip_suffix(MCP_PATH)?;
        let (scheme, _) = origin.split_once("://")?;
        scheme.eq_ignore_ascii_case("https").then_some(origin)
    }

    /// The callback URL with `pairs` and the request's `state`, if supplied.
    /// For HTTPS resources, it also includes the issuer as `iss`.
    #[must_use]
    pub fn redirect<'a>(&'a self, pairs: &[(&'a str, &'a str)]) -> String {
        let state = self.state.as_deref().map(|state| ("state", state));
        let issuer = Self::response_issuer(&self.resource).map(|origin| ("iss", origin));
        self.redirect_uri
            .with_query(pairs.iter().copied().chain(state).chain(issuer))
    }
}

/// A token request's `grant_type`.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum GrantType {
    /// Redeems an authorization code.
    AuthorizationCode,
    /// Rotates a refresh token.
    RefreshToken,
    /// Any other grant, which piqueld doesn't support.
    #[serde(untagged)]
    Other(String),
}

/// A token request's form fields (RFC 6749 §4.1.3 and §6), before
/// validation.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct TokenForm {
    /// `authorization_code` or `refresh_token`.
    grant_type: Option<GrantType>,
    /// The authorization code.
    code: Option<Zeroizing<String>>,
    /// The redirect URI the code was sent to.
    redirect_uri: Option<String>,
    /// The client's ID.
    client_id: Option<String>,
    /// The PKCE code verifier.
    code_verifier: Option<Zeroizing<String>>,
    /// The refresh token.
    refresh_token: Option<Zeroizing<String>>,
    /// The MCP endpoint's URL, which must be the one the grant is for.
    resource: Option<String>,
}

impl TokenForm {
    /// The field `value`, refused with `missing` when absent or empty.
    fn required<T: AsRef<str>>(value: Option<T>, missing: &'static str) -> Result<T, OAuthError> {
        value
            .filter(|value| !value.as_ref().is_empty())
            .ok_or(OAuthError::InvalidRequest(missing))
    }
}

/// A validated token request.
pub enum TokenRequest {
    /// Redeems an authorization code.
    AuthorizationCode {
        /// The code.
        code: Zeroizing<String>,
        /// The client it was issued to.
        client_id: String,
        /// Where it was sent.
        redirect_uri: String,
        /// The PKCE code verifier.
        verifier: Zeroizing<String>,
        /// The resource it must be for, if the client names one.
        resource: Option<String>,
    },
    /// Rotates a refresh token.
    RefreshToken {
        /// The refresh token.
        token: Zeroizing<String>,
        /// The client it was issued to.
        client_id: String,
        /// The resource it must be for, if the client names one.
        resource: Option<String>,
    },
}

impl TryFrom<TokenForm> for TokenRequest {
    type Error = OAuthError;

    fn try_from(form: TokenForm) -> Result<Self, Self::Error> {
        let client_id = TokenForm::required(form.client_id, "client_id is required")?;
        match form.grant_type {
            None => Err(OAuthError::InvalidRequest("grant_type is required")),
            Some(GrantType::AuthorizationCode) => {
                let verifier =
                    TokenForm::required(form.code_verifier, "code_verifier is required")?;
                let valid = (43..=128).contains(&verifier.len())
                    && verifier
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte));
                if !valid {
                    return Err(OAuthError::InvalidRequest(
                        "code_verifier must be 43 to 128 unreserved characters",
                    ));
                }
                Ok(Self::AuthorizationCode {
                    code: TokenForm::required(form.code, "code is required")?,
                    client_id,
                    redirect_uri: TokenForm::required(
                        form.redirect_uri,
                        "redirect_uri is required",
                    )?,
                    verifier,
                    resource: form.resource,
                })
            }
            Some(GrantType::RefreshToken) => Ok(Self::RefreshToken {
                token: TokenForm::required(form.refresh_token, "refresh_token is required")?,
                client_id,
                resource: form.resource,
            }),
            Some(GrantType::Other(grant)) => Err(OAuthError::UnsupportedGrantType(grant)),
        }
    }
}

/// A successful token response (RFC 6749 §5.1).
#[derive(Serialize)]
pub struct TokenResponse {
    /// The access token, valid on the MCP endpoint for `expires_in` seconds.
    access_token: String,
    /// `Bearer`.
    token_type: &'static str,
    /// Seconds the access token lasts.
    expires_in: i64,
    /// The refresh token, which the next refresh replaces.
    refresh_token: String,
}

/// A new access and refresh token, with their hashes to store.
struct Issued {
    /// The access token.
    access: Secret,
    /// The refresh token.
    refresh: Secret,
    /// The access token's hash.
    access_hash: String,
    /// The refresh token's hash.
    refresh_hash: String,
}

impl Issued {
    /// Generates both tokens.
    fn generate() -> Result<Self, AuthError> {
        let (access, refresh) = (Secret::credential()?, Secret::credential()?);
        Ok(Self {
            access_hash: Auth::hash(access.as_str()),
            refresh_hash: Auth::hash(refresh.as_str()),
            access,
            refresh,
        })
    }

    /// The hashes to store, the access token lasting [`ACCESS_LIFETIME`]
    /// from now.
    fn hashes(&self) -> NewTokens<'_> {
        NewTokens {
            access_hash: &self.access_hash,
            access_expires_at: now_secs() + ACCESS_LIFETIME,
            refresh_hash: &self.refresh_hash,
        }
    }

    /// The response handing both tokens to the client.
    fn response(&self) -> TokenResponse {
        TokenResponse {
            access_token: self.access.as_str().to_owned(),
            token_type: "Bearer",
            expires_in: ACCESS_LIFETIME,
            refresh_token: self.refresh.as_str().to_owned(),
        }
    }
}

impl Auth {
    /// Returns the client of `request` if it lists the redirect URI and
    /// `identity` is an account signed in with full access.
    ///
    /// # Errors
    /// Returns why the caller, the client or its redirect URI is refused.
    pub(crate) async fn oauth_client(
        &self,
        identity: &Identity,
        request: &AuthorizationRequest,
    ) -> Result<Arc<Client>, OAuthError> {
        identity.caller()?;
        if identity.scoped {
            return Err(AuthError::Denied(Denied::Scoped).into());
        }
        let client = self.0.clients.get(&request.client_id).await?;
        client.redirects_to(&request.redirect_uri)?;
        Ok(client)
    }

    /// The longest lifetime, in days, an agent may have now:
    /// `auth.max_agent_days`.
    pub(crate) fn max_agent_days(&self) -> u32 {
        self.0.store.settings().auth.max_agent_days
    }

    /// Approves `request` as `identity`, made through `audit`: creates the
    /// agent `approval` describes for the caller's own account, recorded
    /// with its client, and a single-use code bound to the request, which
    /// expires in [`CODE_LIFETIME`] seconds. Returns the redirect URI with
    /// the code. Like creating any agent, it needs a recent passkey
    /// sign-in, and the agent's grants within the caller's.
    ///
    /// # Errors
    /// Returns why the client, the agent or the caller is refused.
    pub(crate) async fn approve_oauth(
        &self,
        identity: &Identity,
        audit: Option<&AuditRequest>,
        request: &AuthorizationRequest,
        approval: &OAuthApproval,
    ) -> Result<String, OAuthError> {
        self.oauth_client(identity, request).await?;
        let code = Secret::generate()?;
        let code_hash = Self::hash(code.as_str());
        let issued = NewAuthorizationCode {
            code_hash: &code_hash,
            client_id: request.client_id.as_str(),
            redirect_uri: request.redirect_uri.as_str(),
            code_challenge: &request.challenge.0,
            resource: &request.resource,
            expires_at: now_secs() + CODE_LIFETIME,
        };
        let bearer = Bearer {
            kind: CredentialKind::Agent,
            name: &approval.name,
            days: Some(approval.days),
            grants: approval.grants.grants(),
            tailnet: None,
        };
        let author = piqueld_store::Author {
            actor: identity.caller()?,
            request: audit,
        };
        self.create_bearer(author, bearer, Some(&issued)).await?;
        Ok(request.redirect(&[("code", code.as_str())]))
    }

    /// Answers a token request for `issuer_resource` with a new access token
    /// and refresh token. A code must be redeemed for its resource by its
    /// client, with its redirect URI and the verifier of its challenge, within
    /// its lifetime, once. A refresh token must come from its client for its
    /// resource, and stops working once exchanged. Either fails once its agent
    /// is revoked or expired.
    ///
    /// # Errors
    /// Returns [`OAuthError::InvalidGrant`] for any of those, or a storage
    /// failure.
    pub(crate) async fn exchange(
        &self,
        issuer_resource: &str,
        request: TokenRequest,
    ) -> Result<TokenResponse, OAuthError> {
        let issued = Issued::generate()?;
        let store = &self.0.store;
        let exchanged = match &request {
            TokenRequest::AuthorizationCode {
                code,
                client_id,
                redirect_uri,
                verifier,
                resource,
            } => {
                let accept = |stored: &piqueld_store::AuthorizationCode| {
                    stored.client_id == *client_id
                        && stored.redirect_uri == *redirect_uri
                        && resource.as_ref().is_none_or(|r| *r == stored.resource)
                        && CodeChallenge::verified_by(&stored.code_challenge, verifier)
                };
                let hash = Self::hash(code);
                store
                    .redeem_authorization_code(&hash, issuer_resource, accept, &issued.hashes())
                    .await?
            }
            TokenRequest::RefreshToken {
                token,
                client_id,
                resource,
            } => {
                let accept = |stored: &str| resource.as_ref().is_none_or(|r| r == stored);
                let hash = Self::hash(token);
                store
                    .refresh_tokens(&hash, client_id, issuer_resource, accept, &issued.hashes())
                    .await?
            }
        };
        if exchanged {
            Ok(issued.response())
        } else {
            Err(OAuthError::InvalidGrant)
        }
    }

    /// Trusts the client `id`, named `name`, with `redirect_uris`, without
    /// fetching its metadata document, for tests that can't serve one from
    /// a public address.
    ///
    /// # Errors
    /// Returns why the client is invalid.
    #[cfg(any(test, feature = "fake-docker"))]
    pub fn trust_client(
        &self,
        id: &str,
        name: &str,
        redirect_uris: &[&str],
    ) -> Result<(), ClientError> {
        self.0.clients.trust(id, name, redirect_uris)
    }
}
