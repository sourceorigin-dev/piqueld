//! `tailnet`: Tailscale while the daemon runs: how ready each capability is,
//! piqueld's own tailnet node, and the Tailscale Services OAuth client.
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
        TailscaleRequest,
    },
};
use piqueld_core::{names::TailnetHostname, tailnet::BackendState, wait};
use std::{path::PathBuf, time::Duration};

/// Time between reads of a connecting node's status.
const CONNECT_POLL: Duration = Duration::from_secs(1);

/// `piquelctl tailnet` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum TailnetCommand {
    /// Show how ready each Tailscale capability is and what to do next: the
    /// dashboard node, the apps node, Tailscale Services and tailnet-bound
    /// tokens. Needs `system:read` or `settings:manage`.
    Status,
    /// Connect piqueld to your tailnet, or rename its node, without a
    /// restart.
    ///
    /// With `--client-id`, also stores the Tailscale OAuth client, as
    /// `tailnet services set` does, first; with a tag, the new node logs in
    /// with a key piqueld mints. Otherwise warns with the URL that logs the
    /// node in. Then waits until it runs and prints its address. Connecting
    /// again retries a node that failed. Leaves the sign-in address and
    /// routes alone. Refused while the configuration file sets the node or
    /// the OAuth client named. Needs `settings:manage`.
    Connect {
        /// The node's name, which becomes `<hostname>.<tailnet>.ts.net`.
        #[arg(default_value = "piqueld")]
        hostname: TailnetHostname,
        /// Tailscale OAuth client ID to store first, with `--tag` to log the
        /// node in without a login URL.
        #[arg(long, value_name = "ID")]
        client_id: Option<String>,
        /// The rest of the OAuth client.
        #[command(flatten)]
        oauth: OAuthArgs,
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
    /// `[tailscale]` sets the node, or while the dashboard is in use at its
    /// address. Needs `settings:manage`.
    Disconnect {
        /// Also remove the stored Tailscale OAuth client, as Settings'
        /// Disconnect does. Existing Tailscale Services stay in Tailscale.
        #[arg(long)]
        all: bool,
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
    /// The rest of the OAuth client.
    #[command(flatten)]
    oauth: OAuthArgs,
}

/// The OAuth client's secret and tag, beside a `--client-id`.
#[derive(Debug, Args)]
pub(crate) struct OAuthArgs {
    /// Read the Tailscale OAuth client secret from this file.
    #[arg(long, value_name = "PATH", requires = "client_id")]
    client_secret_file: Option<PathBuf>,
    /// Prompt for or read a new OAuth client secret when updating existing
    /// credentials.
    #[arg(long, requires = "client_id")]
    replace_secret: bool,
    /// Optional Tailscale ACL tag attached to created Services and to keys
    /// piqueld mints to log nodes in, such as `tag:piqueld`. Omit to keep
    /// the current tag.
    #[arg(long, value_name = "TAG", requires = "client_id")]
    tag: Option<TailnetTag>,
    /// Clear the stored tag and stop logging nodes in automatically.
    #[arg(long, conflicts_with = "tag", requires = "client_id")]
    no_tag: bool,
}

impl TailnetCommand {
    /// Runs a tailnet command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::Status => console.emit(&client.tailscale().await?),
            Self::Connect {
                hostname,
                client_id,
                oauth,
            } => {
                let oauth = match client_id {
                    Some(id) => Some(oauth.request(id, client, console).await?),
                    None => None,
                };
                let request = TailscaleRequest {
                    hostname: Some(hostname.clone()),
                    oauth,
                };
                client.connect_tailscale(&request).await?;
                let status = Self::follow(client, console).await?;
                console.emit(&status)
            }
            Self::Share { port } => {
                let request = TailnetNodeRequest::Shared { shared_port: *port };
                client.connect_tailnet(&request).await?;
                let status = Self::follow(client, console).await?;
                console.emit(&status)
            }
            Self::Disconnect { all: true, yes } => {
                console
                    .confirm(
                        *yes,
                        "Disconnect Tailscale? The dashboard node stops answering and the stored OAuth client is removed.",
                    )
                    .await?;
                console.emit(&client.disconnect_tailscale().await?)
            }
            Self::Disconnect { all: false, yes } => {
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
                let request = (args.oauth)
                    .request(&args.client_id, client, console)
                    .await?;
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

impl OAuthArgs {
    /// The OAuth client `client_id` to store: the secret from
    /// `--client-secret-file` or a prompt when none is stored or it is
    /// replaced, and the stored tag unless `--tag` or `--no-tag` changes it.
    /// Refused while the configuration file pins the client.
    async fn request(
        &self,
        client_id: &str,
        client: &Client,
        console: &mut Console,
    ) -> Result<TailnetServicesRequest> {
        let current = client.tailnet_services().await?;
        if current.source == SettingSource::Configured {
            return Err(CliError::new(
                ErrorKind::Conflict,
                "Tailscale Services settings are pinned in the configuration file: change `[ingress.private.services]` there",
            ));
        }
        let needs_secret =
            !current.stored || self.replace_secret || self.client_secret_file.is_some();
        let oauth_client_secret = if needs_secret {
            let file = self.client_secret_file.clone();
            Some(console.read_credential("OAuth client secret", file).await?)
        } else {
            None
        };
        Ok(TailnetServicesRequest {
            oauth_client_id: client_id.to_owned(),
            oauth_client_secret,
            tag: if self.no_tag {
                None
            } else {
                self.tag.clone().or(current.tag)
            },
        })
    }
}
