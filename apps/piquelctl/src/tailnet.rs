//! `tailnet`: piqueld's own tailnet node, connected and disconnected while
//! the daemon runs.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::Console,
    support::Waiting,
};
use clap::Subcommand;
use piqueld_client::{
    Client,
    system::{TailnetNodeRequest, TailnetStatus},
};
use piqueld_core::{names::TailnetHostname, tailnet::BackendState, wait};
use std::time::Duration;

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
}

impl TailnetCommand {
    /// Runs a tailnet command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::Status => console.emit(&client.tailnet().await?),
            Self::Connect { hostname } => {
                let request = TailnetNodeRequest {
                    hostname: hostname.clone(),
                };
                client.connect_tailnet(&request).await?;
                let status = Self::follow(client, console).await?;
                console.emit(&status)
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
        }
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
