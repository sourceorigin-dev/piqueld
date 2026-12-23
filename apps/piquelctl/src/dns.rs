//! `dns`: checking the DNS providers, the accounts piqueld stores, this
//! server's public addresses, and the ACME account.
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
    system::{
        AcmeSettings, DnsCredentials, DnsProviderName, DnsProviderRequest, OvhEndpoint,
        PublicAddressesRequest,
    },
};
use std::{io::IsTerminal, net::IpAddr, path::PathBuf};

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
    /// Show, preview and save this server's public addresses, which direct
    /// public routes' A and AAAA records point at.
    Addresses {
        /// The address operation to run.
        #[command(subcommand)]
        command: AddressesCommand,
    },
    /// Show and change the ACME account DNS-01 certificates are ordered
    /// with: its certificate authority and its contact email.
    Acme {
        /// The account operation to run.
        #[command(subcommand)]
        command: AcmeCommand,
    },
}

/// `piquelctl dns acme` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum AcmeCommand {
    /// Show the ACME account: its certificate authority's directory, its
    /// email, where each comes from, and how many certificates fail.
    ///
    /// Needs `system:read` or `settings:manage`.
    Show,
    /// Change the certificate authority or the account's email, after
    /// asking to confirm.
    ///
    /// piqueld opens the account with the certificate authority first: it
    /// updates the account it registered with that directory, or registers
    /// a new one, accepting the authority's terms of service. Nothing is
    /// saved unless that succeeds. Issued certificates stay, and renew with
    /// the new account when due. Options left out keep their values.
    /// Refused for a field the configuration file sets. Needs
    /// `settings:manage`.
    #[command(group(
        clap::ArgGroup::new("change")
            .required(true)
            .multiple(true)
            .args(["directory", "email", "no_email"])
    ))]
    Set {
        /// The certificate authority's ACME directory URL, which must be
        /// HTTPS, such as
        /// `https://acme-staging-v02.api.letsencrypt.org/directory`.
        #[arg(long, value_name = "URL")]
        directory: Option<String>,
        /// An email address the certificate authority may send expiry and
        /// policy notices to.
        #[arg(long, value_name = "ADDRESS", conflicts_with = "no_email")]
        email: Option<String>,
        /// Remove the account's email.
        #[arg(long)]
        no_email: bool,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
    /// Forget the saved ACME settings, after asking to confirm, so the
    /// configuration file's and the defaults apply: Let's Encrypt, without
    /// an email.
    ///
    /// piqueld opens that account first, as `set` does. Needs
    /// `settings:manage`.
    Reset {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

/// `piquelctl dns addresses` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum AddressesCommand {
    /// Show the public addresses, where they come from, and the addresses
    /// this server reaches the internet from, which piqueld suggests.
    ///
    /// piqueld reads the suggestions from this server's own routes and asks
    /// no outside service, so behind NAT or a load balancer the address the
    /// internet sees is another one. Needs `system:read` or
    /// `settings:manage`.
    Show,
    /// Preview what saving these addresses changes in each public hostname's
    /// DNS records, without saving them.
    ///
    /// Without addresses, checks that the records in place match the
    /// current ones. piqueld reads the records in zones of DNS providers that
    /// manage records and writes nothing. Needs `settings:manage`.
    Check {
        /// IPv4 and IPv6 addresses, such as `203.0.113.10 2001:db8::10`.
        addresses: Vec<IpAddr>,
    },
    /// Save the public addresses, after previewing what they change and
    /// asking to confirm.
    ///
    /// Managed A and AAAA records of direct public routes, and of the
    /// webhook and MCP hostnames, point at them within seconds; piqueld
    /// changes only the names it owns. Public traffic stays as it is.
    /// Refused while the configuration file sets `ingress.public_addresses`.
    /// Needs `settings:manage`.
    Set {
        /// IPv4 and IPv6 addresses, such as `203.0.113.10 2001:db8::10`.
        #[arg(required_unless_present = "none")]
        addresses: Vec<IpAddr>,
        /// Save no addresses: piqueld stops keeping the records current and
        /// leaves them as they are.
        #[arg(long, conflicts_with = "addresses")]
        none: bool,
        /// Skip the preview and the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
    /// Forget the saved public addresses, so none apply, after previewing
    /// what that changes and asking to confirm.
    ///
    /// piqueld stops keeping direct public routes' records current and
    /// leaves them as they are. Needs `settings:manage`.
    Reset {
        /// Skip the preview and the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

/// `piquelctl dns provider` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum ProviderCommand {
    /// List read-only providers from the configuration file and stored accounts.
    ///
    /// A stored account is unused while the file has a provider of its name.
    ///
    /// Credentials stay hidden. Needs `system:read` or `settings:manage`.
    List,
    /// Store a DNS provider account, or change one.
    ///
    /// `--cloudflare` or `--ovh` sets the account's credentials, read from
    /// the files you name or asked for on a terminal. Without either, the
    /// account keeps its credentials. piqueld checks new credentials with the
    /// provider first, and uses the account at once, without a restart.
    /// Refused for a name the configuration file sets. Needs `settings:manage`.
    Set(SetArgs),
    /// Delete a stored DNS provider account.
    ///
    /// piqueld stops using it at once. The DNS records it created stay in
    /// its zones. Deleting an account the configuration file overrides leaves
    /// the file's provider in use. Needs `settings:manage`.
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
            Self::Addresses { command } => command.run(client, console).await,
            Self::Acme { command } => command.run(client, console).await,
        }
    }
}

impl AcmeCommand {
    /// Runs an ACME command. `set` changes the settings in effect by the
    /// options given; `set` and `reset` ask to confirm unless `--yes`.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let saved = match self {
            Self::Show => return console.emit(&client.acme_account().await?),
            Self::Set {
                directory,
                email,
                no_email,
                yes,
            } => {
                let current = client.acme_account().await?.settings();
                let settings = AcmeSettings {
                    directory: directory.clone().or(current.directory),
                    email: if *no_email {
                        Some(String::new())
                    } else {
                        email.clone().or(current.email)
                    },
                };
                let contact = settings.email().map_or_else(
                    || "no email".to_owned(),
                    |email| format!("the email {email}"),
                );
                console
                    .confirm(
                        *yes,
                        &format!(
                            "Order certificates from {} with {contact}? piqueld opens the account with the certificate authority first.",
                            settings.directory()
                        ),
                    )
                    .await?;
                client.set_acme_account(&settings).await?
            }
            Self::Reset { yes } => {
                console
                    .confirm(
                        *yes,
                        "Forget the saved ACME settings? The configuration file's and the defaults apply: Let's Encrypt, without an email.",
                    )
                    .await?;
                client.reset_acme_account().await?
            }
        };
        console.emit(&saved)
    }
}

impl AddressesCommand {
    /// Runs an address command. `set` and `reset` show the preview of the
    /// addresses they leave and ask to confirm, unless `--yes`.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (addresses, yes) = match self {
            Self::Show => return console.emit(&client.public_dns().await?),
            Self::Check { addresses } => {
                let addresses = if addresses.is_empty() {
                    client.public_dns().await?.addresses
                } else {
                    addresses.clone()
                };
                let request = PublicAddressesRequest { addresses };
                return console.emit(&client.check_public_addresses(&request).await?);
            }
            Self::Set { addresses, yes, .. } => (Some(addresses.clone()), *yes),
            Self::Reset { yes } => (None, *yes),
        };
        let request = PublicAddressesRequest {
            addresses: addresses.clone().unwrap_or_default(),
        };
        if !yes {
            let preview = client.check_public_addresses(&request).await?;
            console.preview(&preview)?;
            console
                .confirm(false, &format!("{} Save them?", preview.summary()))
                .await?;
        }
        let saved = match addresses {
            Some(_) => client.set_public_addresses(&request).await?,
            None => client.reset_public_addresses().await?,
        };
        console.emit(&saved)
    }
}

impl ProviderCommand {
    /// Runs a provider command. Checks whether the daemon accepts changes
    /// and whether the account needs credentials before reading them.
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
                if stored.pins(&args.name) {
                    return Err(CliError::new(
                        ErrorKind::Conflict,
                        format!(
                            "DNS provider {} is set in the configuration file: change it there, or choose another name",
                            args.name
                        ),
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
                if !yes {
                    let effect = if client.dns_providers().await?.pins(name) {
                        "The provider in the configuration file stays in use."
                    } else {
                        "piqueld stops using it at once."
                    };
                    console
                        .confirm(
                            false,
                            &format!("Delete stored DNS provider {name:?}? {effect}"),
                        )
                        .await?;
                }
                client.delete_dns_provider(name.as_str()).await?;
                console.emit(&NameDeletionReport {
                    deleted: name.as_str(),
                })
            }
        }
    }
}
