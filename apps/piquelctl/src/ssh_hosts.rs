//! `ssh-hosts`: the hosts Git reaches repositories on over SSH with its own
//! key, and the host keys it trusts there.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::Console,
};
use clap::{Args, Subcommand};
use piqueld_client::{
    Client,
    system::{SettingSource, SshHost, SshHostKey, SshHostRequest},
};
use std::path::PathBuf;

/// `piquelctl ssh-hosts` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum SshHostsCommand {
    /// List the SSH hosts with their public keys and trusted host keys, the
    /// configuration file's first. Needs `system:read` or `settings:manage`.
    List,
    /// Print the keys a host presents now, with their fingerprints, without
    /// trusting them. Compare each fingerprint with the one the host's owner
    /// publishes before saving it with `set`. Needs `settings:manage`.
    Scan {
        /// The host, such as `github.com` or `git.example.com:2222`.
        host: SshHost,
    },
    /// Save a host: the host keys Git trusts there and the private key it
    /// signs in with.
    ///
    /// Without `--private-key-file`, the saved key is kept, or a new
    /// Ed25519 key is generated: grant the public key it prints read access
    /// to your repositories, such as a deploy key. Refused while the
    /// configuration file sets the host. Needs `settings:manage`.
    Set(SetArgs),
    /// Remove a saved host. Git then reaches it with the daemon user's
    /// `~/.ssh`. Needs `settings:manage`.
    Remove {
        /// The host to remove.
        host: SshHost,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
    /// List a repository's branches through the host's key, to check that
    /// it reads it. Needs `settings:manage`.
    Check {
        /// The host whose key to use.
        host: SshHost,
        /// An SSH URL of a repository on it, such as
        /// `git@github.com:example/notes.git`.
        repository: String,
    },
}

/// Arguments of `piquelctl ssh-hosts set`.
#[derive(Debug, Args)]
pub(crate) struct SetArgs {
    /// The host, such as `github.com` or `git.example.com:2222`.
    host: SshHost,
    /// Trust the host keys in this file, one a line, as `ssh-keyscan` prints
    /// them or `known_hosts` holds them.
    #[arg(long, value_name = "PATH")]
    host_keys_file: PathBuf,
    /// Sign in with the OpenSSH private key in this file, which has no
    /// passphrase.
    #[arg(long, value_name = "PATH")]
    private_key_file: Option<PathBuf>,
}

impl SshHostsCommand {
    /// Runs an SSH hosts command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::List => console.emit(&client.ssh_hosts().await?),
            Self::Scan { host } => console.emit(&client.scan_ssh_host(host).await?),
            Self::Set(args) => {
                let pinned = (client.ssh_hosts().await?.iter()).any(|saved| {
                    saved.host == args.host && saved.source == SettingSource::Configured
                });
                if pinned {
                    return Err(CliError::new(
                        ErrorKind::Conflict,
                        format!(
                            "{} is set in the configuration file: change `[[checkouts.ssh_hosts]]` there",
                            args.host
                        ),
                    ));
                }
                let text = tokio::fs::read_to_string(&args.host_keys_file)
                    .await
                    .map_err(|error| {
                        CliError::new(
                            ErrorKind::Input,
                            format!("read {}: {error}", args.host_keys_file.display()),
                        )
                    })?;
                let host_keys = SshHostKey::of_lines(&text).map_err(|error| {
                    CliError::new(
                        ErrorKind::Input,
                        format!("{}: {error}", args.host_keys_file.display()),
                    )
                })?;
                let private_key = match &args.private_key_file {
                    Some(file) => Some(
                        console
                            .read_credential("SSH private key", Some(file.clone()))
                            .await?,
                    ),
                    None => None,
                };
                let request = SshHostRequest {
                    host_keys,
                    private_key,
                };
                console.emit(&client.put_ssh_host(&args.host, &request).await?)
            }
            Self::Remove { host, yes } => {
                console
                    .confirm(
                        *yes,
                        &format!("Remove the saved SSH host {host} and its key?"),
                    )
                    .await?;
                client.delete_ssh_host(host).await?;
                console.info(format_args!("Removed {host}"))
            }
            Self::Check { host, repository } => {
                client.check_ssh_host(host, repository).await?;
                console.info(format_args!("{host}'s key reads {repository}"))
            }
        }
    }
}
