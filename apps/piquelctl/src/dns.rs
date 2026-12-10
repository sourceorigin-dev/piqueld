//! `dns`: checking the DNS providers, and the accounts piqueld stores.
//! Credentials come from files or a terminal, never shell arguments or
//! output.
use crate::{
    cli::one_of,
    error::{CliError, ErrorKind, Result},
    output::{Console, reports::NameDeletionReport},
};
use clap::{Args, Subcommand};
use piqueld_client::{
    Client,
    system::{DnsCredentials, DnsProviderName, DnsProviderRequest, OvhEndpoint},
};
use std::{io::IsTerminal, path::PathBuf};

/// `piquelctl dns` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum DnsCommand {
    /// Check every DNS provider's credentials and zones now.
    ///
    /// The daemon otherwise checks them every hour. It reads the
    /// configuration file's credential files only when it starts, so restart
    /// it after changing one. Needs `system:operate`.
    Refresh,
    /// List, store and delete the DNS provider accounts piqueld stores.
    Provider {
        /// The account operation to run.
        #[command(subcommand)]
        command: ProviderCommand,
    },
}

/// `piquelctl dns provider` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum ProviderCommand {
    /// List the stored DNS provider accounts, without their credentials.
    ///
    /// Says so when the configuration file lists DNS providers, which piqueld
    /// uses instead. Needs `system:read` or `settings:manage`.
    List,
    /// Store a DNS provider account, or change one.
    ///
    /// `--cloudflare` or `--ovh` sets the account's credentials, read from
    /// the files you name or asked for on a terminal. Without either, the
    /// account keeps its credentials. piqueld checks new credentials with the
    /// provider first, and uses the account at once, without a restart.
    /// Refused while the configuration file lists DNS providers. Needs
    /// `settings:manage`.
    Set(SetArgs),
    /// Delete a stored DNS provider account.
    ///
    /// piqueld stops using it at once. The DNS records it created stay in
    /// its zones. Works while the configuration file lists DNS providers,
    /// to remove the credentials stored before. Needs `settings:manage`.
    Delete {
        /// Account name.
        name: DnsProviderName,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

/// Arguments of `dns provider set`: the account to store or change, and its
/// credentials.
#[derive(Debug, Args)]
pub(crate) struct SetArgs {
    /// Account name, such as `cloudflare`.
    name: DnsProviderName,
    /// Set Cloudflare credentials: an API token with Zone Read and DNS Edit.
    #[arg(long, conflicts_with = "ovh")]
    cloudflare: bool,
    /// Read the Cloudflare API token from this file.
    #[arg(long, value_name = "PATH", requires = "cloudflare")]
    api_token_file: Option<PathBuf>,
    /// Set OVH credentials, for an account in this region.
    #[arg(long, value_name = "ENDPOINT", value_parser = one_of!(OvhEndpoint::ALL))]
    ovh: Option<OvhEndpoint>,
    /// Read the OVH application key from this file.
    #[arg(long, value_name = "PATH", requires = "ovh")]
    application_key_file: Option<PathBuf>,
    /// Read the OVH application secret from this file.
    #[arg(long, value_name = "PATH", requires = "ovh")]
    application_secret_file: Option<PathBuf>,
    /// Read the OVH consumer key from this file.
    #[arg(long, value_name = "PATH", requires = "ovh")]
    consumer_key_file: Option<PathBuf>,
    /// Whether piqueld creates, updates and deletes routes' DNS records in
    /// the account's zones.
    ///
    /// A new account defaults to `false`, so its zones stay manual, and an
    /// existing one keeps its setting.
    #[arg(long, value_name = "BOOL")]
    manage_records: Option<bool>,
}

impl SetArgs {
    /// The credentials `--cloudflare` or `--ovh` sets, each value read from
    /// its file or asked for on a terminal; `None` without either. Piped
    /// standard input holds one value, so it can't stand in for more than
    /// one file.
    async fn credentials(&self, console: &mut Console) -> Result<Option<DnsCredentials>> {
        let files = if self.cloudflare {
            vec![self.api_token_file.as_ref()]
        } else if self.ovh.is_some() {
            vec![
                self.application_key_file.as_ref(),
                self.application_secret_file.as_ref(),
                self.consumer_key_file.as_ref(),
            ]
        } else {
            return Ok(None);
        };
        if files.iter().filter(|file| file.is_none()).count() > 1 && !std::io::stdin().is_terminal()
        {
            return Err(CliError::new(
                ErrorKind::Input,
                "standard input holds one credential: pass the others' files",
            ));
        }
        let credentials = match self.ovh {
            None => DnsCredentials::Cloudflare {
                api_token: console
                    .read_credential("API token", self.api_token_file.clone())
                    .await?,
            },
            Some(endpoint) => DnsCredentials::Ovh {
                endpoint,
                application_key: console
                    .read_credential("application key", self.application_key_file.clone())
                    .await?,
                application_secret: console
                    .read_credential("application secret", self.application_secret_file.clone())
                    .await?,
                consumer_key: console
                    .read_credential("consumer key", self.consumer_key_file.clone())
                    .await?,
            },
        };
        Ok(Some(credentials))
    }
}

impl DnsCommand {
    /// Runs a DNS command.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::Refresh => {
                let status = client.refresh_dns().await?;
                if status.providers.is_empty() {
                    console
                        .warning("no DNS providers: store one with `piquelctl dns provider set`")?;
                }
                console.emit(&status)
            }
            Self::Provider { command } => command.run(client, console).await,
        }
    }
}

impl ProviderCommand {
    /// Runs a provider command. `set` reads the stored accounts first, so
    /// it refuses before reading any credential while the configuration
    /// file pins the providers, or when a new account has none.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match self {
            Self::List => console.emit(&client.dns_providers().await?),
            Self::Set(args) => {
                let stored = client.dns_providers().await?;
                if stored.pinned {
                    return Err(CliError::new(
                        ErrorKind::Conflict,
                        "DNS providers are set in the configuration file, so piqueld can't store one: change `[[dns.providers]]` there",
                    ));
                }
                let exists = (stored.accounts.iter()).any(|account| account.name == args.name);
                if !exists && !args.cloudflare && args.ovh.is_none() {
                    return Err(CliError::new(
                        ErrorKind::Input,
                        "a new account needs --cloudflare or --ovh",
                    ));
                }
                let request = DnsProviderRequest {
                    credentials: args.credentials(console).await?,
                    manage_records: args.manage_records,
                };
                console.emit(
                    &client
                        .put_dns_provider(args.name.as_str(), &request)
                        .await?,
                )
            }
            Self::Delete { name, yes } => {
                console
                    .confirm(
                        *yes,
                        &format!("Delete DNS provider {name:?}? piqueld stops using it at once."),
                    )
                    .await?;
                client.delete_dns_provider(name.as_str()).await?;
                console.emit(&NameDeletionReport {
                    deleted: name.as_str(),
                })
            }
        }
    }
}
