//! `tailnet`: piqueld's own tailnet node, connected and disconnected while
//! the daemon runs.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::Console,
    support::Waiting,
};
use clap::{Args, Subcommand};
use piqueld_client::{
    Client,
    system::{
        SettingSource, TailnetNodeRequest, TailnetServicesRequest, TailnetStatus, TailnetTag,
    },
};
use piqueld_core::{names::TailnetHostname, tailnet::BackendState, wait};
use std::{path::PathBuf, time::Duration};

/// Time between reads of a connecting node's status.
const CONNECT_POLL: Duration = Duration::from_secs(1);

/// `piquelctl tailnet` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum TailnetCommand {
    /// Show the node: its name on the tailnet, its state, and where its
    /// settings come from. Needs `system:read` or `settings:manage`.
    Status,
    /// Connect piqueld to your tailnet, or rename its node, without a
    /// restart.
    ///
    /// Warns with the URL that logs the node in, then waits until it runs
    /// and prints its address. Connecting again retries a node that failed.
    /// Refused while the configuration file's `[tailscale]` sets the node.
    /// Needs `settings:manage`.
    Connect {
        /// The node's name, which becomes `<hostname>.<tailnet>.ts.net`.
        #[arg(default_value = "piqueld")]
        hostname: TailnetHostname,
    },
    /// Serve the dashboard on a free HTTPS port of an existing, logged-in
    /// node. Uses the daemon host's Tailscale socket or `tailscale.socket`.
    /// Needs `settings:manage`. Disconnect releases just this port.
    Share {
        /// Unused Serve port on the shared node.
        port: std::num::NonZeroU16,
    },
    /// Disconnect the node and stop it.
    ///
    /// Its login stays in the daemon's data directory, so connecting it
    /// again needs no new login. Refused while the configuration file's
    /// `[tailscale]` sets the node. Needs `settings:manage`.
    Disconnect {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
    /// Configure the Tailscale OAuth client piqueld uses to create, approve
    /// and delete Tailscale Services for private `ts.net` routes.
    Services {
        /// The Tailscale Services operation to run.
        #[command(subcommand)]
        command: ServicesCommand,
    },
}

/// `piquelctl tailnet services` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum ServicesCommand {
    /// Show the Tailscale Services API integration and its latest health
    /// check. Needs `system:read` or `settings:manage`.
    Status,
    /// Store or update the Tailscale OAuth client credentials, without a restart.
    ///
    /// Create an OAuth client at `https://login.tailscale.com/admin/settings/oauth`
    /// with write access to Services, Devices Core (`devices:core`) and Auth Keys.
    /// Assign one tag (such as `tag:piqueld`). The client secret is read from
    /// `--client-secret-file` or asked for on a terminal; when updating existing
    /// credentials, omit `--replace-secret` and `--client-secret-file` to keep the
    /// stored secret. piqueld checks the credentials against Tailscale first and
    /// applies them at once. Refused while `[ingress.private.services]` is set in
    /// the configuration file. Needs `settings:manage`.
    Set(SetServicesArgs),
    /// Remove the stored Tailscale Services OAuth credentials at once.
    ///
    /// Existing Tailscale Services stay in Tailscale. Works while
    /// `[ingress.private.services]` is set in the configuration file, to
    /// delete stored credentials left behind. Needs `settings:manage`.
    Remove {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

/// Arguments of `piquelctl tailnet services set`.
#[derive(Debug, Args)]
pub(crate) struct SetServicesArgs {
    /// Tailscale OAuth client ID.
    #[arg(long, value_name = "ID")]
    client_id: String,
    /// Read the Tailscale OAuth client secret from this file.
    #[arg(long, value_name = "PATH")]
    client_secret_file: Option<PathBuf>,
    /// Prompt for or read a new OAuth client secret when updating existing
    /// credentials.
    #[arg(long)]
    replace_secret: bool,
    /// Optional Tailscale ACL tag attached to created Services and minted
    /// apps-node auth keys, such as `tag:piqueld`. Omit to keep the current tag.
    #[arg(long, value_name = "TAG")]
    tag: Option<TailnetTag>,
    /// Clear the stored tag and stop automatic apps-node login.
    #[arg(long, conflicts_with = "tag")]
    no_tag: bool,
}

impl TailnetCommand {
    /// Runs a tailnet command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::Status => console.emit(&client.tailnet().await?),
            Self::Connect { hostname } => {
                Self::connect(
                    client,
                    console,
                    TailnetNodeRequest::Dedicated {
                        hostname: hostname.clone(),
                    },
                )
                .await
            }
            Self::Share { port } => {
                Self::connect(
                    client,
                    console,
                    TailnetNodeRequest::Shared { shared_port: *port },
                )
                .await
            }
            Self::Disconnect { yes } => {
                console
                    .confirm(
                        *yes,
                        "Disconnect piqueld from the tailnet? Its tailnet address stops answering.",
                    )
                    .await?;
                console.emit(&client.disconnect_tailnet().await?)
            }
            Self::Services { command } => command.run(client, console).await,
        }
    }

    /// Requests the connection and prints the address once it runs.
    async fn connect(
        client: &Client,
        console: &mut Console,
        request: TailnetNodeRequest,
    ) -> Result<()> {
        client.connect_tailnet(&request).await?;
        let status = Self::follow(client, console).await?;
        console.emit(&status)
    }

    /// Waits until a connecting node runs, warning with its login URL each
    /// time it asks for a new one, and returns its status. Fails when the
    /// node fails or is disconnected meanwhile.
    async fn follow(client: &Client, console: &mut Console) -> Result<TailnetStatus> {
        let _waiting = Waiting::start();
        let mut login = None;
        loop {
            let status = client.tailnet().await?;
            if !status.enabled {
                return Err(CliError::new(
                    ErrorKind::Operation,
                    "the node was disconnected while it connected",
                ));
            }
            if status.state == BackendState::Failed {
                return Err(CliError::new(ErrorKind::Operation, status.message));
            }
            if status.dns_name.is_some() {
                return Ok(status);
            }
            if let Some(url) = status.login_url.as_deref()
                && login.as_deref() != Some(url)
            {
                console.warning(format_args!("The node waits for a login: open {url}"))?;
                login = Some(url.to_owned());
            }
            wait::pause(CONNECT_POLL).await;
        }
    }
}

impl ServicesCommand {
    /// Runs a `tailnet services` command.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::Status => console.emit(&client.tailnet_services().await?),
            Self::Set(args) => {
                let current = client.tailnet_services().await?;
                if current.source == SettingSource::Configured {
                    return Err(CliError::new(
                        ErrorKind::Conflict,
                        "Tailscale Services settings are pinned in the configuration file: change `[ingress.private.services]` there",
                    ));
                }
                let needs_secret =
                    !current.stored || args.replace_secret || args.client_secret_file.is_some();
                let oauth_client_secret = if needs_secret {
                    Some(
                        console
                            .read_credential("OAuth client secret", args.client_secret_file.clone())
                            .await?,
                    )
                } else {
                    None
                };
                let request = TailnetServicesRequest {
                    oauth_client_id: args.client_id.clone(),
                    oauth_client_secret,
                    tag: if args.no_tag {
                        None
                    } else {
                        args.tag.clone().or(current.tag)
                    },
                };
                console.emit(&client.put_tailnet_services(&request).await?)
            }
            Self::Remove { yes } => {
                console
                    .confirm(
                        *yes,
                        "Remove the stored Tailscale Services OAuth credentials? Existing Services stay in Tailscale.",
                    )
                    .await?;
                console.emit(&client.delete_tailnet_services().await?)
            }
        }
    }
}
