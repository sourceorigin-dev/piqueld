//! `addresses`: where piqueld serves the dashboard, the MCP endpoint and
//! GitHub webhooks, the public MCP and webhook hostnames, and moving the
//! dashboard.
use crate::{error::Result, output::Console};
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
    /// on GitHub: the output says what to change there. Refused while the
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
    /// Show the dashboard's address and the dashboard move in progress, or
    /// confirmed and still restorable, with which accounts have a passkey at
    /// the new address. Needs `system:read` or `settings:manage`.
    Dashboard,
    /// Move the dashboard to another address on this host, your tailnet or
    /// the private gateway, and restart piqueld there.
    ///
    /// The output has a one-time link adding a passkey to your account at
    /// the new address. Open it, sign in there and run `confirm-move` within
    /// an hour, or piqueld moves back on its own. Refused while the
    /// configuration file sets the dashboard's address, or another move is
    /// pending. Needs `settings:manage` and a passkey confirmation.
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
    /// Confirm the pending dashboard move from its new address, once you
    /// signed in there with a passkey. Needs `settings:manage` and a passkey
    /// confirmation at the new address.
    ConfirmMove,
    /// Roll the dashboard move back to its prior address, pending or
    /// confirmed within the last week, and restart piqueld there. The host
    /// operator can run it over the Unix socket without signing in. Needs
    /// `settings:manage`.
    RollBackMove {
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
            Self::Dashboard => console.emit(&client.dashboard_move().await?),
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
                console.emit(&plan)?;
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
            Self::ConfirmMove => {
                let action = SensitiveAction::ConfirmDashboardMove;
                let confirmed = crate::auth::confirmed(client, console, action, || {
                    client.confirm_dashboard_move()
                })
                .await?;
                console.emit(&confirmed)
            }
            Self::RollBackMove { yes } => {
                console
                    .confirm(
                        *yes,
                        "Roll the dashboard back to its prior address? piqueld restarts there, and passkeys added at the new address stop working.",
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
