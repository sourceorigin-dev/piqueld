//! `addresses`: where piqueld serves the dashboard and the MCP endpoint, and
//! the public MCP hostname that agents on the internet connect to.
use crate::{error::Result, output::Console};
use clap::Subcommand;
use piqueld_client::{Client, Hostname, system::McpHostnameRequest};

/// `piquelctl addresses` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum AddressesCommand {
    /// Show the dashboard's address and the MCP endpoint's, and where each
    /// comes from. Needs `system:read` or `settings:manage`.
    Status,
    /// Serve the MCP endpoint at `https://<hostname>/api/v1/mcp`, for agents
    /// on the internet such as Claude on claude.ai, and restart piqueld to
    /// apply it.
    ///
    /// The hostname's DNS record must point at this server, and the gateway
    /// serve public routes. Refused while the configuration file sets
    /// `ingress.mcp_hostname`, when the hostname is the dashboard's or the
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
        }
    }
}
