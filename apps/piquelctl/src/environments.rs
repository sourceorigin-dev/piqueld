//! `piquelctl env`: an application's environments, plus the environment
//! selection and runtime commands shared with `app deploy`, `app reconcile`,
//! `app stop`, `app start`, and `app logs`.
use crate::{
    cli::{Cli, DeletionFlags, DeployOverrides, LogArgs, OperationFlags, expected_generation},
    commands::{Wait, finish_operation, resolve_application},
    deployments::{
        AttemptsArgs, HistoryArgs, RestoreArgs, Target, UrlArgs, WaitArgs, latest_deployment,
    },
    editing::{EditFlags, on_off, visibility},
    error::{CliError, ErrorKind, ErrorReport, Result},
    output::{
        Console, TaskOutcome,
        reports::{DeletionReport, EnvironmentRow, EnvironmentShowReport, Named, PromotionReport},
    },
    support::{MAX_POLL_INTERVAL, POLL_INTERVAL, STREAM_IDLE, join_or, retry_transport},
};
use clap::{Args, Subcommand, ValueEnum};
use piqueld_client::{
    ApplicationView, Client, ClientError, CreateEnvironmentRequest, EnvironmentBranchRequest,
    EnvironmentRequest, EnvironmentSourceRequest, EnvironmentStatusView, EnvironmentView, LogTime,
    Operation, PromoteRequest, Rollback, RuntimeHealth, Visibility, edit::ApplicationEdit,
    environments::LogRecordStream,
};
use piqueld_core::wait;

/// `piquelctl env` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum EnvCommand {
    /// List an application's environments and their status.
    ///
    /// Previews are not listed; use `preview list` for them.
    List {
        /// Application name or stable ID.
        application: String,
    },
    /// Add an environment to an application.
    ///
    /// Nothing is deployed until you run `env deploy`, or `env promote` for a
    /// promoted environment. The environment deploys the application's saved
    /// manifest or, when the application is repository-backed, the manifest
    /// on its own branch.
    ///
    /// You can't create an environment that the saved manifest has a
    /// `[spec.environments.<name>]` block for: saving the manifest creates it.
    Create(CreateArgs),
    /// Make an environment receive releases promoted from another one, or
    /// build its own source again.
    ///
    /// Nothing is deployed. A promoted environment never builds: it deploys
    /// what `env promote` sends it. When the saved manifest sets the
    /// environment's `promote_from`, `branch`, `commit` or `sync`, change it
    /// there instead.
    Source(SourceArgs),
    /// Deploy a release into a promoted environment without building it.
    ///
    /// By default, it deploys the release of the source environment's current
    /// deployment, which must have succeeded and be healthy now. The command
    /// asks for confirmation and waits for the deployment.
    Promote(PromoteArgs),
    /// Point an environment at another branch of the manifest repository, or
    /// pin or unpin its commit.
    ///
    /// Only for repository-backed applications. Nothing is deployed: the
    /// environment's next deployment fetches the manifest from the new branch
    /// or commit. A promoted environment has no branch; use `env source
    /// --tracking` first. When the saved manifest sets the environment's
    /// `branch`, `commit`, `promote_from` or `sync`, change it there instead.
    Branch(BranchArgs),
    /// Choose whether pushes to an environment's branch deploy it.
    ///
    /// This applies while the application's repository syncs (`app repository
    /// sync`). An environment that opts in deploys again whenever its branch
    /// moves past the head of its last deployment; one never deployed starts
    /// following from its first deployment. A pinned commit never follows
    /// pushes. When the saved manifest sets the environment's `sync`,
    /// `branch`, `commit` or `promote_from`, change it there instead. Opting
    /// in while the repository syncs needs the `apps:deploy` permission too.
    Sync(SyncArgs),
    /// Grant an environment the daemon's telemetry, or revoke it.
    ///
    /// The receiving service of a granted environment, marked with `app
    /// service telemetry`, gets the traces, metrics and logs of every
    /// application. Revoking stops the export at once. Either way, the daemon
    /// mounts or unmounts the telemetry socket within seconds, which restarts
    /// the service; nothing is deployed. Both need the `telemetry:grant`
    /// permission. Previews are never granted.
    Telemetry(TelemetryArgs),
    /// Grant an environment host TCP ports, replacing those it had.
    ///
    /// Its services publish each granted port they declare with `app service
    /// ports`, on every address of the host: to the internet, unless a
    /// firewall stops it. Without ports, every port is revoked. The daemon
    /// publishes or withdraws them within seconds, which restarts the
    /// services involved; nothing is deployed, unless revoking frees a port
    /// the latest deployment failed on, which retries it. A port belongs to one
    /// environment at a time, and 80, 443, 2377 and 7946 are reserved. Needs
    /// the `ports:publish` permission. Previews are never granted ports.
    Ports(PortsArgs),
    /// Show one environment, the manifest it deploys, and its status.
    Show(EnvironmentArgs),
    /// Cap the visibility of an environment's routes in the saved manifest.
    ///
    /// Each route gets the stricter of its own visibility and this cap. The
    /// cap is saved in the environment's `[spec.environments.<name>]` block.
    /// `private` adds the block when the manifest has none for the
    /// environment; `public`, which is no cap, only changes an existing one.
    Visibility(VisibilityArgs),
    /// Choose what happens when an environment's rollout fails.
    ///
    /// A rollout fails when Docker pauses a service update because a new
    /// container failed within its monitor window, when a service the rollout
    /// waits for doesn't become ready within the convergence timeout, or when
    /// a host port it would publish is in use. With `automatic`, piqueld then
    /// restores the environment's last successful deployment, like
    /// `env restore`; with `manual`, the environment stays degraded until you
    /// deploy or restore, or, for a busy port, until piqueld retries once it
    /// is free. `default` is automatic for promoted environments and
    /// manual for the others. The setting is saved in the environment's
    /// `[spec.environments.<name>]` block. Data is never reverted.
    Rollback(RollbackArgs),
    /// Rename an environment: delete it and create it again under the new name.
    ///
    /// After confirmation, the environment is deleted with its services,
    /// secrets, including generated ones, and deployment history, and its
    /// volumes are detached and kept. An environment with the new name takes
    /// its place, deploying from the same source, not deployed: deploy it
    /// next. When the saved manifest declares the environment, its
    /// `[spec.environments.<name>]` block moves to the new name. Renaming a
    /// declared environment of a repository-backed application fails: rename
    /// its block in the repository instead. Needs `apps:delete`.
    Rename(RenameArgs),
    /// Delete an environment, keeping its named volumes.
    ///
    /// The command removes the environment's services and network, after
    /// confirmation, and waits until it is gone. To delete an environment
    /// that the saved manifest declares, remove its `[spec.environments.<name>]`
    /// block first.
    Delete(DeleteArgs),
    /// Deploy an environment from its source.
    ///
    /// For a repository-backed application, it fetches the manifest from the
    /// environment's branch, or from `--branch` or `--commit` for this
    /// deployment only. Otherwise, it deploys the saved manifest. The command
    /// asks for confirmation and waits for the deployment. Promoted
    /// environments deploy with `env promote` instead.
    Deploy {
        /// The environment to deploy.
        #[command(flatten)]
        target: EnvironmentArgs,
        /// How to confirm, check and wait for the deployment.
        #[command(flatten)]
        flags: OperationFlags,
        /// What to override in this deployment.
        #[command(flatten)]
        overrides: DeployOverrides,
    },
    /// Retry an environment's latest operation with the inputs it was given.
    ///
    /// If the operation is still in progress, the command waits for it
    /// instead of starting it again. A stopped environment starts.
    Reconcile {
        /// The environment to reconcile.
        #[command(flatten)]
        target: EnvironmentArgs,
        /// How to confirm, check and wait for the operation.
        #[command(flatten)]
        flags: OperationFlags,
    },
    /// Stop an environment, keeping its configuration, volumes and secrets.
    ///
    /// Its routes are withdrawn and its services scale to zero. It stays
    /// stopped until `env start`, `env reconcile`, a deployment, a restore or a promotion
    /// into it; pushes don't deploy it meanwhile. The command asks for
    /// confirmation and waits until its services have stopped. Previews are
    /// deleted instead.
    Stop {
        /// The environment to stop.
        #[command(flatten)]
        target: EnvironmentArgs,
        /// How to confirm, check and wait for the operation.
        #[command(flatten)]
        flags: OperationFlags,
    },
    /// Start a stopped environment again.
    ///
    /// Its services run their replicas again and its routes are served. Like
    /// `env reconcile`, it retries the latest operation with the inputs it was
    /// given, or waits for it while it is in progress.
    Start {
        /// The environment to start.
        #[command(flatten)]
        target: EnvironmentArgs,
        /// How to confirm, check and wait for the operation.
        #[command(flatten)]
        flags: OperationFlags,
    },
    /// List, regenerate, or delete an environment's generated secrets.
    Secret {
        /// The generated secret operation to run.
        #[command(subcommand)]
        action: crate::secrets::GeneratedSecretAction,
    },
    /// Print the most recent lines of an environment's Docker logs.
    Logs {
        /// The environment whose logs to print.
        #[command(flatten)]
        target: EnvironmentArgs,
        /// Which logs to show.
        #[command(flatten)]
        window: LogArgs,
    },
    /// List an environment's deployments, newest first: each one's outcome,
    /// where it came from, and its release.
    History(HistoryArgs<EnvironmentArgs>),
    /// List the attempts of one of an environment's deployments, newest first: each
    /// try at rolling it out, how it ended, and when it last changed.
    ///
    /// The attempt running now leads until its outcome is recorded. Without
    /// `--deployment`, it lists the latest deployment's attempts.
    Attempts(AttemptsArgs<EnvironmentArgs>),
    /// Deploy an earlier, succeeded deployment again exactly as it ran: its
    /// rendered manifest, images and pinned secret versions. Jobs don't run,
    /// and volume contents and migrations stay as they are.
    ///
    /// Restoring the last successful deployment while a newer one rolls out
    /// stops that rollout and returns the environment to it.
    Restore(RestoreArgs<NamedEnvironment>),
    /// Wait until a deployment of an environment is ready.
    ///
    /// The command never follows a newer deployment. It exits with code 3 if
    /// a newer deployment or the environment's deletion supersedes it, 5 if
    /// it fails, and 4 after `--wait-timeout`, 15 minutes by default.
    Wait(WaitArgs<EnvironmentArgs>),
    /// Print the URLs of an environment's routes, and whether each is ready.
    Url(UrlArgs<EnvironmentArgs>),
    /// Show how many people visit an environment, and the requests its
    /// routes served, over a time window.
    ///
    /// The gateway counts the requests each route that proxies to a service
    /// serves: visitors, page views, requests and errors, the most viewed
    /// pages and the sites that link to them. Bots count as requests, never
    /// as visitors or page views. piqueld keeps hourly totals, never the
    /// requests themselves. Points are hourly for windows of up to two
    /// days, daily beyond. Needs the `logs:read` permission.
    Traffic(crate::traffic::TrafficArgs),
}

/// An application and, when it has several, one of its environments.
#[derive(Debug, Args)]
pub(crate) struct EnvironmentArgs {
    /// Application name or stable ID.
    pub(crate) application: String,
    /// Environment name or stable ID. You can omit it when the application
    /// has exactly one environment.
    pub(crate) environment: Option<String>,
}

/// An application and one of its environments, both named.
#[derive(Debug, Args)]
pub(crate) struct NamedEnvironment {
    /// Application name or stable ID.
    application: String,
    /// Environment name or stable ID.
    environment: String,
}

/// How a change to an environment is checked against the generation, confirmed
/// and forced.
#[derive(Debug, Args)]
pub(crate) struct ChangeFlags {
    /// Change the environment only if the application's generation is still
    /// `GENERATION`. By default, it must still be the generation the command
    /// read, so a concurrent change fails the command.
    #[arg(long, value_name = "GENERATION")]
    expected_generation: Option<u64>,
    /// Skip the confirmation prompt. You need it when not on a terminal.
    #[arg(long, short)]
    yes: bool,
    /// Change the environment even if the application changed since the
    /// command read it. It still asks for confirmation.
    #[arg(long, conflicts_with = "expected_generation")]
    force: bool,
}

impl ChangeFlags {
    /// The inspected revision a change is conditioned on, unless forced.
    fn expected(&self, application: &ApplicationView) -> Option<u64> {
        expected_generation(self.force, self.expected_generation, application.generation)
    }
}

impl EnvCommand {
    /// Runs an `env` subcommand.
    pub(crate) async fn run(
        &self,
        cli: &Cli,
        client: &Client,
        console: &mut Console,
    ) -> Result<()> {
        match self {
            Self::List { application } => cli.list_environments(client, console, application).await,
            Self::Create(args) => args.run(client, console).await,
            Self::Source(args) => args.run(client, console).await,
            Self::Promote(args) => args.run(client, console).await,
            Self::Branch(args) => args.run(client, console).await,
            Self::Sync(args) => args.run(client, console).await,
            Self::Telemetry(args) => args.run(client, console).await,
            Self::Ports(args) => args.run(client, console).await,
            Self::Show(target) => show(client, console, target).await,
            Self::Visibility(args) => args.run(client, console).await,
            Self::Rollback(args) => args.run(client, console).await,
            Self::Secret { action } => action.run(client, console).await,
            Self::Rename(args) => args.run(client, console).await,
            Self::Delete(args) => args.run(client, console).await,
            Self::Deploy {
                target,
                flags,
                overrides,
            } => {
                let (application, environment) = target.resolve(client).await?;
                deploy(
                    client,
                    console,
                    &application,
                    &environment,
                    flags,
                    overrides,
                )
                .await
            }
            Self::Reconcile { target, flags } => {
                Lifecycle::Reconcile
                    .run_on(client, console, target, flags)
                    .await
            }
            Self::Stop { target, flags } => {
                Lifecycle::Stop.run_on(client, console, target, flags).await
            }
            Self::Start { target, flags } => {
                Lifecycle::Start
                    .run_on(client, console, target, flags)
                    .await
            }
            Self::Logs { target, window } => {
                console
                    .logs(client, &target.resolve(client).await?.1, window)
                    .await
            }
            Self::History(args) => args.run(console, client).await,
            Self::Attempts(args) => args.run(console, client).await,
            Self::Restore(args) => args.run(console, client).await,
            Self::Wait(args) => args.run(console, client).await,
            Self::Url(args) => args.run(console, client).await,
            Self::Traffic(args) => args.run(client, console).await,
        }
    }
}

/// Arguments of `env sync`: the environment, and whether it follows its branch.
#[derive(Debug, Args)]
pub(crate) struct SyncArgs {
    /// The environment to change.
    #[command(flatten)]
    target: NamedEnvironment,
    /// `on` deploys the environment when its branch moves; `off` deploys it
    /// only when you ask.
    #[arg(value_name = "on|off", action = clap::ArgAction::Set, value_parser = on_off())]
    enabled: bool,
}

impl SyncArgs {
    /// Opts the environment in or out of its application's sync.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (application, environment) = self.target.resolve(client).await?;
        let id = environment.id.as_str();
        let environment = retry_transport(|| client.set_environment_sync(id, self.enabled)).await?;
        console.emit(&Named::new(&environment, &application))
    }
}

/// Arguments of `env telemetry`: the environment, and whether it receives
/// telemetry.
#[derive(Debug, Args)]
pub(crate) struct TelemetryArgs {
    /// The environment to change.
    #[command(flatten)]
    target: NamedEnvironment,
    /// `on` grants the environment every application's telemetry; `off`
    /// revokes it.
    #[arg(value_name = "on|off", action = clap::ArgAction::Set, value_parser = on_off())]
    granted: bool,
}

impl TelemetryArgs {
    /// Grants or revokes the environment's telemetry.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (application, environment) = self.target.resolve(client).await?;
        let id = environment.id.as_str();
        let environment =
            retry_transport(|| client.set_environment_telemetry(id, self.granted)).await?;
        console.emit(&Named::new(&environment, &application))
    }
}

/// Arguments of `env ports`: the environment, and the host ports it is
/// granted.
#[derive(Debug, Args)]
pub(crate) struct PortsArgs {
    /// The environment to change.
    #[command(flatten)]
    target: NamedEnvironment,
    /// Host TCP ports to grant, from 1 to 65535, such as `25 465 587 993`.
    /// Without any, every port is revoked.
    #[arg(value_name = "PORT")]
    ports: Vec<std::num::NonZeroU16>,
}

impl PortsArgs {
    /// Grants the environment exactly the given ports.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (application, environment) = self.target.resolve(client).await?;
        let id = environment.id.as_str();
        let ports = self
            .ports
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        let environment =
            retry_transport(|| client.set_environment_ports(id, ports.clone())).await?;
        console.emit(&Named::new(&environment, &application))
    }
}

/// Arguments of `env visibility`: the environment, and its visibility ceiling.
#[derive(Debug, Args)]
pub(crate) struct VisibilityArgs {
    /// The environment to change.
    #[command(flatten)]
    target: NamedEnvironment,
    /// The strictest visibility the environment's routes get. `private` keeps
    /// every route on the tailnet; `public`, the default, restricts nothing.
    #[arg(value_parser = visibility())]
    visibility: Visibility,
    /// How to check, confirm and save the edit.
    #[command(flatten)]
    flags: EditFlags,
}

impl VisibilityArgs {
    /// Saves the environment's visibility ceiling in
    /// `[spec.environments.<name>]`, addressing it by name or ID.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (application, environment) = self.target.resolve(client).await?;
        let edit = ApplicationEdit::EnvironmentVisibility {
            environment: environment.name.to_string(),
            visibility: self.visibility,
        };
        self.flags
            .save_loaded(client, console, &application, &edit)
            .await
    }
}

/// Arguments of `env rollback`: the environment, and what happens when a
/// rollout fails.
#[derive(Debug, Args)]
pub(crate) struct RollbackArgs {
    /// The environment to change.
    #[command(flatten)]
    target: NamedEnvironment,
    /// What happens when a rollout fails.
    #[arg(value_enum)]
    rollback: RollbackChoice,
    /// How to check, confirm and save the edit.
    #[command(flatten)]
    flags: EditFlags,
}

/// What happens when an environment's rollout fails.
#[derive(Clone, Copy, Debug, ValueEnum)]
enum RollbackChoice {
    /// Restore the last successful deployment.
    Automatic,
    /// Stay degraded until someone acts.
    Manual,
    /// Automatic for promoted environments, manual otherwise.
    Default,
}

impl RollbackArgs {
    /// Saves the environment's rollback in `[spec.environments.<name>]`,
    /// addressing it by name or ID.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (application, environment) = self.target.resolve(client).await?;
        let edit = ApplicationEdit::EnvironmentRollback {
            environment: environment.name.to_string(),
            rollback: match self.rollback {
                RollbackChoice::Automatic => Some(Rollback::Automatic),
                RollbackChoice::Manual => Some(Rollback::Manual),
                RollbackChoice::Default => None,
            },
        };
        self.flags
            .save_loaded(client, console, &application, &edit)
            .await
    }
}

impl Cli {
    /// Lists an application's environments with their status.
    async fn list_environments(
        &self,
        client: &Client,
        console: &mut Console,
        application: &str,
    ) -> Result<()> {
        let application = resolve_application(client, application).await?;
        let rows = self.rows(
            console,
            application.application.metadata().name.as_str(),
            statuses(client, &application.environments).await,
        )?;
        console.emit(&rows)
    }
}

/// Arguments of `env create`.
#[derive(Debug, Args)]
pub(crate) struct CreateArgs {
    /// Application name or stable ID.
    application: String,
    /// Name of the new environment, unique within the application: 1 to 63
    /// lowercase letters, digits, or hyphens, starting with a letter and
    /// ending with a letter or digit.
    name: String,
    /// Branch of the manifest repository the environment follows. By default,
    /// the branch `spec.manifest` names. Only for repository-backed
    /// applications.
    #[arg(long)]
    branch: Option<String>,
    /// Deploy this commit of `--branch` instead of the branch's head: a full
    /// commit hash of 40 or 64 lowercase hexadecimal characters.
    #[arg(long, value_name = "SHA", requires = "branch")]
    commit: Option<String>,
    /// Make the environment promoted: it never builds, and only receives
    /// releases promoted from this environment of the application, given by
    /// name or stable ID, with `env promote`.
    #[arg(long, value_name = "ENV", conflicts_with_all = ["branch", "commit"])]
    promote_from: Option<String>,
    /// How to check and confirm the change.
    #[command(flatten)]
    change: ChangeFlags,
}

impl CreateArgs {
    /// Confirms and adds the environment, conditioned on the inspected
    /// application revision.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let application = resolve_application(client, &self.application).await?;
        let request = CreateEnvironmentRequest {
            name: self.name.clone(),
            branch: self.branch.clone(),
            commit: self.commit.clone(),
            promote_from: self
                .promote_from
                .as_deref()
                .map(|source| promotion_source(&application, source))
                .transpose()?,
            expected_generation: self.change.expected(&application),
        };
        console
            .confirm(
                self.change.yes,
                &format!(
                    "Create environment {:?} of application {:?}?",
                    request.name,
                    application.application.metadata().name
                ),
            )
            .await?;
        let environment = retry_transport(|| {
            client.create_environment(
                application.application.id().as_str(),
                &request,
                self.change.force,
            )
        })
        .await?;
        console.emit(&Named::new(&environment, &application))
    }
}

/// Arguments of `env branch`: the environment, its branch and an optional
/// commit.
#[derive(Debug, Args)]
pub(crate) struct BranchArgs {
    /// The environment to change.
    #[command(flatten)]
    target: NamedEnvironment,
    /// Branch of the manifest repository the environment follows.
    branch: String,
    /// Deploy this commit of the branch instead of the branch's head: a full
    /// commit hash of 40 or 64 lowercase hexadecimal characters. Without it,
    /// the environment follows the branch's head, unpinning any commit.
    #[arg(long, value_name = "SHA")]
    commit: Option<String>,
    /// How to check and confirm the change.
    #[command(flatten)]
    change: ChangeFlags,
}

impl BranchArgs {
    /// Confirms and points an environment at another branch, conditioned on the
    /// inspected application revision. Nothing is redeployed.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (application, environment) = self.target.resolve(client).await?;
        console
            .confirm(
                self.change.yes,
                &format!(
                    "Point environment {:?} of application {:?} at branch {:?}?",
                    environment.name.as_str(),
                    application.application.metadata().name,
                    self.branch
                ),
            )
            .await?;
        let request = EnvironmentBranchRequest {
            branch: self.branch.clone(),
            commit: self.commit.clone(),
            expected_generation: self.change.expected(&application),
        };
        let environment = retry_transport(|| {
            client.set_environment_branch(environment.id.as_str(), &request, self.change.force)
        })
        .await?;
        console.emit(&Named::new(&environment, &application))
    }
}

/// The ID of `source`, an environment of `application` named or identified
/// as a promotion source.
fn promotion_source(application: &ApplicationView, source: &str) -> Result<String> {
    application
        .environment(source)
        .map(|environment| environment.id.to_string())
        .ok_or_else(|| CliError::environment_not_found(source, application))
}

/// Arguments of `env source`: the environment, and where its releases come
/// from.
#[derive(Debug, Args)]
pub(crate) struct SourceArgs {
    /// The environment to change.
    #[command(flatten)]
    target: NamedEnvironment,
    /// Receive releases promoted from this environment of the application,
    /// given by name or stable ID.
    #[arg(long, value_name = "ENV", required_unless_present = "tracking")]
    promote_from: Option<String>,
    /// Stop receiving promoted releases and build again: the saved manifest,
    /// or the branch `spec.manifest` names. Use `env branch` afterwards to
    /// follow another branch.
    #[arg(long, conflicts_with = "promote_from")]
    tracking: bool,
    /// How to check and confirm the change.
    #[command(flatten)]
    change: ChangeFlags,
}

impl SourceArgs {
    /// Confirms and changes where the environment's releases come from,
    /// conditioned on the inspected application revision.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (application, environment) = self.target.resolve(client).await?;
        let promote_from = self
            .promote_from
            .as_deref()
            .map(|source| promotion_source(&application, source))
            .transpose()?;
        let change = match &self.promote_from {
            Some(source) => format!("receive releases promoted from {source:?}"),
            None => "build from its own source again".into(),
        };
        console
            .confirm(
                self.change.yes,
                &format!(
                    "Make environment {:?} of application {:?} {change}?",
                    environment.name.as_str(),
                    application.application.metadata().name,
                ),
            )
            .await?;
        let request = EnvironmentSourceRequest {
            promote_from,
            expected_generation: self.change.expected(&application),
        };
        let environment = retry_transport(|| {
            client.set_environment_source(environment.id.as_str(), &request, self.change.force)
        })
        .await?;
        console.emit(&Named::new(&environment, &application))
    }
}

/// Arguments of `env promote`: the promoted environment, and the release it
/// deploys.
#[derive(Debug, Args)]
pub(crate) struct PromoteArgs {
    /// Application name or stable ID.
    application: String,
    /// Name or stable ID of the promoted environment to deploy.
    environment: String,
    /// Promote the release of this deployment of the source environment. The
    /// command fails if it is no longer the source's current deployment.
    #[arg(long, value_name = "ID")]
    deployment: Option<String>,
    /// Deploy this earlier release of the application instead, with the
    /// environment's current secrets.
    #[arg(long, value_name = "ID", conflicts_with = "deployment")]
    release: Option<String>,
    /// Show what would be deployed, and any secret it can't use, without
    /// deploying. The command exits with code 3 if the promotion would be
    /// refused. With `--release`, you can plan for any environment, promoted
    /// or not.
    #[arg(long)]
    plan: bool,
    /// Promote even if the application changed since the command read it.
    /// It still asks for confirmation.
    #[arg(long, conflicts_with = "expected_generation")]
    force: bool,
    /// How to check, confirm and wait for the promotion.
    #[command(flatten)]
    flags: OperationFlags,
}

impl PromoteArgs {
    /// Plans, or confirms and promotes, the selected release, guarded by the
    /// expected generation, defaulting to the current one, unless `--force`.
    /// Waits unless `--no-wait`. A plan listing unusable secrets fails as a
    /// conflict, since promoting would.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (application, environment) =
            select(client, &self.application, Some(&self.environment)).await?;
        let mut request = PromoteRequest {
            deployment: self.deployment.clone(),
            release: self.release.clone(),
            expected_generation: None,
        };
        let id = environment.id.as_str();
        if self.plan {
            let plan = client.plan_promotion(id, &request).await?;
            console.emit(&Named::new(&plan, &application))?;
            if plan.plan.is_blocked() {
                return Err(CliError::blocked_plan(&plan));
            }
            if let Some(release) = plan.release.as_ref().filter(|r| !r.secrets.is_empty()) {
                return Err(CliError::new(
                    ErrorKind::Conflict,
                    format!(
                        "{} secret(s) are missing or not allowed for environment {}",
                        release.secrets.len(),
                        environment.name
                    ),
                )
                .with_details(serde_json::json!({"secrets": release.secrets})));
            }
            return Ok(());
        }
        let what = match (&self.release, &self.deployment) {
            (Some(release), _) => format!("release {release}"),
            (None, Some(deployment)) => format!("deployment {deployment}'s release"),
            (None, None) => "the source's current release".into(),
        };
        console
            .confirm(
                self.flags.yes,
                &format!(
                    "Promote {what} into environment {:?} of application {:?}?",
                    environment.name.as_str(),
                    application.application.metadata().name
                ),
            )
            .await?;
        request.expected_generation = expected_generation(
            self.force,
            self.flags.expected_generation,
            application.generation,
        );
        let accepted =
            retry_transport(|| client.promote_environment(id, &request, self.force)).await?;
        let report = PromotionReport::new(&application, &accepted);
        if self.flags.no_wait {
            return console.emit(&report);
        }
        let operation = console
            .wait_for_operation(client, &accepted.operation.operation_id)
            .await?;
        console.emit(&report.finished(&operation))
    }
}

/// Shows one environment, the manifest it deploys, and its status, warning
/// with any status message.
async fn show(client: &Client, console: &mut Console, target: &EnvironmentArgs) -> Result<()> {
    let (application, environment) = target.resolve(client).await?;
    let detail = client.environment_detail(environment.id.as_str()).await?;
    let stored = client
        .stored_secrets(application.application.id().as_str())
        .await?;
    console.emit(&EnvironmentShowReport {
        detail: &detail,
        stored: &stored,
    })?;
    if let Some(message) = &detail.status.message {
        console.warning(message)?;
    }
    Ok(())
}

/// Arguments of `env rename`.
#[derive(Debug, Args)]
pub(crate) struct RenameArgs {
    /// The environment to rename.
    #[command(flatten)]
    target: NamedEnvironment,
    /// New environment name, unique within the application: 1 to 63
    /// lowercase letters, digits, or hyphens, starting with a letter and
    /// ending with a letter or digit.
    new_name: String,
    /// How to check and confirm the change.
    #[command(flatten)]
    change: ChangeFlags,
}

impl RenameArgs {
    /// Confirms, then deletes an environment and creates it again under the
    /// new name, not deployed.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (application, environment) = self.target.resolve(client).await?;
        let new_name = &self.new_name;
        let old = environment.name.as_str();
        console.info(format_args!(
            "renaming deletes {old} with its services, secrets, including generated ones, and deployment history, detaching its volumes, and creates {new_name} in its place, not deployed"
        ))?;
        console
            .confirm(
                self.change.yes,
                &format!(
                    "Delete environment {old:?} of application {:?} and create {new_name:?} in its place?",
                    application.application.metadata().name
                ),
            )
            .await?;
        let request = EnvironmentRequest {
            name: new_name.clone(),
            expected_generation: self.change.expected(&application),
        };
        let environment = retry_transport(|| {
            client.rename_environment(environment.id.as_str(), &request, self.change.force)
        })
        .await?;
        console.emit(&Named::new(&environment, &application))
    }
}

/// Arguments of `env delete`.
#[derive(Debug, Args)]
pub(crate) struct DeleteArgs {
    /// The environment to delete.
    #[command(flatten)]
    target: NamedEnvironment,
    /// How to confirm, check and wait for the deletion.
    #[command(flatten)]
    deletion: DeletionFlags,
}

impl DeleteArgs {
    /// Confirms and deletes an environment (its volumes are detached and kept), guarded by
    /// the expected generation unless `--force`. Waits until the environment is gone
    /// unless `--no-wait`.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (application, environment) = self.target.resolve(client).await?;
        let flags = &self.deletion;
        let name = application.application.metadata().name.clone();
        console.info(format_args!(
            "deleting environment {} ({}) of {name}: managed services and network are removed; its volumes are detached, kept until you delete them",
            environment.name.as_str(),
            environment.id
        ))?;
        console
            .confirm(
                flags.yes,
                &format!(
                    "Delete environment {:?} of application {name:?}? Its volumes will be detached and kept.",
                    environment.name.as_str()
                ),
            )
            .await?;
        let accepted = retry_transport(|| {
            client.delete_environment(
                environment.id.as_str(),
                expected_generation(
                    flags.force,
                    flags.expected_generation,
                    application.generation,
                ),
                flags.force,
            )
        })
        .await?;
        if flags.no_wait {
            return console.emit(&DeletionReport::accepted(&accepted));
        }
        console
            .wait_for_deletion(
                client,
                || client.environment(environment.id.as_str()),
                std::slice::from_ref(&accepted.operation_id),
            )
            .await?;
        console.emit(&DeletionReport::completed(&accepted))
    }
}

impl Target for EnvironmentArgs {
    /// Loads the application and selects the named or only environment.
    async fn resolve(&self, client: &Client) -> Result<(ApplicationView, EnvironmentView)> {
        select(client, &self.application, self.environment.as_deref()).await
    }
}

impl Target for NamedEnvironment {
    /// Loads the application and selects the named environment.
    async fn resolve(&self, client: &Client) -> Result<(ApplicationView, EnvironmentView)> {
        select(client, &self.application, Some(&self.environment)).await
    }
}

/// Loads an application and selects one environment: the named one, or the
/// only one when `environment` is omitted. Never picks one of several silently.
pub(crate) async fn select(
    client: &Client,
    application: &str,
    environment: Option<&str>,
) -> Result<(ApplicationView, EnvironmentView)> {
    let application = resolve_application(client, application).await?;
    let name = application.application.metadata().name.clone();
    let selected = match environment {
        Some(environment) => application
            .environment(environment)
            .cloned()
            .ok_or_else(|| CliError::environment_not_found(environment, &application))?,
        None => application
            .sole_environment()
            .cloned()
            .map_err(|environments| {
                let message = if environments.is_empty() {
                    format!(
                        "application {name:?} has no environments; create one with `piquelctl env create {name} <NAME>`"
                    )
                } else {
                    format!(
                        "environment required: application {name:?} has environments {}; use `piquelctl env <COMMAND> {name} <ENV>`",
                        join_or(environments, "")
                    )
                };
                CliError::new(ErrorKind::Input, message)
            })?,
    };
    Ok((application, selected))
}

/// An environment and its status: read, not recorded yet, or failed to
/// read.
pub(crate) type Listed = (
    EnvironmentView,
    std::result::Result<Option<EnvironmentStatusView>, ClientError>,
);

/// Fetches every environment's status concurrently, in environment order.
pub(crate) async fn statuses(client: &Client, environments: &[EnvironmentView]) -> Vec<Listed> {
    futures_util::future::join_all(environments.iter().map(async |environment| {
        let status = client.environment_status(environment.id.as_str()).await;
        (environment.clone(), status.map(Some))
    }))
    .await
}

impl Cli {
    /// Rows of environments with their statuses, warning with each status
    /// message. A failed status request becomes a warning and an `unavailable`
    /// row instead of hiding the other environments.
    pub(crate) fn rows(
        &self,
        console: &mut Console,
        application: &str,
        environments: Vec<Listed>,
    ) -> Result<Vec<EnvironmentRow>> {
        let mut rows = Vec::with_capacity(environments.len());
        for (environment, status) in environments {
            let label = format!("{application}/{}", environment.name);
            let status = match status {
                Ok(status) => {
                    if let Some(message) =
                        status.as_ref().and_then(|status| status.message.as_ref())
                    {
                        console.warning(format_args!("{label}: {message}"))?;
                    }
                    status
                }
                Err(error) => {
                    console.warning_report(&ErrorReport::warning(
                        &CliError::from(error),
                        self,
                        &label,
                    ))?;
                    None
                }
            };
            rows.push(EnvironmentRow {
                environment,
                status,
            });
        }
        Ok(rows)
    }
}

/// Confirms and deploys an environment from its source, fetching the manifest
/// from its branch (or `--branch` or `--commit`, for this deployment only) and
/// resolving sources again; `--rebuild` also builds images that could be
/// reused. Guarded by the expected generation, defaulting to the current one.
/// Waits unless `--no-wait`, then warns about anything the deployment
/// reported, such as an ignored `spec.manifest`.
pub(crate) async fn deploy(
    client: &Client,
    console: &mut Console,
    application: &ApplicationView,
    environment: &EnvironmentView,
    flags: &OperationFlags,
    overrides: &DeployOverrides,
) -> Result<()> {
    console
        .confirm(
            flags.yes,
            &format!(
                "Deploy application {:?} to environment {:?}?",
                application.application.metadata().name,
                environment.name.as_str()
            ),
        )
        .await?;
    let revision = overrides.revision();
    let accepted = retry_transport(|| {
        client.deploy_environment(
            environment.id.as_str(),
            flags.expected_generation.unwrap_or(application.generation),
            revision.as_ref(),
            overrides.rebuild,
        )
    })
    .await?;
    let result = console
        .wait_for_accepted(client, environment, flags.no_wait, &accepted)
        .await;
    if !flags.no_wait
        && let Ok(deployment) = client
            .deployment(environment.id.as_str(), &accepted.operation_id)
            .await
    {
        for warning in deployment.warnings {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "a warning that cannot be written has nowhere to be reported"
            )]
            let _ = console.warning(format_args!("{}: {}", warning.code, warning.message));
        }
    }
    result
}

/// A change to an environment's runtime that `reconcile`, `stop` and `start`
/// request, each guarded by the expected generation only when one is given.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Lifecycle {
    /// Retry its latest operation with its saved inputs, starting it if it
    /// is stopped.
    Reconcile,
    /// Scale its services to zero and withdraw its routes.
    Stop,
    /// Start it again, reconciling it.
    Start,
}

impl Lifecycle {
    /// The confirmation question for `environment` of `application`.
    fn question(self, application: &ApplicationView, environment: &EnvironmentView) -> String {
        let (application, environment) = (
            application.application.metadata().name.as_str(),
            environment.name.as_str(),
        );
        match self {
            Self::Reconcile => format!(
                "Retry the latest operation of application {application:?} in environment {environment:?}?"
            ),
            Self::Stop => format!(
                "Stop environment {environment:?} of application {application:?}? Its services stop and its routes are withdrawn."
            ),
            Self::Start => {
                format!("Start environment {environment:?} of application {application:?}?")
            }
        }
    }

    /// [`Self::run`] on the environment `target` names.
    async fn run_on(
        self,
        client: &Client,
        console: &mut Console,
        target: &EnvironmentArgs,
        flags: &OperationFlags,
    ) -> Result<()> {
        let (application, environment) = target.resolve(client).await?;
        self.run(client, console, &application, &environment, flags)
            .await
    }

    /// [`Self::run`] on the only environment of the application `target`
    /// names.
    pub(crate) async fn run_on_application(
        self,
        client: &Client,
        console: &mut Console,
        target: &crate::cli::TargetArgs,
    ) -> Result<()> {
        let (application, environment) = select(client, &target.name_or_id, None).await?;
        self.run(client, console, &application, &environment, &target.flags)
            .await
    }

    /// Confirms and requests the change, then waits unless `--no-wait`: for
    /// a stop, until the environment's services have stopped, else for the
    /// operation it returned.
    async fn run(
        self,
        client: &Client,
        console: &mut Console,
        application: &ApplicationView,
        environment: &EnvironmentView,
        flags: &OperationFlags,
    ) -> Result<()> {
        console
            .confirm(flags.yes, &self.question(application, environment))
            .await?;
        let (id, expected) = (environment.id.as_str(), flags.expected_generation);
        let before = match self {
            Self::Stop if !flags.no_wait => Baseline::latest(client, environment).await?,
            Self::Reconcile | Self::Stop | Self::Start => None,
        };
        let accepted = retry_transport(|| async move {
            match self {
                Self::Reconcile => client.reconcile_environment(id, expected).await,
                Self::Stop => client.stop_environment(id, expected).await,
                Self::Start => client.start_environment(id, expected).await,
            }
        })
        .await?;
        match self {
            Self::Stop if !flags.no_wait => {
                let operation = &accepted.operation_id;
                let environment = console
                    .wait_until_stopped(client, environment, operation, before)
                    .await?;
                console.emit(&Named::new(&environment, application))
            }
            Self::Reconcile | Self::Stop | Self::Start => {
                console
                    .wait_for_accepted(client, environment, flags.no_wait, &accepted)
                    .await
            }
        }
    }
}

/// An operation's attempt as of a moment, to tell whether it ran since.
struct Baseline {
    /// The operation's ID.
    operation: String,
    /// The operation's attempt number.
    attempt: u64,
    /// Whether the attempt had ended.
    terminal: bool,
}

impl Baseline {
    /// The operation of `environment`'s latest deployment, if any (see
    /// `latest_deployment`).
    async fn latest(client: &Client, environment: &EnvironmentView) -> Result<Option<Self>> {
        Ok(latest_deployment(client, environment)
            .await?
            .map(|operation| Self {
                terminal: operation.state.terminal(),
                attempt: operation.attempt,
                operation: operation.id,
            }))
    }

    /// Whether `operation`'s outcome is news since this one: another
    /// operation, a later attempt, or one in progress then.
    fn outdated_by(&self, operation: &Operation) -> bool {
        self.operation != operation.id || operation.attempt > self.attempt || !self.terminal
    }
}

impl Console {
    /// Polls `environment`'s status with a progress task until it reports its
    /// services stopped, and returns the environment then. A stop may leave its
    /// latest operation `operation` as it was `before` the stop, e.g. a
    /// deployment that failed before rolling out, so its runtime tells when it
    /// is done; but when the stop ran it again, or it was in progress, and it
    /// fails, so does the wait. Starting or deploying the environment meanwhile
    /// ends the wait.
    async fn wait_until_stopped(
        &mut self,
        client: &Client,
        environment: &EnvironmentView,
        operation: &str,
        before: Option<Baseline>,
    ) -> Result<EnvironmentView> {
        let id = environment.id.as_str();
        let mut wait = Wait::start(self, id);
        loop {
            let polled = async {
                Ok::<_, ClientError>((
                    client.environment_status(id).await?,
                    client.environment(id).await?,
                    client.operation(operation).await?,
                ))
            };
            let Some((status, environment, operation)) = wait.read(polled.await)? else {
                wait.pause().await;
                continue;
            };
            let health = status.runtime_health.as_deref().unwrap_or("unknown");
            if matches!(
                RuntimeHealth::parse(health),
                Some(RuntimeHealth::Stopped | RuntimeHealth::Absent)
            ) {
                wait.progress
                    .finish(TaskOutcome::Succeeded, "services stopped");
                return Ok(environment);
            }
            if !environment.stopped() {
                wait.progress.finish(
                    TaskOutcome::Skipped,
                    "started again before its services stopped",
                );
                return Ok(environment);
            }
            if operation.state.terminal()
                && before
                    .as_ref()
                    .is_none_or(|before| before.outdated_by(&operation))
                && !wait.retried(client, &operation).await?
                && let Err(error) = finish_operation(operation)
            {
                wait.progress
                    .finish(TaskOutcome::Failed, &error.to_string());
                return Err(error);
            }
            wait.progress
                .update(&format!("stopping services (runtime {health})"));
            wait.pause().await;
        }
    }
}

impl Console {
    /// Emits a bounded snapshot of runtime logs, warning when the daemon truncated
    /// it. With `--follow`, then emits each line written after it, one report
    /// each (one JSON object per line with `--json`), until interrupted or the
    /// daemon ends the stream. Following resumes after the snapshot's newest
    /// line, or the start of its window, taken before the snapshot is read, so
    /// no line written meanwhile is missed; `--timeout` doesn't count it.
    pub(crate) async fn logs(
        &mut self,
        client: &Client,
        environment: &EnvironmentView,
        window: &LogArgs,
    ) -> Result<()> {
        let id = environment.id.as_str();
        let service = window.service.as_deref();
        let since = std::time::Duration::from_secs(window.since_seconds.into());
        let window_start = std::time::SystemTime::now()
            .checked_sub(since)
            .and_then(|start| start.duration_since(std::time::UNIX_EPOCH).ok())
            .unwrap_or_default();
        let window_start =
            LogTime(i64::try_from(window_start.as_nanos()).unwrap_or(i64::MAX)).to_string();
        let logs = client
            .environment_logs(id, service, window.tail, window.since_seconds)
            .await?;
        if window.follow {
            logs.items.iter().try_for_each(|log| self.emit(log))?;
        } else {
            self.emit(&logs)?;
        }
        if logs.truncated {
            self.warning("Log snapshot was truncated; narrow the service or time window.")?;
        }
        if !window.follow {
            return Ok(());
        }
        let after = logs
            .items
            .last()
            .map_or(window_start, |newest| newest.timestamp.clone());
        let stream = client
            .environment_logs_stream(id, service, None, Some(&after))
            .await?;
        crate::support::interactive(self.follow_logs(client, id, service, stream, after)).await
    }
}

impl Console {
    /// Prints each line `stream` sends until interrupted. A stream that ends,
    /// or goes silent past the keep-alives, as when the daemon restarts, is
    /// reopened after the newest line printed, `after`, pausing longer between
    /// failed attempts, as long as the failure is one trying again may fix
    /// ([`CliError::is_unavailable`]). Any other ends it, such as the caller
    /// losing access or the environment being deleted. Timestamps share one
    /// fixed-width format, so the newest is found by comparing them as text.
    async fn follow_logs(
        &mut self,
        client: &Client,
        id: &str,
        service: Option<&str>,
        stream: LogRecordStream,
        mut after: String,
    ) -> Result<()> {
        let mut stream = Some(stream);
        let mut pause = POLL_INTERVAL;
        loop {
            let error = if let Some(open) = &mut stream {
                match tokio::time::timeout(STREAM_IDLE, open.next()).await {
                    Ok(Some(Ok(Some(record)))) => {
                        if record.timestamp > after {
                            after.clone_from(&record.timestamp);
                        }
                        self.emit(&record)?;
                        pause = POLL_INTERVAL;
                        continue;
                    }
                    Ok(Some(Ok(None))) => continue,
                    Ok(Some(Err(error))) => error.into(),
                    Ok(None) => CliError::new(ErrorKind::Unavailable, "the daemon ended it"),
                    Err(_) => CliError::new(ErrorKind::Unavailable, "it went silent"),
                }
            } else {
                wait::pause(pause).await;
                pause = (pause * 2).min(MAX_POLL_INTERVAL);
                match client
                    .environment_logs_stream(id, service, None, Some(&after))
                    .await
                {
                    Ok(opened) => {
                        stream = Some(opened);
                        continue;
                    }
                    Err(error) => error.into(),
                }
            };
            if !error.is_unavailable() {
                return Err(error);
            }
            if stream.take().is_some() {
                self.warning(format_args!(
                    "The log stream was interrupted ({error}); reconnecting."
                ))?;
            }
        }
    }
}
