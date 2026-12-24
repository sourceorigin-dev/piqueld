//! `addresses`: where piqueld serves the dashboard, the MCP endpoint and
//! GitHub webhooks, the public MCP and webhook hostnames, and moving the
//! dashboard.
use crate::{cli::Cli, error::Result, output::Console};
use clap::{Args, Subcommand};
use piqueld_client::{
    Client, Hostname,
    auth::SensitiveAction,
    system::{DashboardAddress, DashboardMoveRequest, McpHostnameRequest, WebhookHostnameRequest},
};

/// `piquelctl addresses` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum AddressesCommand {
    /// Show the dashboard's address, the MCP endpoint's and the webhook
    /// URL, where each comes from, what delivers webhooks, and a dashboard
    /// move waiting for an administrator to sign in. Needs `system:read` or
    /// `settings:manage`.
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
    /// on GitHub. Follow the output to point it here. If the hostname is
    /// unchanged, run `piquelctl github check` for the next step.
    /// Refused while the configuration file sets `ingress.webhook_hostname`
    /// to another one, when the hostname is another of piqueld's, or when
    /// an application's route overlaps it. Needs `settings:manage`.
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
    /// Move the dashboard to another address on this host, your tailnet or
    /// the private gateway, and restart piqueld there.
    ///
    /// The output has a one-time link adding a passkey to your account at
    /// the new address: open it once piqueld restarts, and sign in there with
    /// the passkey. The move stays pending until an administrator does, and
    /// `piquelctl addresses rollback` on the host undoes it. Refused while
    /// another move is pending or the configuration file sets the
    /// dashboard's address. Needs `settings:manage` and a passkey
    /// confirmation.
    MoveDashboard {
        /// Where the dashboard moves.
        #[command(flatten)]
        address: DashboardAddressArgs,
        /// Only check the move and say what it involves, without saving it
        /// or restarting piqueld.
        #[arg(long)]
        check: bool,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
    /// Roll back a dashboard move that no administrator has finished by
    /// signing in at the new address: restore the address the dashboard had,
    /// revoke the move's enrollment link, and restart piqueld there. Run it
    /// on the daemon host with `sudo`.
    ///
    /// The daemon serves it only over its Unix socket, to root or its own
    /// user, so it works while nobody can reach the new address. The passkeys
    /// made at the previous address work there again. While the configuration
    /// file sets the dashboard's address, it only restores the saved one,
    /// which applies once you remove the setting.
    Rollback {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

/// The address the dashboard moves to; exactly one.
#[derive(Args, Debug)]
#[group(required = true, multiple = false)]
pub(crate) struct DashboardAddressArgs {
    /// The loopback listener, `http://localhost:<server.port>`, which needs
    /// `server.listen_mode = "localhost"`.
    #[arg(long)]
    localhost: bool,
    /// piqueld's running tailnet node's HTTPS address.
    #[arg(long)]
    tailscale: bool,
    /// A hostname of your own, served over HTTPS to your tailnet through the
    /// private gateway. Needs private routes, a signed-in apps node and a DNS
    /// provider for its zone.
    #[arg(long, value_name = "HOSTNAME", value_parser = Hostname::parse_canonical)]
    domain: Option<Hostname>,
}

impl DashboardAddressArgs {
    /// The request for the chosen address.
    fn request(&self) -> DashboardMoveRequest {
        let address = match &self.domain {
            Some(hostname) => DashboardAddress::Custom {
                hostname: hostname.clone(),
            },
            None if self.tailscale => DashboardAddress::Tailnet,
            None => DashboardAddress::Localhost,
        };
        DashboardMoveRequest { address }
    }
}

impl AddressesCommand {
    /// Runs an addresses command.
    pub(crate) async fn run(
        &self,
        cli: &Cli,
        client: &Client,
        console: &mut Console,
    ) -> Result<()> {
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
            Self::MoveDashboard {
                address,
                check: true,
                ..
            } => console.emit(&client.check_dashboard_move(&address.request()).await?),
            Self::MoveDashboard {
                address,
                check: false,
                yes,
            } => {
                let request = address.request();
                let plan = client.check_dashboard_move(&request).await?;
                console.preview(&plan)?;
                console
                    .confirm(
                        *yes,
                        "Move the dashboard? piqueld restarts at the new address, and every account needs a new passkey there.",
                    )
                    .await?;
                let action = SensitiveAction::MoveDashboard;
                let started = crate::auth::confirmed(client, console, action, || {
                    client.move_dashboard(&request)
                })
                .await?;
                console.emit(&started)
            }
            Self::Rollback { yes } => {
                cli.require_socket("addresses rollback")?;
                console
                    .confirm(
                        *yes,
                        "Roll back the dashboard move? The move's enrollment link stops working, and piqueld restarts at the previous address unless the configuration file sets one.",
                    )
                    .await?;
                console.emit(&client.roll_back_dashboard_move().await?)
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
