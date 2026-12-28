//! `registry`: the logins application image pulls send to container
//! registries. A password comes from a file, a hidden prompt or stdin, never
//! a shell argument, and is never shown.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::{Console, reports::NameDeletionReport},
};
use clap::{Args, Subcommand};
use piqueld_client::{
    Client,
    system::{RegistryHost, RegistryLoginRequest, RegistryPassword, RegistryUsername},
};
use std::path::PathBuf;

/// `piquelctl registry` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum RegistryCommand {
    /// List the registry logins application image pulls send, the
    /// configuration file's first, never with their passwords.
    ///
    /// A host the file's `[[registries]]` sets is pinned: only the file
    /// changes it. Needs `system:read` or `settings:manage`.
    List,
    /// Store the login application image pulls from a registry send, such as
    /// for a private image on `ghcr.io`.
    ///
    /// The password, or better an access token, comes from --password-file,
    /// or from a hidden prompt on a terminal, or else from stdin, such as
    /// `echo "$TOKEN" | piquelctl registry set ghcr.io -u bot`. piqueld
    /// checks the login with the registry, stores it encrypted, and uses it
    /// for the next pulls and Swarm services, without a restart. Builds
    /// don't use it. Refused for a host the configuration file sets. Needs
    /// `settings:manage`.
    Set(SetArgs),
    /// Delete a stored registry login, after asking to confirm.
    ///
    /// Pulls from the registry then send none, or the configuration file's
    /// login if it sets the host. Needs `settings:manage`.
    Delete {
        /// The registry's host, such as `ghcr.io`.
        host: RegistryHost,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

/// Arguments of `piquelctl registry set`.
#[derive(Debug, Args)]
pub(crate) struct SetArgs {
    /// The registry's host, as image references name it: `ghcr.io`,
    /// `registry.example.com:5000`, or `docker.io` for Docker Hub.
    host: RegistryHost,
    /// The registry user.
    #[arg(long, short)]
    username: RegistryUsername,
    /// Read the password from this file.
    #[arg(long, value_name = "PATH", conflicts_with = "keep_password")]
    password_file: Option<PathBuf>,
    /// Keep the stored login's password, changing only its user.
    #[arg(long)]
    keep_password: bool,
}

impl RegistryCommand {
    /// Runs a registry command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::List => console.emit(&client.registry_logins().await?),
            Self::Set(args) => {
                let password = if args.keep_password {
                    None
                } else {
                    let limit = piqueld_core::registry::MAX_PASSWORD_BYTES as u64;
                    let file = args.password_file.clone();
                    let bytes = console
                        .read_hidden("registry password", file, limit)
                        .await?;
                    let text = String::from_utf8(bytes).map_err(|error| {
                        CliError::new(
                            ErrorKind::Input,
                            format!("the password must be UTF-8 text: {error}"),
                        )
                    })?;
                    Some(
                        RegistryPassword::parse(&text)
                            .map_err(|error| CliError::new(ErrorKind::Input, error.to_string()))?,
                    )
                };
                let request = RegistryLoginRequest {
                    username: args.username.clone(),
                    password,
                };
                console.emit(&client.put_registry_login(&args.host, &request).await?)
            }
            Self::Delete { host, yes } => {
                console
                    .confirm(
                        *yes,
                        &format!("Delete the stored login for {host}? Pulls from it then send none, or the configuration file's."),
                    )
                    .await?;
                client.delete_registry_login(host).await?;
                console.emit(&NameDeletionReport {
                    deleted: host.as_str(),
                })
            }
        }
    }
}
