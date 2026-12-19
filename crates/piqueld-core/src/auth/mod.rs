//! Authentication contracts shared by the daemon, browser, and CLI.
use crate::access::{AgentGrants, Grants};
use crate::names::{compared_as_string, string_enum};
use serde::{Deserialize, Serialize};
use std::fmt;
use utoipa::ToSchema;

pub mod oauth;

/// Maximum length of an API token or agent name in UTF-8 bytes.
pub const MAX_BEARER_NAME_BYTES: usize = 200;

/// Whether `host` is `localhost` or a subdomain of it, such as a development
/// instance's `<instance>.localhost`. Browsers resolve these names to loopback
/// and treat them as secure contexts even over HTTP.
#[must_use]
pub fn is_localhost(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost")
}

/// Stands in for a secret in `Debug` output.
pub(crate) struct Redacted;

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// Implements `Debug` for a type carrying secrets, printing its `secret`
/// fields as `<redacted>` so they never reach logs or panic messages. Every
/// field must be listed, either `shown` or `secret`:
///
/// ```text
/// redacted_debug!(OperatorLink { expires_at } secret { url });
/// ```
macro_rules! redacted_debug {
    ($type:ident { $($shown:ident),* } secret { $($secret:ident),+ }) => {
        impl std::fmt::Debug for $type {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let Self { $($shown,)* $($secret: _,)+ } = self;
                f.debug_struct(stringify!($type))
                    $(.field(stringify!($shown), $shown))*
                    $(.field(stringify!($secret), &$crate::auth::Redacted))+
                    .finish()
            }
        }
    };
}

pub(crate) use redacted_debug;

redacted_debug!(SetupLink { access } secret { url });
redacted_debug!(OperatorLink { expires_at } secret { url });
redacted_debug!(OperatorSignIn {} secret { secret });
redacted_debug!(RegistrationStart { user_id, username, display_name, passkey_name } secret { invitation });
redacted_debug!(Managed {} secret { token, invitation_url });
redacted_debug!(DeviceStart { user_code, verification_uri, verification_uri_complete, expires_in, interval, requester, grants, confirms, client } secret { device_code });
redacted_debug!(DevicePoll {} secret { device_code });
redacted_debug!(DeviceToken { status, user } secret { token });

/// Public account information.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct User {
    /// Immutable `WebAuthn` user handle.
    pub id: String,
    /// Unique, editable account name.
    pub username: String,
    /// Optional human-readable name (empty when unset).
    pub display_name: String,
}

/// The host operator: root or the daemon's own Unix user, identified by the
/// kernel over the daemon's Unix socket. It already controls the daemon's
/// database and keys, so piqueld lets it act as an administrator without an
/// account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HostOperator {
    /// Unix user ID: 0 for root, otherwise the daemon's own user.
    pub uid: u32,
}

impl fmt::Display for HostOperator {
    /// `host operator (uid 1000)`
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "host operator (uid {})", self.uid)
    }
}

/// Who a request acts as, serialized as a `user` or an `operator` field.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Principal {
    /// A piqueld account.
    User(User),
    /// The host operator, which is not an account.
    Operator(HostOperator),
}

impl Principal {
    /// The account, unless this is the host operator.
    #[must_use]
    pub const fn user(&self) -> Option<&User> {
        match self {
            Self::User(user) => Some(user),
            Self::Operator(_) => None,
        }
    }
    /// Name to show for who is signed in: the display name, else the
    /// username, or `Host operator`.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::User(user) if user.display_name.is_empty() => &user.username,
            Self::User(user) => &user.display_name,
            Self::Operator(_) => "Host operator",
        }
    }
}

/// Who is signed in and what the current credential may do.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Session {
    /// Signed-in account (`user`), or the host operator (`operator`).
    #[serde(flatten)]
    pub principal: Principal,
    /// Effective grants of the credential used for this request.
    pub grants: Grants,
    /// Whether the credential is limited to its own grants, like an API
    /// token; such credentials cannot create credentials.
    pub scoped: bool,
}

/// An account and its grants.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Account {
    /// Account information.
    pub user: User,
    /// What the account may do.
    pub grants: Grants,
}

/// Public initialization state and canonical browser origin.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AuthStatus {
    /// Whether the first account has been created.
    pub initialized: bool,
    /// Canonical website origin.
    pub public_url: String,
}

/// First-account setup link, served only over the daemon's Unix socket.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct SetupLink {
    /// Dashboard URL carrying the single-use setup secret.
    pub url: String,
    /// How a browser reaches `url`. Older daemons don't say, which reads as
    /// [`SetupLinkAccess::Origin`].
    #[serde(default)]
    pub access: SetupLinkAccess,
}

/// How a browser reaches the dashboard's origin, and so a [`SetupLink`].
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SetupLinkAccess {
    /// piqueld's loopback HTTP listener serves it on `port`. Open it on the
    /// daemon's host, or forward the port over SSH from another computer.
    Localhost {
        /// The listener's port, `server.port`.
        port: u16,
    },
    /// Its origin serves it: piqueld's tailnet node or private gateway, or
    /// whatever serves an `auth.public_url` the configuration file sets,
    /// which piqueld doesn't check.
    #[default]
    Origin,
    /// Nothing serves it: it is on localhost, and `server.listen_mode` is
    /// `off`.
    ListenerOff,
    /// The address chosen during setup, which piqueld's tailnet node or
    /// private gateway doesn't serve yet. `piquelctl setup --localhost` moves
    /// the dashboard back to the loopback listener.
    Pending {
        /// The loopback listener's port, `server.port`; none while
        /// `server.listen_mode` is `off`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        listener: Option<u16>,
    },
}

/// One-time link issued only over the daemon's Unix socket to the host
/// operator: an admin recovery link or a host operator sign-in link.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct OperatorLink {
    /// Dashboard URL carrying the link's secret.
    pub url: String,
    /// Unix seconds after which the link no longer works.
    pub expires_at: i64,
}

/// Redeems a host operator sign-in link.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct OperatorSignIn {
    /// Secret from the link's `#operator=` fragment.
    pub secret: String,
}

/// Passkey registration: a new account redeeming an invitation or setup
/// secret, an existing account redeeming an enrollment link, or a signed-in
/// account adding a passkey to itself.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct RegistrationStart {
    /// Invitation, enrollment, or initial setup secret; absent when a signed-in
    /// account adds a passkey to itself.
    pub invitation: Option<String>,
    /// The signed-in caller's own account, when adding a passkey to itself;
    /// a request with both this and `invitation` is rejected.
    pub user_id: Option<String>,
    /// New account name; ignored for enrollment.
    pub username: String,
    /// New account display name; ignored for enrollment.
    pub display_name: String,
    /// Human-readable passkey label.
    pub passkey_name: String,
}

/// Server-generated, browser-bound `WebAuthn` challenge.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Ceremony {
    /// Single-use ceremony identifier.
    pub id: String,
    /// `WebAuthn` creation/request options, including `publicKey`.
    pub options: serde_json::Value,
}

/// Browser's signed response to a pending ceremony.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct CeremonyFinish {
    /// Pending ceremony identifier.
    pub id: String,
    /// Serialized `WebAuthn` credential response.
    pub credential: serde_json::Value,
}

/// Named enrolled authenticator, excluding its internal credential data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PasskeyView {
    /// Credential identifier.
    pub id: String,
    /// Account identifier.
    pub user_id: String,
    /// Editable label.
    pub name: String,
}

string_enum! {
    /// Credential classes. Only browser sessions have an idle timeout.
    /// [`CredentialView::kind`] and [`AuditEvent::credential_kind`](crate::audit::AuditEvent::credential_kind)
    /// keep it a `String`, so a client still reads a kind a newer daemon adds.
    pub enum CredentialKind {
        /// Dashboard session cookie.
        Browser => "browser",
        /// Session approved for the command-line client.
        Cli => "cli",
        /// Named API token.
        Token => "token",
        /// Token an AI agent acts with, limited to [`AgentGrants`] and
        /// always expiring.
        Agent => "agent",
    }
}
compared_as_string!(CredentialKind);

impl CredentialKind {
    /// Whether its holder can confirm with a passkey, which sensitive
    /// actions need: browser sessions and CLI logins can, API tokens and
    /// agents never.
    #[must_use]
    pub const fn confirms_with_passkey(self) -> bool {
        match self {
            Self::Browser | Self::Cli => true,
            Self::Token | Self::Agent => false,
        }
    }
}

/// Revocable browser session, CLI session, or automation token metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CredentialView {
    /// Grants this credential is limited to, within its account's current
    /// access; absent when it acts with the account's full access.
    pub grants: Option<Grants>,
    /// Revocation identifier, never a bearer secret.
    pub id: String,
    /// Account identifier.
    pub user_id: String,
    /// `browser`, `cli`, `token`, or `agent`.
    pub kind: String,
    /// Human-readable label.
    pub name: String,
    /// Last use, as Unix seconds.
    pub last_used_at: i64,
    /// Absolute expiry, as Unix seconds; absent for non-expiring tokens.
    pub expires_at: Option<i64>,
    /// Tailnet user or tag this token is bound to, if any.
    pub tailnet: Option<crate::tailnet::TailnetBinding>,
    /// Whether this agent is paused, refusing every request until resumed;
    /// always false for other kinds.
    #[serde(default)]
    pub paused: bool,
    /// Name of the MCP client an agent last connected with, e.g.
    /// `claude-code`; absent until it connects, and for other credentials.
    #[serde(default)]
    pub client_name: Option<String>,
    /// Version of that MCP client.
    #[serde(default)]
    pub client_version: Option<String>,
    /// The OAuth client an agent was issued to, by its client ID, an
    /// `https` URL such as `https://claude.ai/oauth/mcp-oauth-client-metadata`,
    /// or one registration gave it, which
    /// [`oauth::ClientRegistration::describe`] names for people; absent for
    /// agents created otherwise, and for other credentials.
    #[serde(default)]
    pub oauth_client: Option<String>,
    /// Last successful OAuth token refresh in Unix seconds, if recorded.
    #[serde(default)]
    pub last_refreshed_at: Option<i64>,
}

impl CredentialView {
    /// The last MCP client's self-reported name and optional version, or
    /// `None` if it supplied no nonblank name.
    #[must_use]
    pub fn mcp_client_label(&self) -> Option<String> {
        let name = self.client_name.as_deref()?.trim();
        if name.is_empty() {
            return None;
        }
        Some(match self.client_version.as_deref().map(str::trim) {
            None | Some("") => name.to_owned(),
            Some(version) => format!("{name} {version}"),
        })
    }
}

/// A live host operator browser session, opened with a sign-in link.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OperatorSessionView {
    /// Revocation identifier, like a credential's.
    pub id: String,
    /// The Unix user that issued the sign-in link.
    pub operator: HostOperator,
    /// Absolute expiry, as Unix seconds.
    pub expires_at: i64,
}

/// Pending invitation metadata. Its secret is returned only at creation.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct InvitationView {
    /// Revocation identifier.
    pub id: String,
    /// Issuing account.
    pub issuer_id: String,
    /// Existing account an enrollment link adds a passkey to; absent for
    /// invitations that create an account.
    pub user_id: Option<String>,
    /// Expiry as Unix seconds.
    pub expires_at: i64,
    /// Grants the created account receives; empty for enrollment links.
    pub grants: Grants,
}

/// Account management directory. Callers with `accounts:manage` see every
/// account and invitation; everyone else sees only their own account, and a
/// scoped credential only itself, its account carrying its own grants.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Directory {
    /// Accounts with their grants.
    pub users: Vec<Account>,
    /// Enrolled passkeys.
    pub passkeys: Vec<PasskeyView>,
    /// Sessions and tokens, without secrets.
    pub credentials: Vec<CredentialView>,
    /// Unexpired invitations.
    pub invitations: Vec<InvitationView>,
    /// Live host operator browser sessions; empty without `accounts:manage`.
    #[serde(default)]
    pub operator_sessions: Vec<OperatorSessionView>,
}

/// Account management commands.
///
/// Every account may manage itself: its profile, passkeys, sessions, and tokens.
/// Changing another account requires `accounts:manage` and that the caller
/// holds every grant of that account; grants can only be handed out by
/// someone who holds them. Passkeys are only added by their owner, so others
/// receive an enrollment link instead.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Manage {
    /// Edit an account's profile.
    UpdateUser {
        /// Target account.
        user_id: String,
        /// Unique name.
        username: String,
        /// Display name.
        display_name: String,
    },
    /// Delete an account, unless no administrator with a passkey would remain.
    DeleteUser {
        /// Target account.
        user_id: String,
        /// Also revoke every credential, link and passkey issued through its
        /// credentials and passkeys, in any account, even through credentials
        /// that have since ended.
        /// Absent means `true`.
        #[serde(default = "Manage::cascade")]
        #[schema(default = true)]
        cascade: bool,
    },
    /// Remove an authenticator.
    RemovePasskey {
        /// Passkey identifier.
        id: String,
        /// Also revoke the sessions it signed in and every credential, link and
        /// passkey issued through them, in any account, even through
        /// credentials that have since ended.
        /// Absent means `true`.
        #[serde(default = "Manage::cascade")]
        #[schema(default = true)]
        cascade: bool,
    },
    /// Rename an authenticator.
    RenamePasskey {
        /// Passkey identifier.
        id: String,
        /// New label.
        name: String,
    },
    /// Revoke a session, API token, or host operator session.
    RevokeCredential {
        /// Credential identifier.
        id: String,
        /// Also revoke every credential, link and passkey issued through it,
        /// in any account, even through credentials that have since ended.
        /// Absent means `true`.
        #[serde(default = "Manage::cascade")]
        #[schema(default = true)]
        cascade: bool,
    },
    /// Revoke all sessions and tokens belonging to an account.
    RevokeAll {
        /// Target account.
        user_id: String,
        /// Also revoke every credential, link and passkey issued through
        /// them, in any account, even through credentials that have since
        /// ended.
        /// Absent means `true`.
        #[serde(default = "Manage::cascade")]
        #[schema(default = true)]
        cascade: bool,
    },
    /// Replace an account's grants.
    SetGrants {
        /// Target account.
        user_id: String,
        /// Complete new grant list.
        grants: Grants,
    },
    /// Create a transferable invitation, valid for 24 hours, whose account
    /// receives `grants`.
    CreateInvitation {
        /// Grants for the created account.
        grants: Grants,
    },
    /// Create a single-use link, valid for 24 hours, that adds a passkey to an
    /// existing account.
    CreateEnrollment {
        /// Target account.
        user_id: String,
    },
    /// Revoke a pending invitation.
    RevokeInvitation {
        /// Invitation identifier.
        id: String,
    },
    /// Create an automation token for the caller's own account; callers supply
    /// 90 days for the default. The token acts with `grants`, limited by the
    /// account's current access, and cannot create credentials itself.
    CreateToken {
        /// Grants the token is limited to; the caller must hold them.
        grants: Grants,
        /// Token label.
        name: String,
        /// Lifetime in days; absent means no expiry.
        days: Option<u32>,
        /// Tailnet user or tag the token is bound to; absent accepts it
        /// from anywhere.
        #[serde(default)]
        tailnet: Option<crate::tailnet::TailnetBinding>,
    },
    /// Create an agent for the caller's own account: a token an AI agent
    /// acts with, limited to `grants` within the account's current access.
    /// It cannot create credentials, and it always expires.
    CreateAgent {
        /// Grants the agent is limited to; the caller must hold them.
        grants: AgentGrants,
        /// Agent label.
        name: String,
        /// Lifetime in days, at most the installation's `auth.max_agent_days`.
        days: u32,
        /// Tailnet user or tag the agent is bound to; absent accepts it
        /// from anywhere.
        #[serde(default)]
        tailnet: Option<crate::tailnet::TailnetBinding>,
    },
    /// Pause an agent: every request it makes is refused with 401
    /// `agent_paused`, and its open streams end, until it is resumed.
    /// Whoever may revoke it may pause it, except a scoped credential.
    PauseAgent {
        /// Agent credential identifier.
        id: String,
    },
    /// Resume a paused agent, under the same rules as pausing it.
    ResumeAgent {
        /// Agent credential identifier.
        id: String,
    },
    /// Replace an agent's grants, under the same rules as pausing it. The
    /// caller must hold the new grants, and granting anything the agent did
    /// not hold needs a recent passkey sign-in.
    SetAgentGrants {
        /// Agent credential identifier.
        id: String,
        /// Complete new grant list.
        grants: AgentGrants,
    },
}

impl Manage {
    /// Revocations cascade unless asked not to.
    const fn cascade() -> bool {
        true
    }

    /// How [`Self::describe`] marks a revocation that doesn't cascade.
    const fn alone(cascade: bool) -> &'static str {
        if cascade { "" } else { " (no cascade)" }
    }

    /// What the action changes, as the audit trail records it: its name, the
    /// account, passkey, credential, or invitation it targets, and the name
    /// or grants it sets, e.g. `revoke_credential "0190…"`,
    /// `revoke_credential "0190…" (no cascade)` or
    /// `set_grants "0190…" (apps:read, logs:read)`. Values the caller sent
    /// are quoted and escaped, as they are recorded before validation, even
    /// for refused requests.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::UpdateUser {
                user_id, username, ..
            } => format!("update_user {user_id:?} {username:?}"),
            Self::DeleteUser { user_id, cascade } => {
                format!("delete_user {user_id:?}{}", Self::alone(*cascade))
            }
            Self::RemovePasskey { id, cascade } => {
                format!("remove_passkey {id:?}{}", Self::alone(*cascade))
            }
            Self::RenamePasskey { id, name } => format!("rename_passkey {id:?} {name:?}"),
            Self::RevokeCredential { id, cascade } => {
                format!("revoke_credential {id:?}{}", Self::alone(*cascade))
            }
            Self::RevokeAll { user_id, cascade } => {
                format!("revoke_all {user_id:?}{}", Self::alone(*cascade))
            }
            Self::SetGrants { user_id, grants } => format!("set_grants {user_id:?} ({grants})"),
            Self::CreateInvitation { grants } => format!("create_invitation ({grants})"),
            Self::CreateEnrollment { user_id } => format!("create_enrollment {user_id:?}"),
            Self::RevokeInvitation { id } => format!("revoke_invitation {id:?}"),
            Self::CreateToken { grants, name, .. } => {
                format!("create_token {name:?} ({grants})")
            }
            Self::CreateAgent { grants, name, .. } => {
                format!("create_agent {name:?} ({grants})")
            }
            Self::PauseAgent { id } => format!("pause_agent {id:?}"),
            Self::ResumeAgent { id } => format!("resume_agent {id:?}"),
            Self::SetAgentGrants { id, grants } => format!("set_agent_grants {id:?} ({grants})"),
        }
    }
}

/// Management result. Secrets are disclosed only once.
#[derive(Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct Managed {
    /// Newly created API token or agent token.
    pub token: Option<String>,
    /// Newly created invitation or enrollment link.
    pub invitation_url: Option<String>,
}

string_enum! {
    #[serde]
    /// Which client a device request signs in or confirms, named on the
    /// approval page and in the audit trail.
    pub enum DeviceClient {
        /// `piquelctl` in a terminal.
        Cli => "cli",
        /// The piqueld mobile app. Once approved or denied, the dashboard
        /// opens [`DeviceClient::MOBILE_RETURN_URI`] to bring the app back.
        Mobile => "mobile",
    }
}

impl Default for DeviceClient {
    /// Clients older than this field are `piquelctl`.
    fn default() -> Self {
        Self::Cli
    }
}

impl DeviceClient {
    /// The fixed address the dashboard opens after approving or denying a
    /// mobile request. It only wakes the app, which still polls the daemon
    /// with its secret device code: it never carries a token, a code or the
    /// outcome, and no request can choose another.
    pub const MOBILE_RETURN_URI: &str = "piqueld-mobile://auth/return";

    /// Where the dashboard sends the browser once the request is approved
    /// or denied; `None` to stay on the page.
    #[must_use]
    pub const fn return_uri(self) -> Option<&'static str> {
        match self {
            Self::Cli => None,
            Self::Mobile => Some(Self::MOBILE_RETURN_URI),
        }
    }

    /// Name of the session an approved request issues, as the session list
    /// shows it: `piquelctl` or `piqueld-mobile`.
    #[must_use]
    pub const fn session_name(self) -> &'static str {
        match self {
            Self::Cli => "piquelctl",
            Self::Mobile => "piqueld-mobile",
        }
    }
}

/// Optional limits for a device login.
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct DeviceStartRequest {
    /// Grants the issued session is limited to; absent for the approving
    /// account's full access.
    #[serde(default)]
    pub grants: Option<Grants>,
    /// The client signing in; absent for `cli`. A `mobile` request issues a
    /// session named `piqueld-mobile`, and its approval page returns to the
    /// app through `piqueld-mobile://auth/return` once approved or denied.
    #[serde(default)]
    pub client: DeviceClient,
}

/// Device login challenge for an interactive client.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct DeviceStart {
    /// Secret used only by the initiating client to poll or cancel.
    pub device_code: String,
    /// Human-readable code explicitly confirmed in the browser.
    pub user_code: String,
    /// Canonical browser login page.
    pub verification_uri: String,
    /// Login page with `user_code` already filled in, so the user only has to
    /// open it. Daemons older than this field omit it.
    #[serde(default)]
    pub verification_uri_complete: Option<String>,
    /// Lifetime in seconds.
    pub expires_in: u32,
    /// Minimum polling interval, in seconds.
    pub interval: u32,
    /// Network address the daemon observed for this request, shown again on
    /// the approval page. Absent for requests made over the Unix socket.
    pub requester: Option<String>,
    /// Grants the session will be limited to, as requested. Daemons older
    /// than limited logins omit it, so clients can tell they ignored a limit.
    #[serde(default)]
    pub grants: Option<Grants>,
    /// For a request confirming an existing CLI login, the login and the
    /// action, as the approval page names them.
    #[serde(default)]
    pub confirms: Option<DeviceConfirmation>,
    /// The client the request is for, as requested. Daemons older than
    /// mobile requests omit it, so a mobile client can tell it would be
    /// approved as `piquelctl`, without returning to the app.
    #[serde(default)]
    pub client: Option<DeviceClient>,
}

/// An action that needs a recent passkey sign-in, which a CLI login
/// confirms through the dashboard before retrying it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SensitiveAction {
    /// Creating an API token.
    CreateToken,
    /// Creating an agent.
    CreateAgent,
    /// Giving an agent grants it did not hold.
    SetAgentGrants,
    /// Creating an invitation link.
    CreateInvitation,
    /// Creating an enrollment link.
    CreateEnrollment,
    /// Giving an account `admin`, `accounts:manage`, `system:operate` or
    /// `settings:manage`.
    SetGrants,
    /// Recovering a lost secret key, discarding stored values.
    RecoverSecretKey,
    /// Moving the dashboard to another address.
    MoveDashboard,
}

impl SensitiveAction {
    /// What the action does, as the approval page names it, e.g. `create an
    /// API token`.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::CreateToken => "create an API token",
            Self::CreateAgent => "create an agent",
            Self::SetAgentGrants => "widen an agent's access",
            Self::CreateInvitation => "create an invitation link",
            Self::CreateEnrollment => "create an enrollment link",
            Self::SetGrants => "change an account's grants",
            Self::RecoverSecretKey => "recover the secret key, discarding stored secret values",
            Self::MoveDashboard => "move the dashboard to another address",
        }
    }
}

/// Asks to confirm the calling CLI login with a passkey before `action`.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct DeviceConfirmRequest {
    /// The action the CLI retries once the login is confirmed.
    pub action: SensitiveAction,
    /// The client confirming its login; absent for `cli`.
    #[serde(default)]
    pub client: DeviceClient,
}

/// What a device request confirms, instead of signing in a new CLI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DeviceConfirmation {
    /// The action the CLI is about to retry.
    pub action: SensitiveAction,
    /// ID of the existing CLI login to confirm.
    pub login: String,
}

/// Polling or cancelling request of the initiating client.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct DevicePoll {
    /// Secret from device initiation.
    pub device_code: String,
}

/// Browser decision on the code shown by the initiating client.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct DeviceApprove {
    /// Code entered by the user.
    pub user_code: String,
}

/// Pending device login shown to the approver before they confirm it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct DeviceRequest {
    /// Code entered by the user.
    pub user_code: String,
    /// Network address the daemon observed when the login started. Absent for
    /// requests made over the Unix socket.
    pub requester: Option<String>,
    /// Seconds since the login started.
    pub age: u32,
    /// Seconds until the request expires.
    pub expires_in: u32,
    /// Grants the session is limited to; absent for the approver's full access.
    pub grants: Option<Grants>,
    /// Set when the request confirms an existing CLI login of the approver's
    /// account for an action, rather than signing in a new one.
    #[serde(default)]
    pub confirms: Option<DeviceConfirmation>,
    /// The client that started the request.
    #[serde(default)]
    pub client: DeviceClient,
}

string_enum! {
    /// Where a device login stands, as a poll reports it in
    /// [`DeviceToken::status`]. A status's string never changes, but new ones
    /// may be added, so that field stays a `String`: compare it with
    /// [`DeviceLoginStatus::parse`] or `==`.
    pub enum DeviceLoginStatus {
        /// Not approved yet: poll again after the interval.
        AuthorizationPending => "authorization_pending",
        /// Polled sooner than five seconds after the last poll: wait five
        /// seconds longer between polls.
        SlowDown => "slow_down",
        /// Approved: the response carries the issued token, exactly once,
        /// unless the login confirmed an existing one.
        Complete => "complete",
        /// Denied on the approval page: start again. Answered once, then the
        /// code is unknown (401).
        Denied => "denied",
    }
}

compared_as_string!(DeviceLoginStatus);

/// Poll result; the token is returned exactly once after explicit approval.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct DeviceToken {
    /// `authorization_pending`, `slow_down`, `complete` or `denied`.
    pub status: String,
    /// Issued CLI credential; absent when the request confirmed an existing
    /// login instead.
    pub token: Option<String>,
    /// Account associated with the credential.
    pub user: Option<User>,
}

#[cfg(test)]
mod tests;
