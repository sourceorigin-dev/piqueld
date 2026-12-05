//! `registry`: the logins application image pulls send to container registries.
//! A password comes from a hidden prompt or stdin, never a shell argument, and
//! is never shown.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::{Console, reports::report},
    support::read_hidden,
};
use clap::Subcommand;
use piqueld_client::{
    Client,
    system::{RegistryHost, RegistryLogin, RegistryUsername, SavedRegistryLogin},
};
use std::io::IsTerminal as _;

/// `piquelctl registry` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum RegistryCommand {
    /// List the registry logins application image pulls send, by registry host,
    /// with where each comes from: set with `registry set`, or the daemon's
    /// configuration file, which pins it.
    ///
    /// Passwords are never shown. Needs `system:read`. It is what
    /// `registry` alone shows.
    List,
    /// Set the login every application image pull from a registry sends, such
    /// as for a private image on `ghcr.io`. It applies to the next pull,
    /// without a restart.
    ///
    /// The password, or better an access token, comes from a hidden prompt,
    /// or from stdin with `--password-stdin`; never from an argument. It is
    /// stored encrypted. A login the daemon's configuration file sets can't
    /// be changed. Needs `settings:manage`.
    Set {
        /// The registry's host, as image references name it: `ghcr.io`,
        /// `registry.example.com:5000`, or `docker.io` for Docker Hub.
        host: RegistryHost,
        /// The registry user.
        #[arg(long, short)]
        username: RegistryUsername,
        /// Read the password from stdin instead of prompting for it, such
        /// as `echo "$TOKEN" | piquelctl registry set ghcr.io -u bot
        /// --password-stdin`.
        #[arg(long)]
        password_stdin: bool,
    },
    /// Delete a registry's login; pulls from it then go without one.
    ///
    /// A login the daemon's configuration file sets can't be deleted. Needs
    /// `settings:manage`.
    Delete {
        /// The registry's host, such as `ghcr.io`.
        host: RegistryHost,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

impl RegistryCommand {
    /// Runs a registry command; `None`, `registry` alone, lists the logins.
    pub(crate) async fn run(
        command: Option<&Self>,
        client: &Client,
        console: &mut Console,
    ) -> Result<()> {
        match command.unwrap_or(&Self::List) {
            Self::List => console.emit(&LoginsReport(&client.registry_logins().await?)),
            Self::Set {
                host,
                username,
                password_stdin,
            } => {
                let password = Self::password(console, *password_stdin).await?;
                let login = RegistryLogin {
                    username: username.clone(),
                    password,
                };
                let saved = client.put_registry_login(host, &login).await?;
                console.emit(&LoginsReport(std::slice::from_ref(&saved)))
            }
            Self::Delete { host, yes } => {
                console
                    .confirm(
                        *yes,
                        &format!("Delete the login for {host}? Pulls from it then go without one."),
                    )
                    .await?;
                client.delete_registry_login(host).await?;
                console.emit(&crate::output::reports::NameDeletionReport {
                    deleted: host.as_str(),
                })
            }
        }
    }

    /// Reads the password: from stdin with `--password-stdin`, otherwise
    /// from a hidden prompt, which needs a terminal.
    async fn password(console: &mut Console, from_stdin: bool) -> Result<String> {
        if !from_stdin && !std::io::stdin().is_terminal() {
            return Err(CliError::new(
                ErrorKind::Input,
                "stdin is not a terminal to prompt for the password on; pipe it with --password-stdin",
            ));
        }
        let limit = piqueld_client::system::MAX_PASSWORD_BYTES as u64;
        let password = read_hidden(console, "registry password", None, limit).await?;
        String::from_utf8(password).map_err(|error| {
            CliError::new(
                ErrorKind::Input,
                format!("the password must be UTF-8 text: {}", error.utf8_error()),
            )
        })
    }
}

/// Registry logins; JSON is the logins.
struct LoginsReport<'a>(&'a [SavedRegistryLogin]);
report!(LoginsReport<'_> as [SavedRegistryLogin] = 0, self, out, {
    if self.0.is_empty() {
        return out.line("No registry logins: images pull without one.");
    }
    for login in self.0 {
        out.label(
            login.host.as_str(),
            format_args!("{} ({})", login.username, login.source.label()),
        )?;
    }
    Ok(())
});
