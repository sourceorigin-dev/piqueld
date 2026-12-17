//! `addresses`: where piqueld serves the dashboard, the MCP endpoint and
//! GitHub webhooks, and the public MCP and webhook hostnames.
use crate::{error::Result, output::Console};
use clap::Subcommand;
use piqueld_client::{
    Client, Hostname,
    system::{McpHostnameRequest, WebhookHostnameRequest},
};

/// `piquelctl addresses` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum AddressesCommand {
    /// Show the dashboard's address, the MCP endpoint's and the webhook
    /// URL, where each comes from, and what delivers webhooks. Needs
    /// `system:read` or `settings:manage`.
    Status,
    /// Serve the MCP endpoint at `https://<hostname>/api/v1/mcp`, for agents
    /// on the internet such as Claude on claude.ai, and restart piqueld to
    /// apply it.
    ///
    /// The hostname's DNS record must point at this server, and the gateway
    /// serve public routes. Refused while the configuration file sets
    /// `ingress.mcp_hostname` to another one, when the hostname is the dashboard's or the
    /// webhooks', or when an application's route uses it, a name below it or
    /// a wildcard covering it. Needs `settings:manage`.
    SetMcp {
        /// The public hostname, such as `mcp.example.com`.
        #[arg(value_parser = Hostname::parse_canonical)]
        hostname: Hostname,
    },
    /// Stop serving the MCP endpoint on a public hostname, and restart
    /// piqueld to apply it. Agents on your tailnet still reach it at the
    /// dashboard's address. Needs `settings:manage`.
    RemoveMcp {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
    /// Receive GitHub webhook deliveries at `https://<hostname>/hooks/github`,
    /// for applications that deploy on push, and restart piqueld to apply
    /// it.
    ///
    /// The gateway serves it while public traffic is on; otherwise only your
    /// own reverse proxy does. A connected GitHub App keeps its webhook URL
    /// on GitHub until `piquelctl github webhook enable` points it here, as
    /// the output says. Refused while the
    /// configuration file sets `ingress.webhook_hostname` to another one, when the hostname
    /// is another of piqueld's, or when an application's route overlaps it.
    /// Needs `settings:manage`.
    SetWebhook {
        /// The public hostname, such as `hooks.example.com`.
        #[arg(value_parser = Hostname::parse_canonical)]
        hostname: Hostname,
        /// Only check the hostname, as setting it would, without saving it
        /// or restarting piqueld.
        #[arg(long)]
        check: bool,
    },
    /// Stop receiving GitHub webhook deliveries, and restart piqueld to apply
    /// it. Applications that deploy on push stop following pushes, and a
    /// connected GitHub App keeps sending them until you turn its webhook
    /// off on GitHub. Needs `settings:manage`.
    RemoveWebhook {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

impl AddressesCommand {
    /// Runs an addresses command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::Status => console.emit(&client.addresses().await?),
            Self::SetMcp { hostname } => {
                let request = McpHostnameRequest {
                    hostname: hostname.clone(),
                };
                console.emit(&client.set_mcp_hostname(&request).await?)
            }
            Self::RemoveMcp { yes } => {
                console
                    .confirm(
                        *yes,
                        "Remove the public MCP hostname? Agents on the internet can no longer connect, and piqueld restarts.",
                    )
                    .await?;
                console.emit(&client.remove_mcp_hostname().await?)
            }
            Self::SetWebhook { hostname, check } => {
                let request = WebhookHostnameRequest {
                    hostname: hostname.clone(),
                };
                let change = if *check {
                    client.check_webhook_hostname(&request).await?
                } else {
                    client.set_webhook_hostname(&request).await?
                };
                console.emit(&change)
            }
            Self::RemoveWebhook { yes } => {
                console
                    .confirm(
                        *yes,
                        "Remove the webhook hostname? GitHub can no longer report pushes, and piqueld restarts.",
                    )
                    .await?;
                console.emit(&client.remove_webhook_hostname().await?)
            }
        }
    }
}
