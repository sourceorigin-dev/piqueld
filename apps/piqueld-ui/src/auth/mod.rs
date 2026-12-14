//! Sign-in routing, grant selection, and form parsing behind the dashboard's
//! authentication and account pages, independent of the browser.
use crate::form;
use piqueld_client::{
    ApplicationId,
    access::{AgentGrants, Grants, Permission, Scope},
    auth::{CredentialView, DeviceRequest, Manage, Session},
    setup::SetupStatus,
    system::{BackendState, SettingSource},
    tailnet::TailnetBinding,
};
use std::{collections::BTreeSet, num::NonZeroU32};

/// A secret link being redeemed on the sign-in page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Invite {
    /// `#invite=`: creates an account, or the first one during setup.
    Account(String),
    /// `#enroll=`: adds a passkey to an existing account.
    Enrollment(String),
    /// `#operator=`: signs the browser in as the host operator.
    Operator(String),
}

impl Invite {
    /// Reads the secret of an invitation, enrollment, or host operator sign-in
    /// link from its URL fragment (`#invite=…`).
    #[must_use]
    pub fn parse(fragment: &str) -> Option<Self> {
        if let Some(secret) = fragment.strip_prefix("#invite=") {
            Some(Self::Account(secret.to_owned()))
        } else if let Some(secret) = fragment.strip_prefix("#operator=") {
            Some(Self::Operator(secret.to_owned()))
        } else {
            Some(Self::Enrollment(
                fragment.strip_prefix("#enroll=")?.to_owned(),
            ))
        }
    }
}

/// What the `/dashboard/auth` page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInPage {
    /// Redeem a secret link, whoever is signed in.
    Redeem(Invite),
    /// First-run instructions, before any account exists.
    Setup,
    /// Passkey sign-in.
    SignIn,
    /// The CLI approval page while the host operator is signed in: CLI logins
    /// sign the CLI in as an account, so the operator cannot approve them.
    OperatorCannotApprove,
    /// CLI approval by `who`, reviewing `code` straight away unless empty.
    DeviceApproval {
        /// Name of the signed-in account.
        who: String,
        /// Code from the CLI's link, or empty to enter one.
        code: String,
    },
    /// Signed in as `who`, with a link to the dashboard.
    SignedIn {
        /// Name of the signed-in principal.
        who: String,
    },
}

impl SignInPage {
    /// Chooses the page from the link being redeemed, whether the first
    /// account exists, the current session, and the URL fragment, which marks
    /// the CLI approval page with `#device` or `#device=CODE`. The approval
    /// code stays in the fragment, so it survives the reload after sign-in.
    #[must_use]
    pub fn new(
        invitation: Option<Invite>,
        initialized: bool,
        session: Option<&Session>,
        fragment: &str,
    ) -> Self {
        let device = fragment
            .strip_prefix("#device")
            .and_then(|rest| match rest {
                "" => Some(String::new()),
                code => code.strip_prefix('=').map(str::to_owned),
            });
        match (invitation, session) {
            (Some(invite), _) => Self::Redeem(invite),
            (None, _) if !initialized => Self::Setup,
            (None, None) => Self::SignIn,
            (None, Some(session)) => {
                let who = session.principal.name().to_owned();
                match device {
                    Some(_) if session.principal.user().is_none() => Self::OperatorCannotApprove,
                    Some(code) => Self::DeviceApproval { who, code },
                    None => Self::SignedIn { who },
                }
            }
        }
    }
}

/// Labels for a pending CLI login on its approval page.
pub trait DeviceRequestLabels {
    /// Where the request originated, e.g. `network address 192.0.2.1`.
    fn requester_label(&self) -> String;
    /// Coarse age, e.g. `less than a minute ago` or `2 minutes ago`.
    fn age_label(&self) -> String;
}

impl DeviceRequestLabels for DeviceRequest {
    fn requester_label(&self) -> String {
        self.requester.as_deref().map_or_else(
            || "the daemon's local Unix socket".into(),
            |address| format!("network address {address}"),
        )
    }

    fn age_label(&self) -> String {
        match self.age / 60 {
            0 => "less than a minute ago".into(),
            1 => "1 minute ago".into(),
            minutes => format!("{minutes} minutes ago"),
        }
    }
}

/// The grant editor's selection: permissions, and one scope (every
/// application, or chosen ones) shared by all application permissions.
/// Installation-wide permissions always apply everywhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantSelection {
    /// Selected permissions.
    pub permissions: BTreeSet<Permission>,
    /// Whether application permissions apply to every application.
    pub everywhere: bool,
    /// Applications they apply to otherwise.
    pub applications: BTreeSet<ApplicationId>,
    /// Whether the grants it was read from limit application permissions to
    /// different applications, which one scope cannot show: changing the
    /// selection replaces them with it.
    pub mixed: bool,
}

impl From<&Grants> for GrantSelection {
    fn from(grants: &Grants) -> Self {
        let list = grants.to_list();
        let scopes: BTreeSet<_> = list
            .iter()
            .filter(|grant| grant.permission.scopable())
            .map(|grant| grant.applications.clone())
            .collect();
        Self {
            permissions: list.iter().map(|grant| grant.permission).collect(),
            everywhere: scopes.iter().all(Option::is_none),
            applications: scopes.iter().flatten().flatten().cloned().collect(),
            mixed: scopes.len() > 1,
        }
    }
}

impl GrantSelection {
    /// The selected grants: application permissions on the selected scope,
    /// installation-wide ones everywhere.
    #[must_use]
    pub fn grants(&self) -> Grants {
        let scope = if self.everywhere {
            Scope::All
        } else {
            Scope::Only(self.applications.clone())
        };
        let mut grants = Grants::default();
        for permission in &self.permissions {
            grants.grant_within(*permission, &scope);
        }
        grants
    }
}

/// The new API token form, as typed.
#[derive(Clone, Debug, Default)]
pub struct TokenForm {
    /// Token name.
    pub name: String,
    /// Lifetime in days; blank never expires.
    pub days: String,
    /// Tailnet login or tag the token is bound to; blank for none.
    pub tailnet: String,
}

impl TokenForm {
    /// The command creating an API token with `grants`.
    ///
    /// # Errors
    ///
    /// Describes the first invalid field: the lifetime, then the tailnet
    /// binding.
    pub fn command(self, grants: Grants) -> Result<Manage, &'static str> {
        Ok(Manage::CreateToken {
            days: self.days("Enter a positive number of days, or leave blank")?,
            tailnet: self.tailnet()?,
            grants,
            name: self.name,
        })
    }

    /// The command creating an agent with `grants`. Unlike a token's, an
    /// agent's lifetime is required.
    ///
    /// # Errors
    ///
    /// Describes the first invalid field: the lifetime, then the tailnet
    /// binding, then a permission agents never hold.
    pub fn agent_command(self, grants: Grants) -> Result<Manage, String> {
        const DAYS: &str = "Enter a positive number of days";
        Ok(Manage::CreateAgent {
            days: self.days(DAYS)?.ok_or(DAYS)?,
            tailnet: self.tailnet()?,
            grants: AgentGrants::try_from(grants).map_err(|error| error.to_string())?,
            name: self.name,
        })
    }

    /// The lifetime in days; `None` when blank, `invalid` when it is not a
    /// positive number.
    fn days(&self, invalid: &'static str) -> Result<Option<u32>, &'static str> {
        if self.days.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            form::parse::<NonZeroU32, _>(&self.days, || invalid)?.get(),
        ))
    }

    /// The tailnet binding, trimmed; `None` when blank.
    fn tailnet(&self) -> Result<Option<TailnetBinding>, &'static str> {
        match self.tailnet.trim() {
            "" => Ok(None),
            binding => TailnetBinding::parse(binding).map(Some),
        }
    }
}

/// Whether an agent may act.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentStatus {
    /// It acts within its grants.
    Active,
    /// Its owner paused it: every request it makes is refused.
    Paused,
    /// Its lifetime ended.
    Expired,
}

impl AgentStatus {
    /// `agent`'s status at `now`, in Unix seconds. An expired agent reads
    /// as expired even while paused.
    #[must_use]
    pub fn at(agent: &CredentialView, now: i64) -> Self {
        if agent.expires_at.is_some_and(|expiry| expiry <= now) {
            Self::Expired
        } else if agent.paused {
            Self::Paused
        } else {
            Self::Active
        }
    }

    /// The status as its badge shows it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Paused => "Paused",
            Self::Expired => "Expired",
        }
    }
}

/// An OAuth-capable MCP client preset shown when connecting a new agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentClient {
    /// Claude on the web (`claude.ai`).
    ClaudeWeb,
    /// `ChatGPT` on the web (`chatgpt.com`).
    ChatGpt,
    /// Claude Code CLI.
    ClaudeCode,
    /// `OpenAI` Codex CLI.
    Codex,
    /// Any other OAuth-capable Streamable HTTP MCP client.
    SomewhereElse,
}

/// External connector settings link for a hosted web client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalAction {
    /// Label of the button opening the client's connector settings.
    pub label: &'static str,
    /// Destination URL for configuring an MCP connector in the client.
    pub url: &'static str,
}

/// What Step 2 displays to connect an [`AgentClient`] over OAuth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientConnect {
    /// Step heading, e.g. `"Connect Claude"` or `"Connect another MCP client"`.
    pub heading: &'static str,
    /// Heading above the copyable box (`"MCP endpoint URL"` or `"Run in your terminal"`).
    pub box_label: &'static str,
    /// Copyable URL or CLI command(s).
    pub snippet: String,
    /// Label of the copy button.
    pub copy_label: &'static str,
    /// Ordered steps for completing OAuth sign-in.
    pub steps: &'static [&'static str],
    /// Optional external button opening the client's connector settings.
    pub external: Option<ExternalAction>,
    /// Whether this client runs in the cloud and requires a public HTTPS endpoint.
    pub needs_public_url: bool,
}

impl AgentClient {
    /// Hosted web clients shown in the top group.
    pub const WEB: [Self; 2] = [Self::ClaudeWeb, Self::ChatGpt];

    /// Local CLI and generic clients shown in the second group.
    pub const OTHER: [Self; 3] = [Self::ClaudeCode, Self::Codex, Self::SomewhereElse];

    /// Display name for the client picker.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ClaudeWeb => "Claude",
            Self::ChatGpt => "ChatGPT",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::SomewhereElse => "Somewhere else",
        }
    }

    /// One-line description shown under the client name.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::ClaudeWeb => "Connect from claude.ai",
            Self::ChatGpt => "Connect from chatgpt.com",
            Self::ClaudeCode => "Add piqueld to Claude Code and sign in",
            Self::Codex => "Add piqueld to Codex and sign in",
            Self::SomewhereElse => "Copy the MCP URL for any client that supports OAuth",
        }
    }

    /// Whether this client connects from the public internet rather than the user's machine.
    #[must_use]
    pub const fn needs_public_url(self) -> bool {
        matches!(self, Self::ClaudeWeb | Self::ChatGpt)
    }

    /// Builds the OAuth connection instructions for `self` targeting `endpoint`.
    #[must_use]
    pub fn connect(self, endpoint: &str) -> ClientConnect {
        match self {
            Self::ClaudeWeb => ClientConnect {
                heading: "Connect Claude",
                box_label: "MCP endpoint URL",
                snippet: endpoint.to_owned(),
                copy_label: "Copy URL",
                steps: &[
                    "Copy the MCP endpoint URL above.",
                    "Open Connectors in claude.ai and add a custom connector with that URL.",
                    "Select Connect, then choose the agent's access on piqueld's consent page.",
                ],
                external: Some(ExternalAction {
                    label: "Open claude.ai connectors",
                    url: "https://claude.ai/settings/connectors",
                }),
                needs_public_url: true,
            },
            Self::ChatGpt => ClientConnect {
                heading: "Connect ChatGPT",
                box_label: "MCP endpoint URL",
                snippet: endpoint.to_owned(),
                copy_label: "Copy URL",
                steps: &[
                    "Copy the MCP endpoint URL above.",
                    "In ChatGPT Plugins, select + and choose Add custom MCP server, then paste that URL.",
                    "Continue with OAuth and choose the agent's access on piqueld's consent page.",
                ],
                external: Some(ExternalAction {
                    label: "Open ChatGPT Plugins",
                    url: "https://chatgpt.com/plugins",
                }),
                needs_public_url: true,
            },
            Self::ClaudeCode => ClientConnect {
                heading: "Connect Claude Code",
                box_label: "Run in your terminal",
                snippet: format!("claude mcp add --transport http piqueld {endpoint}"),
                copy_label: "Copy command",
                steps: &[
                    "Run the command above where Claude Code runs.",
                    "Run /mcp in Claude Code, select piqueld, and start sign-in.",
                    "Approve the request and choose the agent's access on piqueld's consent page.",
                ],
                external: None,
                needs_public_url: false,
            },
            Self::Codex => ClientConnect {
                heading: "Connect Codex",
                box_label: "Run in your terminal",
                snippet: format!("codex mcp add piqueld --url {endpoint}\ncodex mcp login piqueld"),
                copy_label: "Copy commands",
                steps: &[
                    "Run the commands above where Codex runs.",
                    "Follow the browser prompt and choose the agent's access on piqueld's consent page.",
                ],
                external: None,
                needs_public_url: false,
            },
            Self::SomewhereElse => ClientConnect {
                heading: "Connect another MCP client",
                box_label: "MCP endpoint URL",
                snippet: endpoint.to_owned(),
                copy_label: "Copy URL",
                steps: &[
                    "Copy the MCP endpoint URL above.",
                    "Add it to your MCP client as a Streamable HTTP server.",
                    "When your client starts OAuth sign-in, choose the agent's access on piqueld's consent page.",
                ],
                external: None,
                needs_public_url: false,
            },
        }
    }
}

/// How an MCP client reaches piqueld with a static bearer token: the daemon's
/// `origin`, such as `https://piqueld.example.ts.net`, and the agent's token.
#[derive(Clone, Copy, Debug)]
pub struct McpSetup<'a> {
    /// The dashboard's origin, without a trailing slash.
    pub origin: &'a str,
    /// The agent's bearer token.
    pub token: &'a str,
}

impl McpSetup<'_> {
    /// Full MCP Streamable HTTP endpoint URL for this origin.
    #[must_use]
    pub fn endpoint(self) -> String {
        format!("{}/api/v1/mcp", self.origin)
    }

    /// Standard JSON MCP server configuration for Streamable HTTP clients
    /// authenticating with a static bearer token.
    #[must_use]
    pub fn generic_json(self) -> String {
        let value = serde_json::json!({
            "mcpServers": {
                "piqueld": {
                    "type": "http",
                    "url": self.endpoint(),
                    "headers": {
                        "Authorization": format!("Bearer {}", self.token),
                    },
                },
            },
        });
        serde_json::to_string_pretty(&value).unwrap_or_default()
    }
}

/// One step of first-run onboarding before creating the first account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OnboardingStep {
    /// Optionally connect piqueld's tailnet node.
    Tailscale,
    /// Optionally add Cloudflare or OVH DNS provider accounts.
    Dns,
    /// Choose a public listener and optionally connect the apps node.
    Routes,
    /// Choose the dashboard's canonical address (`auth.public_url`).
    Address,
    /// Create the first administrator account and passkey.
    Account,
}

impl OnboardingStep {
    /// Every step in order.
    pub const ALL: [Self; 5] = [
        Self::Tailscale,
        Self::Dns,
        Self::Routes,
        Self::Address,
        Self::Account,
    ];

    /// Short label shown in the stepper.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tailscale => "Tailscale",
            Self::Dns => "DNS",
            Self::Routes => "Routes",
            Self::Address => "Address",
            Self::Account => "Account",
        }
    }

    /// 1-based step number.
    #[must_use]
    pub const fn number(self) -> usize {
        match self {
            Self::Tailscale => 1,
            Self::Dns => 2,
            Self::Routes => 3,
            Self::Address => 4,
            Self::Account => 5,
        }
    }

    /// The step onboarding opens on: `Account` after redirecting from an
    /// address restart (or when all earlier steps are pinned by `config.toml`),
    /// otherwise `Tailscale`.
    #[must_use]
    pub fn initial(status: &SetupStatus, start_at_account: bool) -> Self {
        if start_at_account
            || (status.tailnet.source == SettingSource::Configured
                && status.dns_providers.pinned
                && status.routes.public.pinned
                && status.routes.private.pinned
                && status.addresses.public_url_pinned())
        {
            Self::Account
        } else {
            Self::Tailscale
        }
    }

    /// Whether this step is already satisfied or passed.
    #[must_use]
    pub fn is_done(self, status: &SetupStatus, current: Self) -> bool {
        if current > self {
            return true;
        }
        match self {
            Self::Tailscale => {
                status.tailnet.source == SettingSource::Configured
                    || (status.tailnet.enabled && status.tailnet.healthy)
            }
            Self::Dns => status.dns_providers.configured(),
            Self::Routes => {
                status.routes.public.enabled
                    || status.routes.private.enabled
                    || (status.routes.public.pinned && status.routes.private.pinned)
            }
            Self::Address => status.addresses.public_url_pinned(),
            Self::Account => false,
        }
    }

    /// Whether the running tailnet node's HTTPS origin is already the active
    /// dashboard address.
    #[must_use]
    pub fn tailnet_is_current(status: &SetupStatus) -> bool {
        status.tailnet.enabled
            && status.tailnet.healthy
            && status.tailnet.state == BackendState::Running
            && status.tailnet.url.as_deref() == Some(status.addresses.public_url.as_str())
    }

    /// The tailnet HTTPS origin offered as a switch target on the Address step,
    /// when `auth.public_url` isn't pinned and the tailnet node is running on a
    /// different origin.
    #[must_use]
    pub fn tailnet_switch_url(status: &SetupStatus) -> Option<&str> {
        if status.addresses.public_url_pinned()
            || !status.tailnet.enabled
            || !status.tailnet.healthy
            || status.tailnet.state != BackendState::Running
        {
            return None;
        }
        status
            .tailnet
            .url
            .as_deref()
            .filter(|url| *url != status.addresses.public_url)
    }

    /// Whether `url` points at a loopback host (`localhost`, `127.0.0.1`, or
    /// `[::1]`).
    #[must_use]
    pub fn is_loopback(url: &str) -> bool {
        OriginHost::from(url) == OriginHost::Loopback
    }

    /// The loopback listener's origin to switch the dashboard back to, or
    /// `None` while the listener is off, `auth.public_url` is pinned, or the
    /// dashboard is already on loopback.
    #[must_use]
    pub fn localhost_switch_url(status: &SetupStatus) -> Option<&str> {
        status.localhost.as_deref().filter(|_| {
            !status.addresses.public_url_pinned()
                && !Self::is_loopback(&status.addresses.public_url)
        })
    }

    /// Adds `?step=account` before `#invite=` on a rotated onboarding link so
    /// the browser lands straight on account creation after restarting.
    #[must_use]
    pub fn account_redirect_url(onboarding_url: &str) -> String {
        match onboarding_url.split_once('#') {
            Some((base, fragment)) if !base.contains('?') => {
                format!("{base}?step=account#{fragment}")
            }
            _ => onboarding_url.to_owned(),
        }
    }

    /// Parses the browser query string (such as `?step=account`) into an
    /// onboarding step to open on.
    #[must_use]
    pub fn from_query(search: &str) -> Option<Self> {
        search
            .strip_prefix('?')
            .into_iter()
            .flat_map(|query| query.split('&'))
            .find_map(|pair| match pair.split_once('=') {
                Some(("step", "account")) => Some(Self::Account),
                _ => None,
            })
    }
}

/// Whether a dashboard origin points at loopback or a remote host.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OriginHost {
    /// Loopback host (`localhost`, `127.0.0.1`, or `[::1]`).
    Loopback,
    /// Non-loopback host (such as a tailnet HTTPS address).
    Remote,
}

impl From<&str> for OriginHost {
    fn from(url: &str) -> Self {
        let authority = url
            .split_once("://")
            .map_or(url, |(_, rest)| rest)
            .split('/')
            .next()
            .unwrap_or("");
        let host = authority
            .strip_prefix('[')
            .and_then(|rest| rest.split_once(']').map(|(ip, _)| ip))
            .unwrap_or_else(|| authority.split(':').next().unwrap_or(""));
        match host {
            "localhost" | "127.0.0.1" | "::1" => Self::Loopback,
            _ => Self::Remote,
        }
    }
}

#[cfg(test)]
mod tests;
