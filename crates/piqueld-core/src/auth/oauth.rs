//! OAuth for MCP clients, such as claude.ai: the parameters of an
//! authorization request, which the authorization endpoint hands to the
//! dashboard's consent page, and what that page shows and sends.
use crate::access::AgentGrants;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// An OAuth authorization request's parameters (RFC 6749 with PKCE and
/// RFC 8707 resource indicators), as the authorization endpoint received
/// them. The consent page passes them on unchanged; the daemon validates
/// them each time.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct AuthorizationParams {
    /// `code`, the only response type.
    pub response_type: String,
    /// The client's ID: the `https` URL of its client ID metadata document.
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

/// The client asking for access, as its metadata document describes it,
/// shown on the consent page.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OAuthClientView {
    /// The client's ID, the URL of its metadata document.
    pub client_id: String,
    /// Its name, from its metadata document, or its ID's host without one.
    pub client_name: String,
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
