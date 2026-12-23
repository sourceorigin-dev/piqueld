//! `ssh-repositories`: the hosts Git reaches repositories on over SSH with its own
//! key, and the host keys it trusts there.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::Console,
};
use clap::{Args, Subcommand};
use piqueld_client::{
    Client,
    system::{SshHost, SshRepository, SshRepositoryRequest},
};
use std::path::PathBuf;

/// `piquelctl ssh-repositories` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum SshRepositoriesCommand {
    /// List SSH repositories with their public keys and trusted host keys, the
    /// configuration file's first. Needs `system:read` or `settings:manage`.
    List,
    /// Print the keys a host presents now, with their fingerprints, without
    /// trusting them. Compare each fingerprint with the one the host's owner
    /// publishes before saving it with `set`. Needs `settings:manage`.
    Scan {
        /// The host, such as `github.com` or `git.example.com:2222`.
        host: SshHost,
    },
    /// Save a repository. Omit --private-key-file to keep its key or
    /// generate an Ed25519 deploy key. Grant the public key read access.
    /// Omit --host-keys-file to reuse shared trust. Supplying it changes
    /// trust for all repositories on the host. Needs `settings:manage`.
    Set(SetArgs),
    /// Remove a saved deploy key. Configured keys stay active. Needs `settings:manage`.
    Remove {
        /// SSH repository URL.
        repository: SshRepository,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
    /// Check read access with the repository's deploy key. Needs `settings:manage`.
    Check {
        /// SSH repository URL.
        repository: SshRepository,
    },
}

/// Arguments of `piquelctl ssh-repositories set`.
#[derive(Debug, Args)]
pub(crate) struct SetArgs {
    /// SSH repository URL, such as `git@github.com:example/notes.git`.
    repository: SshRepository,
    /// Trust the host keys in this file, one a line, as `ssh-keyscan` prints
    /// them or `known_hosts` holds them.
    #[arg(long, value_name = "PATH")]
    host_keys_file: Option<PathBuf>,
    /// Sign in with the OpenSSH private key in this file, which has no
    /// passphrase.
    #[arg(long, value_name = "PATH")]
    private_key_file: Option<PathBuf>,
}

impl SshRepositoriesCommand {
    /// Runs an SSH repository command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::List => console.emit(&client.ssh_repositories().await?),
            Self::Scan { host } => console.emit(&client.scan_ssh_host(host).await?),
            Self::Set(args) => {
                let host_keys = if let Some(file) = &args.host_keys_file {
                    let text = tokio::fs::read_to_string(file).await.map_err(|error| {
                        CliError::new(
                            ErrorKind::Input,
                            format!("read {}: {error}", file.display()),
                        )
                    })?;
                    Some(args.repository.host().host_keys(&text).map_err(|error| {
                        CliError::new(ErrorKind::Input, format!("{}: {error}", file.display()))
                    })?)
                } else {
                    None
                };
                let private_key = match &args.private_key_file {
                    Some(file) => Some(
                        console
                            .read_credential("SSH private key", Some(file.clone()))
                            .await?,
                    ),
                    None => None,
                };
                let request = SshRepositoryRequest {
                    host_keys,
                    private_key,
                };
                console.emit(
                    &client
                        .put_ssh_repository(&args.repository, &request)
                        .await?,
                )
            }
            Self::Remove { repository, yes } => {
                console
                    .confirm(
                        *yes,
                        &format!("Remove the saved deploy key for {repository}?"),
                    )
                    .await?;
                client.delete_ssh_repository(repository).await?;
                console.info(format_args!("Removed {repository}"))
            }
            Self::Check { repository } => {
                client.check_ssh_repository(repository).await?;
                console.info(format_args!("The deploy key reads {repository}"))
            }
        }
    }
}
