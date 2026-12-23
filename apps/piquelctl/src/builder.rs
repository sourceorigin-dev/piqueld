//! `builder`: the build machine images build on, its `BuildKit` daemon and
//! image repository, connected and disconnected as a pair.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::Console,
};
use clap::Subcommand;
use piqueld_client::Client;
use piqueld_core::build_machine::{BuildRepository, BuilderEndpoint, RemoteBuild};

/// `piquelctl builder` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum BuilderCommand {
    /// Show the build machine images build on, where it is set and its
    /// latest check.
    ///
    /// `source` is `configured` while the configuration file's `[build]`
    /// sets `builder` and `repository`, `changed` once connected with
    /// `piquelctl builder connect` or through the API, and `default` while images
    /// build on this host's Docker Engine. Needs `system:read` or
    /// `settings:manage`.
    Status,
    /// Check the `BuildKit` node and the registry API without building an image.
    ///
    /// The daemon otherwise checks it before each build, and `piquelctl
    /// status` shows the latest check. Fails when the host has no build
    /// machine. Needs `system:operate`.
    Check,
    /// Build images on a build machine, or change the one in use.
    ///
    /// The daemon checks for a running `BuildKit` node through Buildx and
    /// anonymous access to the registry's `/v2/` API before saving the pair.
    /// Builds already running finish where they started. Refused while the
    /// configuration file's `[build]` sets `builder` and `repository`.
    /// Needs `settings:manage`.
    Connect {
        /// The build machine's `BuildKit` daemon, as `tls://host:port`, with a
        /// certificate for that host from an authority this host trusts.
        /// `tcp://host:port`, without TLS, is only for a daemon on this
        /// host's loopback.
        #[arg(long, value_name = "URL", value_parser = parse_builder)]
        builder: BuilderEndpoint,
        /// The image repository the build machine pushes to and this host
        /// pulls from, as `registry-host[:port]/path`, without a tag, over
        /// HTTPS and without credentials.
        #[arg(long, value_name = "REPOSITORY", value_parser = parse_repository)]
        repository: BuildRepository,
    },
    /// Go back to building images on this host's Docker Engine.
    ///
    /// Removes the build machine connected with `piquelctl builder connect`
    /// or through the API. Builds already running finish where they started,
    /// and images already pushed stay in its registry. While the
    /// configuration file's `[build]` sets one, this only removes the one
    /// stored. Needs `settings:manage`.
    Disconnect {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

/// Parses `--builder`.
fn parse_builder(value: &str) -> std::result::Result<BuilderEndpoint, String> {
    BuilderEndpoint::try_from(value.to_owned()).map_err(|error| error.to_string())
}

/// Parses `--repository`.
fn parse_repository(value: &str) -> std::result::Result<BuildRepository, String> {
    BuildRepository::try_from(value.to_owned()).map_err(str::to_owned)
}

impl BuilderCommand {
    /// Runs a `builder` command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::Status => console.emit(&client.build_machine().await?),
            Self::Check => {
                let check = client.check_builder().await?;
                console.emit(&check)?;
                if check.reachable {
                    return Ok(());
                }
                Err(CliError::new(
                    ErrorKind::Unhealthy,
                    "the build machine is unavailable. With system:read, run `piquelctl doctor` for the next step",
                ))
            }
            Self::Connect {
                builder,
                repository,
            } => {
                let remote = RemoteBuild::new(builder.clone(), repository.clone())
                    .map_err(|error| CliError::usage(error.to_string()))?;
                console.emit(&client.put_build_machine(&remote).await?)
            }
            Self::Disconnect { yes } => {
                console
                    .confirm(
                        *yes,
                        "Remove the saved build machine? A machine pinned in the configuration file stays active. Otherwise new builds run on this host.",
                    )
                    .await?;
                console.emit(&client.delete_build_machine().await?)
            }
        }
    }
}
