//! Cloudflare Tunnel management for public traffic.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::Console,
};
use clap::Subcommand;
use piqueld_client::{
    Client,
    system::{DnsProviderName, TunnelChange, TunnelOwner},
};
use std::path::PathBuf;

/// Public route transport and connector credentials.
#[derive(Debug, Subcommand)]
pub(crate) enum TunnelCommand {
    /// Show the public traffic mode, tunnel ID and connection state without
    /// credentials.
    Status,
    /// List the Cloudflare accounts visible to a DNS provider.
    Accounts {
        /// Name of a Cloudflare DNS provider, stored or in the configuration
        /// file.
        provider: DnsProviderName,
    },
    /// Create a tunnel with the DNS provider's token, and serve public
    /// traffic through it.
    /// The token needs Cloudflare Tunnel Edit on the account.
    Create {
        /// Name of a Cloudflare DNS provider, stored or in the configuration
        /// file.
        provider: DnsProviderName,
        /// Account ID from `tunnel accounts`. Optional with just one account.
        #[arg(long)]
        account_id: Option<String>,
        /// Name for the tunnel in Cloudflare.
        #[arg(long, default_value = "piqueld")]
        name: String,
    },
    /// Import a locally managed Cloudflare Tunnel, and serve public traffic
    /// through it.
    Import {
        /// Path to the tunnel credentials JSON file.
        #[arg(long, value_name = "PATH")]
        credentials_file: PathBuf,
    },
    /// Serve public traffic through the saved tunnel, turning it on.
    Connect {
        /// Saved tunnel ID from `tunnel status`.
        id: String,
    },
    /// Serve public traffic on ports 80 and 443 of the host, turning it on.
    /// Keep the saved tunnel.
    Ports {
        /// Saved tunnel ID from `tunnel status`.
        id: String,
        /// Skip the confirmation prompt.
        #[arg(short, long)]
        yes: bool,
    },
    /// Forget a stopped tunnel locally. It stays in Cloudflare.
    ///
    /// Also forgets a saved tunnel the configuration file overrides, leaving
    /// the configured one running.
    Forget {
        /// Saved tunnel ID from `tunnel status`.
        id: String,
        /// Skip the confirmation prompt.
        #[arg(short, long)]
        yes: bool,
    },
    /// Delete a stopped tunnel piqueld created, including at Cloudflare.
    Delete {
        /// Saved tunnel ID from `tunnel status`.
        id: String,
        /// Skip the confirmation prompt.
        #[arg(short, long)]
        yes: bool,
    },
}

impl TunnelCommand {
    /// Runs a public transport command and prints the resulting state.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let change = match self {
            Self::Status => return console.emit(&client.tunnel_state().await?),
            Self::Accounts { provider } => {
                return console.emit(&client.tunnel_accounts(provider.as_str()).await?);
            }
            Self::Create {
                provider,
                account_id,
                name,
            } => {
                let account_id = if let Some(id) = account_id {
                    id.clone()
                } else {
                    let accounts = client.tunnel_accounts(provider.as_str()).await?;
                    match accounts.accounts.as_slice() {
                        [account] => account.id.clone(),
                        [] => {
                            return Err(CliError::new(
                                ErrorKind::Input,
                                "No Cloudflare account is visible. Check the DNS provider's zone access.",
                            ));
                        }
                        _ => {
                            return Err(CliError::new(
                                ErrorKind::Input,
                                format!(
                                    "Choose --account-id from `piquelctl tunnel accounts {provider}`."
                                ),
                            ));
                        }
                    }
                };
                TunnelChange::Create {
                    owner: TunnelOwner {
                        provider: provider.clone(),
                        account_id,
                        name: name.clone(),
                    },
                }
            }
            Self::Import { credentials_file } => TunnelChange::Import {
                credentials: console
                    .read_credential("tunnel credentials", Some(credentials_file.clone()))
                    .await?,
            },
            Self::Connect { id } => TunnelChange::Connect { id: id.clone() },
            Self::Ports { id, yes } => {
                console
                    .confirm(
                        *yes,
                        "Open ports 80 and 443 and activate granted TCP ports on this host?",
                    )
                    .await?;
                TunnelChange::Ports { id: id.clone() }
            }
            Self::Forget { id, yes } => {
                console
                    .confirm(
                        *yes,
                        "Remove the saved credentials and leave the tunnel in Cloudflare?",
                    )
                    .await?;
                TunnelChange::Forget { id: id.clone() }
            }
            Self::Delete { id, yes } => {
                console.confirm(*yes, "Permanently delete the tunnel in Cloudflare and remove the saved credentials?").await?;
                TunnelChange::Delete { id: id.clone() }
            }
        };
        console.emit(&client.change_tunnel(&change).await?)
    }
}
