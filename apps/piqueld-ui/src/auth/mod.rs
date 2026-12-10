//! Sign-in routing, grant selection, and form parsing behind the dashboard's
//! authentication and account pages, independent of the browser.
use crate::form;
use piqueld_client::{
    ApplicationId,
    access::{AgentGrants, Grants, Permission, Scope},
    auth::{CredentialView, DeviceRequest, Manage, Session},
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

/// How an MCP client reaches piqueld as an agent: the daemon's `origin`,
/// such as `https://piqueld.example.ts.net`, and the agent's token.
#[derive(Clone, Copy, Debug)]
pub struct McpSetup<'a> {
    /// The dashboard's origin, without a trailing slash.
    pub origin: &'a str,
    /// The agent's bearer token.
    pub token: &'a str,
}

impl McpSetup<'_> {
    /// The command adding piqueld's MCP server to Claude Code.
    #[must_use]
    pub fn claude_code(self) -> String {
        format!(
            "claude mcp add --transport http piqueld {}/api/v1/mcp --header \"Authorization: Bearer {}\"",
            self.origin, self.token
        )
    }
}

#[cfg(test)]
mod tests;
