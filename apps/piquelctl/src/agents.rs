//! `piquelctl agent create|list|show|grant|pause|resume|revoke|activity`:
//! agents, the API tokens AI agents act with, and their audit records.
//!
//! Agents are directory credentials of kind `agent`, so listing and revoking
//! them shares the token commands' printing and cascade, and their grants
//! share the token commands' `--preset`, `--permission` and `--app`.
use crate::{
    accounts::{AuditPageArgs, CascadeArg, CredentialsReport, GrantArgs, Named, Names, owner},
    auth::confirmed,
    error::{CliError, ErrorKind, Result},
    output::{Console, reports::report},
};
use clap::Subcommand;
use piqueld_client::{
    Client,
    audit::AuditFilter,
    auth::{CredentialKind, CredentialView, Manage, SensitiveAction},
    observability::{AgentActivitySummary, Timestamp},
    tailnet::TailnetBinding,
};
use serde::Serialize;

/// `piquelctl agent` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum AgentCommand {
    /// Create an agent for your account, and print its token and how to
    /// connect Claude Code with it.
    ///
    /// The agent has only the grants you select, with `--preset`,
    /// `--permission`, or both, and you must hold them. Agents never hold
    /// `admin`, `apps:exec`, `secrets:write`, or installation-wide permissions
    /// other than `apps:create` and `system:read`: a preset's are dropped, with
    /// a warning, and `--permission` refuses them. Keep the token safe: it is
    /// printed once and never shown again. An API token or agent can't create
    /// agents. If you last signed in with your passkey more than 2 minutes ago,
    /// it asks you to confirm in a browser first.
    Create {
        /// Agent name, up to 200 bytes.
        name: String,
        /// The grants the agent has.
        #[command(flatten)]
        grants: GrantArgs,
        /// Expire the agent after this many days, from 1.
        ///
        /// Agents always expire. The daemon refuses more days than its
        /// `auth.max_agent_days`, 30 unless changed.
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..))]
        days: u32,
        /// Accept the agent's token only over the tailnet, from this user's
        /// devices or devices with this tag.
        ///
        /// Give a login name, such as `alice@example.com`, or a tag, such as
        /// `tag:ci`. The daemon needs a serving tailnet node or a private
        /// dashboard hostname: `piquelctl tailnet status` says whether it has
        /// one.
        #[arg(long, value_name = "USER_OR_TAG", value_parser = crate::accounts::parse_tailnet)]
        tailnet: Option<TailnetBinding>,
    },
    /// List the agents of an account, with their grants, whether they are
    /// paused, and when they expire.
    ///
    /// Without `--user`, lists yours.
    List {
        /// List this account's instead, by username or ID.
        ///
        /// Accounts other than yours need `accounts:manage`.
        #[arg(long, value_name = "ACCOUNT")]
        user: Option<String>,
    },
    /// Show one agent, with its grants, whether it is paused, and when it
    /// expires.
    Show {
        /// Agent ID, from `agent list`.
        id: String,
    },
    /// Replace an agent's grants.
    ///
    /// Choose the new grants with `--preset`, `--permission`, or both, as for
    /// `agent create`, and you must hold them. Anyone may change their own
    /// agents; another account's need `accounts:manage` and every grant the
    /// account has. An API token, agent or limited login can't change agents.
    /// Narrowing an agent's access never asks for a passkey; giving it a grant
    /// it didn't hold asks you to confirm in a browser first, if you last
    /// signed in with your passkey more than 2 minutes ago.
    Grant {
        /// Agent ID, from `agent list`.
        id: String,
        /// The grants the agent gets.
        #[command(flatten)]
        grants: GrantArgs,
    },
    /// Pause an agent: the daemon refuses its requests until you resume it.
    ///
    /// Its open streams, such as followed logs, end too. Anyone may pause
    /// their own agents; another account's need `accounts:manage` and every
    /// grant the account has. An API token, agent or limited login can't
    /// pause agents.
    Pause {
        /// Agent ID, from `agent list`.
        id: String,
    },
    /// Resume a paused agent, so its requests are accepted again.
    ///
    /// It needs what `agent pause` does.
    Resume {
        /// Agent ID, from `agent list`.
        id: String,
    },
    /// Revoke an agent, so its token no longer works.
    ///
    /// As with `token revoke`, revoking also revokes everything issued through
    /// it.
    Revoke {
        /// Agent ID, from `agent list`.
        id: String,
        /// Whether to also revoke what the agent issued.
        #[command(flatten)]
        cascade: CascadeArg,
    },
    /// List an agent's requests from the audit trail, newest first.
    ///
    /// Each line is one request, as `piquelctl audit` prints it. Your own
    /// agents' requests need no `audit:read`.
    Activity {
        /// Agent ID, from `agent list`.
        id: String,
        /// Show the last recorded success and the last denied or failed request.
        #[arg(long, conflicts_with_all = ["outcome", "cursor", "limit"])]
        summary: bool,
        /// The outcome filter and page to read.
        #[command(flatten)]
        requests: AuditPageArgs,
    },
}

impl AgentCommand {
    /// Runs one `agent` subcommand.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::Create {
                name,
                grants,
                days,
                tailnet,
            } => {
                let create = Manage::CreateAgent {
                    grants: grants.agent_grants(client, console).await?,
                    name: name.clone(),
                    days: *days,
                    tailnet: tailnet.clone(),
                };
                let public_url = client.auth_status().await?.public_url;
                let mcp_url = format!("{}/api/v1/mcp", public_url.trim_end_matches('/'));
                let action = SensitiveAction::CreateAgent;
                let managed =
                    confirmed(client, console, action, || client.auth_manage(&create)).await?;
                let token = managed.token.ok_or_else(|| {
                    CliError::new(ErrorKind::General, "the daemon returned no token")
                        .invalid_response()
                })?;
                console.emit(&AgentReport { token, mcp_url })
            }
            Self::List { user } => {
                let directory = client.auth_directory().await?;
                let owner = owner(client, &directory, user.as_deref()).await?;
                let credentials = directory
                    .credentials
                    .into_iter()
                    .filter(|credential| {
                        credential.user_id == owner.id && credential.kind == CredentialKind::Agent
                    })
                    .collect();
                Self::print(client, console, credentials).await
            }
            Self::Show { id } => Self::show(client, console, id).await,
            Self::Grant { id, grants } => {
                let change = Manage::SetAgentGrants {
                    id: id.clone(),
                    grants: grants.agent_grants(client, console).await?,
                };
                let action = SensitiveAction::SetAgentGrants;
                confirmed(client, console, action, || client.auth_manage(&change)).await?;
                Self::show(client, console, id).await
            }
            Self::Pause { id } => {
                client
                    .auth_manage(&Manage::PauseAgent { id: id.clone() })
                    .await?;
                console.info(format_args!("paused agent {id}"))
            }
            Self::Resume { id } => {
                client
                    .auth_manage(&Manage::ResumeAgent { id: id.clone() })
                    .await?;
                console.info(format_args!("resumed agent {id}"))
            }
            Self::Revoke { id, cascade } => {
                Self::find(client, id).await?;
                client
                    .auth_manage(&Manage::RevokeCredential {
                        id: id.clone(),
                        cascade: cascade.enabled(),
                    })
                    .await?;
                console.info(format_args!(
                    "revoked agent {id}{}",
                    cascade.suffix(Named::One)
                ))
            }
            Self::Activity {
                id,
                requests,
                summary,
            } => {
                if *summary {
                    return console.emit(&client.agent_activity_summary(id).await?);
                }
                let filter = AuditFilter {
                    credential_id: Some(id.clone()),
                    outcome: requests.outcome,
                    ..AuditFilter::default()
                };
                requests.print(client, console, &filter).await
            }
        }
    }

    /// The agent `id` from the directory, or an input error naming it when
    /// the caller sees no such agent.
    async fn find(client: &Client, id: &str) -> Result<CredentialView> {
        client
            .auth_directory()
            .await?
            .credentials
            .into_iter()
            .find(|credential| credential.id == id && credential.kind == CredentialKind::Agent)
            .ok_or_else(|| CliError::new(ErrorKind::Input, format!("agent {id:?} was not found")))
    }

    /// Prints the agent `id`, as `agent list` would.
    async fn show(client: &Client, console: &mut Console, id: &str) -> Result<()> {
        let agent = Self::find(client, id).await?;
        Self::print(client, console, vec![agent]).await
    }

    /// Prints the agents `credentials` with their grants' application names.
    async fn print(
        client: &Client,
        console: &mut Console,
        credentials: Vec<CredentialView>,
    ) -> Result<()> {
        let names = Names::load(client).await;
        console.emit(&CredentialsReport { credentials, names })
    }
}

/// A newly created agent: its token, and the MCP endpoint it connects to.
#[derive(Serialize)]
struct AgentReport {
    /// The agent's token.
    token: String,
    /// The daemon's MCP endpoint URL.
    mcp_url: String,
}
report!(once AgentReport, self, out, {
    out.line(&self.token)?;
    out.blank()?;
    out.line("To connect Claude Code 2.1.327 or later to piqueld, run this in a terminal:")?;
    out.line("  cat | claude mcp add-json piqueld -")?;
    out.line("It waits for this line. Paste it there, then press Enter and Ctrl-D:")?;
    out.line(format_args!(
        "  {}",
        serde_json::json!({
            "type": "http",
            "url": self.mcp_url,
            "headers": {"Authorization": format!("Bearer {}", self.token)},
        })
    ))
});

report!(AgentActivitySummary, self, out, {
    for (label, request) in [
        ("Last success", &self.last_success),
        ("Last failure", &self.last_failure),
    ] {
        match request {
            Some(request) => out.label(
                label,
                format_args!("{} · {request}", Timestamp(request.created_at_ms)),
            )?,
            None => out.label(label, "None visible")?,
        }
    }
    Ok(())
});
