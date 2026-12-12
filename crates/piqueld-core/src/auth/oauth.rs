//! OAuth for MCP clients, such as claude.ai: the parameters of an
//! authorization request, which the authorization endpoint hands to the
//! dashboard's consent page, and what that page shows and sends.
use crate::access::AgentGrants;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use utoipa::ToSchema;

/// A client that registered itself with dynamic client registration
/// (RFC 7591). piqueld keeps no record of it: its client ID is
/// [`Self::PREFIX`] followed by the registration, as unpadded base64url
/// JSON, so anyone can make one, exactly as anyone can register. Only the ID
/// [`Self::new`] gives a registration is read back, so a hand-made one is
/// held to the same rules.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
pub struct ClientRegistration {
    /// The name the client gave itself, unverified.
    #[serde(default)]
    client_name: Option<String>,
    /// Every redirect URI the client may use.
    redirect_uris: Vec<String>,
}

impl ClientRegistration {
    /// What starts the client ID of every registered client.
    pub const PREFIX: &str = "dcr.";
    /// Longest name a client is shown with, in characters.
    pub const NAME_LIMIT: usize = 100;

    /// The registration of a client named `client_name`, trimmed and cut to
    /// [`Self::NAME_LIMIT`] characters, or nameless when that is blank,
    /// with `redirect_uris`.
    #[must_use]
    pub fn new(client_name: Option<&str>, redirect_uris: Vec<String>) -> Self {
        let client_name = client_name
            .map(|name| {
                name.trim()
                    .chars()
                    .take(Self::NAME_LIMIT)
                    .collect::<String>()
            })
            .map(|name| name.trim_end().to_owned())
            .filter(|name| !name.is_empty());
        Self {
            client_name,
            redirect_uris,
        }
    }

    /// The name the client gave itself, if any.
    #[must_use]
    pub fn client_name(&self) -> Option<&str> {
        self.client_name.as_deref()
    }

    /// Every redirect URI the client may use.
    #[must_use]
    pub fn redirect_uris(&self) -> &[String] {
        &self.redirect_uris
    }

    /// The client ID that carries this registration.
    #[must_use]
    pub fn client_id(&self) -> String {
        let mut json = serde_json::Map::new();
        if let Some(name) = &self.client_name {
            json.insert("client_name".into(), name.as_str().into());
        }
        json.insert("redirect_uris".into(), self.redirect_uris.clone().into());
        let json = serde_json::Value::Object(json).to_string();
        format!("{}{}", Self::PREFIX, URL_SAFE_NO_PAD.encode(json))
    }

    /// The registration `client_id` carries, if it is exactly the ID
    /// [`Self::new`] gives one.
    #[must_use]
    pub fn parse(client_id: &str) -> Option<Self> {
        let encoded = client_id.strip_prefix(Self::PREFIX)?;
        let json = URL_SAFE_NO_PAD.decode(encoded).ok()?;
        let read: Self = serde_json::from_slice(&json).ok()?;
        let registration = Self::new(read.client_name.as_deref(), read.redirect_uris);
        (registration.client_id() == client_id).then_some(registration)
    }

    /// The client `client_id`, for people: a registered client's name,
    /// marked as one it gave itself, else the ID.
    #[must_use]
    pub fn describe(client_id: &str) -> Cow<'_, str> {
        match Self::parse(client_id) {
            Some(Self {
                client_name: Some(name),
                ..
            }) => format!("{name} (registered itself)").into(),
            Some(_) => "an app that registered itself".into(),
            None => client_id.into(),
        }
    }
}

/// An OAuth authorization request's parameters (RFC 6749 with PKCE and
/// RFC 8707 resource indicators), as the authorization endpoint received
/// them. The consent page passes them on unchanged; the daemon validates
/// them each time.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct AuthorizationParams {
    /// `code`, the only response type.
    pub response_type: String,
    /// The client's ID: the `https` URL of its client ID metadata document,
    /// or the ID registration gave it (see [`ClientRegistration`]).
    pub client_id: String,
    /// Where the browser goes back to with the code.
    pub redirect_uri: String,
    /// The PKCE code challenge: base64url SHA-256 of the client's verifier.
    pub code_challenge: String,
    /// `S256`, the only PKCE method.
    pub code_challenge_method: String,
    /// Opaque value the client gets back with the code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// The MCP endpoint's URL the tokens are for; the authorization
    /// endpoint's own when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// Requested scopes, which piqueld ignores: the consent page chooses the
    /// agent's access.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

/// The client asking for access, as its metadata document or registration
/// describes it, shown on the consent page.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OAuthClientView {
    /// The client's ID: the URL of its metadata document, or the ID
    /// registration gave it.
    pub client_id: String,
    /// Its name, from its metadata document or registration, or else the
    /// host of its ID or of its first redirect URI.
    pub client_name: String,
    /// Whether the client registered itself (RFC 7591), so its name is
    /// whatever it chose, unlike a metadata document's, which its ID's host
    /// serves.
    pub registered: bool,
    /// Where approving or denying sends the browser back.
    pub redirect_uri: String,
    /// The redirect URI's host and port, if any, such as `claude.ai`.
    pub redirect_host: String,
    /// The MCP endpoint the agent's tokens are for.
    pub resource: String,
    /// Where denying sends the browser: the redirect URI with
    /// `error=access_denied`.
    pub deny_url: String,
    /// The longest lifetime the agent may have, in days:
    /// `auth.max_agent_days`.
    pub max_days: u32,
}

/// Approves an authorization request: creates an agent for the signed-in
/// account and an authorization code for the client.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OAuthApproval {
    /// The request being approved, as the consent page received it.
    pub request: AuthorizationParams,
    /// The agent's name.
    pub name: String,
    /// The agent's lifetime in days, at most `auth.max_agent_days`.
    pub days: u32,
    /// What the agent may do: only permissions agents may hold, within the
    /// account's own access.
    pub grants: AgentGrants,
}

/// Where to send the browser after an approval: the client's redirect URI
/// with the authorization code.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OAuthApproved {
    /// The redirect URI with `code` and `state`.
    pub redirect_url: String,
}
