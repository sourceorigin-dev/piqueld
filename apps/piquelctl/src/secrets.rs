//! Secret values come from a file or stdin, never shell arguments or output.
use crate::{
    commands::resolve_application,
    deployments::Target,
    environments::{EnvironmentArgs, NamedEnvironment},
    error::{CliError, ErrorKind, Result},
    output::{
        Console,
        reports::{NameDeletionReport, StoredSecretReport, StoredSecretsReport},
    },
};
use clap::{Args, Subcommand};
use piqueld_client::{
    ApplicationView, Client, EnvironmentAccess, MAX_SECRET_VALUE_BYTES, SecretAccess,
    auth::SensitiveAction,
};
use std::path::PathBuf;

/// `piquelctl app secret` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum SecretAction {
    /// List the application's stored secrets and who may mount them.
    ///
    /// It shows each secret's version, never its value.
    List,
    /// Create or replace a stored secret.
    ///
    /// The value, of 1 to 512000 bytes, comes from a file or standard input,
    /// never from an argument. Running services keep their value until the
    /// next deployment. A new secret may be mounted by every environment and no
    /// preview, unless you set its access. Needs `secrets:write`.
    Set {
        /// Secret name.
        name: String,
        /// Read the value from this file.
        #[arg(
            long,
            value_name = "PATH",
            conflicts_with = "stdin",
            required_unless_present = "stdin"
        )]
        file: Option<PathBuf>,
        /// Read the value from standard input, dropping one trailing newline. A
        /// terminal asks for it without echo.
        #[arg(long, conflicts_with = "file")]
        stdin: bool,
        /// Which environments and previews may mount the secret.
        #[command(flatten)]
        access: AccessFlags,
        /// Fail unless the secret is at this generation; `0` requires that it
        /// doesn't exist.
        ///
        /// Defaults to the generation it inspects, or `0` for a new secret.
        #[arg(long, value_name = "GENERATION", value_parser = clap::value_parser!(i64).range(0..))]
        expected_generation: Option<i64>,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
    /// Change which environments, and whether previews, may mount a stored secret.
    ///
    /// Options you omit keep the current access. Deployments that mount a
    /// secret they may no longer use fail with `secret_access_denied`; running
    /// ones keep their value. Needs `secrets:write`.
    Access {
        /// Secret name.
        name: String,
        /// Which environments and previews may mount the secret.
        #[command(flatten)]
        access: AccessFlags,
    },
    /// Delete a stored secret and the Docker secrets made from it.
    ///
    /// It fails while any environment's configuration or deployment still uses
    /// the secret. Needs `secrets:write`.
    Delete(SecretChange),
}

/// Arguments of `app secret delete`: the secret, and how the deletion is
/// checked and confirmed.
#[derive(Debug, Args)]
pub(crate) struct SecretChange {
    /// Secret name.
    name: String,
    /// Fail unless the secret is at this generation.
    ///
    /// Defaults to the generation it inspects.
    #[arg(long, value_name = "GENERATION", value_parser = clap::value_parser!(i64).range(1..))]
    expected_generation: Option<i64>,
    /// Skip the confirmation prompt.
    #[arg(long, short)]
    yes: bool,
}

impl SecretChange {
    /// `--expected-generation`, else the `current` generation of the secret,
    /// which must exist.
    fn generation(&self, current: Option<i64>) -> Result<i64> {
        self.expected_generation
            .or(current)
            .ok_or_else(|| CliError::new(ErrorKind::Input, "secret does not exist"))
    }
}

/// Which environments, and whether previews, may mount a secret.
#[derive(Debug, Args)]
pub(crate) struct AccessFlags {
    /// Let only these environments mount the secret: comma-separated names or
    /// IDs, or `''` for none.
    #[arg(long, value_delimiter = ',', conflicts_with = "all_environments")]
    environments: Option<Vec<String>>,
    /// Let every environment mount the secret, including ones created later.
    ///
    /// It never includes previews.
    #[arg(long)]
    all_environments: bool,
    /// Let previews mount the secret.
    #[arg(long, conflicts_with = "no_previews")]
    previews: bool,
    /// Stop previews from mounting the secret.
    #[arg(long)]
    no_previews: bool,
}

impl AccessFlags {
    /// `current` access with the flags applied, or `None` when no flag is set.
    /// Environment names resolve to IDs, so renames keep their access.
    fn apply(
        &self,
        current: Option<&SecretAccess>,
        application: &ApplicationView,
    ) -> Result<Option<SecretAccess>> {
        if self.environments.is_none()
            && !self.all_environments
            && !self.previews
            && !self.no_previews
        {
            return Ok(None);
        }
        let mut access = current.cloned().unwrap_or_default();
        if let Some(environments) = &self.environments {
            access.environments = EnvironmentAccess::Only(
                environments
                    .iter()
                    .filter(|environment| !environment.is_empty())
                    .map(|environment| {
                        application
                            .environment(environment)
                            .map(|environment| environment.id.clone())
                            .ok_or_else(|| {
                                CliError::new(
                                    ErrorKind::Input,
                                    format!("environment {environment:?} was not found"),
                                )
                            })
                    })
                    .collect::<Result<_>>()?,
            );
        }
        if self.all_environments {
            access.environments = EnvironmentAccess::All;
        }
        if self.previews || self.no_previews {
            access.previews = self.previews;
        }
        Ok(Some(access))
    }
}

impl SecretAction {
    /// Runs a secret action on `application`'s store. Current metadata is
    /// fetched first so `set` and `delete` can default the expected generation
    /// (`0` creates a new secret; deleting an unknown secret fails), and access
    /// flags apply to the current access list. Values are read only after
    /// confirmation.
    pub(crate) async fn run(
        &self,
        client: &Client,
        console: &mut Console,
        application: &str,
    ) -> Result<()> {
        let application = resolve_application(client, application).await?;
        let id = application.application.id().as_str();
        let name_of_application = application.application.metadata().name.as_str();
        let stored = client.stored_secrets(id).await?;
        let current = |name: &str| stored.iter().find(|secret| secret.metadata.name == name);
        let environments = &application.environments;
        match self {
            Self::List => console.emit(&StoredSecretsReport {
                secrets: &stored,
                environments,
            })?,
            Self::Set {
                name,
                file,
                stdin: _,
                access,
                expected_generation,
                yes,
            } => {
                let existing = current(name);
                let generation = expected_generation
                    .unwrap_or_else(|| existing.map_or(0, |s| s.metadata.generation));
                let access = access.apply(existing.map(|s| &s.access), &application)?;
                let shown = access
                    .as_ref()
                    .or(existing.map(|s| &s.access))
                    .cloned()
                    .unwrap_or_default()
                    .describe(environments);
                console
                    .confirm(
                        *yes,
                        &format!(
                            "Set secret {name:?} of {name_of_application:?}, mountable by {shown}? Takes effect on a later Deploy."
                        ),
                    )
                    .await?;
                let value = console
                    .read_hidden("secret value", file.clone(), MAX_SECRET_VALUE_BYTES as u64)
                    .await?;
                if value.is_empty() || value.len() > MAX_SECRET_VALUE_BYTES {
                    return Err(CliError::new(
                        ErrorKind::Input,
                        format!("secret must contain 1–{MAX_SECRET_VALUE_BYTES} bytes"),
                    ));
                }
                let expected = access.as_ref().and(existing.map(|s| &s.access));
                let secret = client
                    .put_stored_secret(id, name, generation, value, access.as_ref(), expected)
                    .await?;
                console.emit(&StoredSecretReport {
                    secret: &secret,
                    environments,
                })?;
            }
            Self::Access { name, access } => {
                let existing = current(name)
                    .ok_or_else(|| CliError::new(ErrorKind::Input, "secret does not exist"))?;
                let access = access
                    .apply(Some(&existing.access), &application)?
                    .ok_or_else(|| {
                        CliError::new(
                            ErrorKind::Input,
                            "supply --environments, --all-environments, --previews or --no-previews",
                        )
                    })?;
                let secret = client
                    .set_secret_access(id, name, &access, Some(&existing.access))
                    .await?;
                console.emit(&StoredSecretReport {
                    secret: &secret,
                    environments,
                })?;
            }
            Self::Delete(change) => {
                let name = &change.name;
                let generation = change.generation(current(name).map(|s| s.metadata.generation))?;
                console
                    .confirm(
                        change.yes,
                        &format!(
                            "Delete secret {name:?} of {name_of_application:?} from every environment?"
                        ),
                    )
                    .await?;
                client.delete_stored_secret(id, name, generation).await?;
                console.emit(&NameDeletionReport { deleted: name })?;
            }
        }
        Ok(())
    }
}

/// `piquelctl env secret` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum GeneratedSecretAction {
    /// List the environment's generated secrets.
    ///
    /// It shows each secret's version, never its value.
    List(EnvironmentArgs),
    /// Generate a new value for a generated secret.
    ///
    /// Use it to rotate a value, or to replace one that `secrets recover-key`
    /// discarded. The next deployment uses it; running services keep theirs
    /// until then. Needs `secrets:write`.
    Regenerate(GeneratedSecretChange),
    /// Delete a generated secret that nothing uses.
    ///
    /// It fails while the configuration or a deployment still uses the secret.
    /// A later deployment that mounts it generates a new value. Needs
    /// `secrets:write`.
    Delete(GeneratedSecretChange),
}

/// Arguments of `env secret regenerate` and `delete`: the environment, and the
/// secret.
#[derive(Debug, Args)]
pub(crate) struct GeneratedSecretChange {
    /// The environment the secret belongs to.
    #[command(flatten)]
    target: NamedEnvironment,
    /// The secret, and how the change is checked and confirmed.
    #[command(flatten)]
    change: SecretChange,
}

impl GeneratedSecretAction {
    /// Runs a generated-secret action: `list` for the named environment of
    /// the application, or its only one; the others for the named one.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (application, environment) = match self {
            Self::List(target) => target.resolve(client).await?,
            Self::Regenerate(change) | Self::Delete(change) => {
                change.target.resolve(client).await?
            }
        };
        let id = environment.id.as_str();
        let metadata = client.secrets(id).await?;
        let (verb, change) = match self {
            Self::List(_) => return console.emit(&metadata),
            Self::Regenerate(change) => ("Regenerate", &change.change),
            Self::Delete(change) => ("Delete", &change.change),
        };
        let name = &change.name;
        let current = metadata.iter().find(|secret| secret.name == *name);
        let generation = change.generation(current.map(|secret| secret.generation))?;
        console
            .confirm(
                change.yes,
                &format!(
                    "{verb} generated secret {name:?} of {:?} in environment {:?}?",
                    application.application.metadata().name,
                    environment.name.as_str()
                ),
            )
            .await?;
        if let Self::Regenerate(_) = self {
            console.emit(&client.regenerate_secret(id, name, generation).await?)
        } else {
            client.delete_secret(id, name, generation).await?;
            console.emit(&NameDeletionReport { deleted: name })
        }
    }
}

/// `piquelctl secrets` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum KeyAction {
    /// Recover from a lost secret key by discarding every value it encrypted.
    ///
    /// Use only if `secrets.key` is lost with no backup. Discards stored and
    /// generated secrets for ALL applications and environments, stored notification
    /// destinations, saved SSH repositories and their private keys, stored DNS providers
    /// and Cloudflare Tunnel credentials. Deletes the saved telemetry collector
    /// if it has encrypted headers, and the push relay registration, so its phone
    /// subscriptions stop working.
    /// Disconnects the saved GitHub App and stored Tailscale Services OAuth client.
    /// File settings and public route mode stay unchanged. Restore values and
    /// integrations before deploying again. Requires `system:operate` and asks
    /// for browser confirmation if your passkey sign-in is over 2 minutes old.
    RecoverKey {
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

impl KeyAction {
    /// Discards every stored secret value after printing the scope and confirming.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let Self::RecoverKey { yes } = self;
        let message = "Discard stored and generated secret values for ALL applications and environments, delete stored notification destinations, saved SSH repositories and their private keys, stored DNS providers, any saved telemetry collector with encrypted headers and stored Cloudflare Tunnel credentials, disconnect the saved GitHub App and stored Tailscale Services OAuth client, and delete the push relay registration, so its phone subscriptions stop working? Public route mode stays unchanged. Running services keep their Docker secrets. Restore values and integrations before deploying again.";
        console.warning(message)?;
        console.confirm(*yes, message).await?;
        let action = SensitiveAction::RecoverSecretKey;
        let recovery =
            crate::auth::confirmed(client, console, action, || client.recover_secret_key()).await?;
        console.emit(&recovery)
    }
}
