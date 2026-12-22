//! Connected command implementations plus shared application lookup and operation waiting.
use crate::{
    cli::{
        AppCommand, ApplyArgs, BuildCommand, BuilderCommand, Cli, Command, DeleteArgs,
        ManifestArgs, OperationArgs, UpdateCommand, expected_generation,
    },
    environments,
    error::{CliError, ErrorKind, Result},
    output::{
        Console, Progress, ProgressTask, TaskOutcome,
        reports::{
            ApplicationDeletionReport, ApplicationRow, Connection, DoctorReport, ManifestReport,
            Named, ShowReport, StatusReport, ValidManifestReport,
        },
    },
    support::{
        MAX_POLL_INTERVAL, PAGE_SIZE, POLL_INTERVAL, SETTLE_INTERVAL, STREAM_IDLE, Waiting,
        join_or, looks_like_application_id, manifest_name, parse_manifest, read_manifest,
        retry_transport,
    },
};
use http::StatusCode;
use piqueld_client::{
    ApplicationSummary, ApplicationView, ApplyOptions, Client, ClientError,
    ListApplicationsOptions, Operation, OperationState, Page,
    observability::{DiagnosticCode, EventFilter},
    operations::TimelineStream,
    system::{UpdateRunPhase, UpdateRunState, UpdateStatus},
    timeline::Timeline,
};
use piqueld_core::{EnvironmentName, wait};
use serde_json::json;
use std::{cell::Cell, collections::BTreeSet, path::Path, time::Duration};
use tokio::time;

impl Cli {
    /// Dispatches every connected command. `login`, `profiles` and
    /// `completions` never reach here: `main` handles them before the timeout
    /// supervisor starts.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        match &self.command {
            Command::Login { .. } => Err(CliError::misrouted(
                "login has its own interactive deadline",
            )),
            Command::Logout => self.logout(client, console).await,
            Command::Whoami => console.emit(&crate::accounts::SessionReport {
                session: client.auth_me().await?,
                names: crate::accounts::Names::load(client).await,
            }),
            Command::Account { command } => command.run(self, client, console).await,
            Command::Token { command } => command.run(client, console).await,
            Command::Agent { command } => command.run(client, console).await,
            Command::Audit(args) => args.run(client, console).await,
            Command::Setup { command, args } => {
                self.setup(client, console, command.as_ref(), args).await
            }
            Command::RecoverAdmin => self.recover_admin(client, console).await,
            Command::SignInLink => self.sign_in_link(client, console).await,
            Command::Profiles => Err(CliError::misrouted("profiles are listed before connecting")),
            Command::Completions { .. } => Err(CliError::misrouted(
                "completions are printed before connecting",
            )),
            Command::Secrets { action } => action.run(client, console).await,
            Command::Github { command } => command.run(client, console).await,
            Command::Notification { command } => command.run(client, console).await,
            Command::Volume { command } => command.run(client, console).await,
            Command::Status => self.status(client, console).await,
            Command::Overview => console.emit(&client.overview().await?),
            Command::Resources => console.emit(&client.daemon_stats().await?),
            Command::Settings { command } => {
                crate::settings::SettingsCommand::run(command.as_ref(), client, console).await
            }
            Command::Doctor => Err(CliError::misrouted(
                "doctor runs without the command timeout",
            )),
            Command::Dns { command } => command.run(client, console).await,
            Command::Tunnel { command } => command.run(client, console).await,
            Command::Addresses { command } => command.run(client, console).await,
            Command::Tailnet { command } => command.run(client, console).await,
            Command::SshRepositories { command } => command.run(client, console).await,
            Command::Builder {
                command: BuilderCommand::Check,
            } => check_builder(client, console).await,
            Command::Update { command } => update(client, console, command).await,
            Command::App { command } => self.app(client, console, command).await,
            Command::Env { command } => command.run(self, client, console).await,
            Command::Preview { command } => command.run(client, console).await,
            Command::Build(args) => match &args.command {
                BuildCommand::List { scope, page } => {
                    let (application, environment) = scope.ids(client).await?;
                    console.emit(
                        &client
                            .builds(
                                application.as_deref(),
                                environment.as_deref(),
                                page.cursor.as_deref(),
                                Some(page.limit),
                            )
                            .await?,
                    )
                }
                BuildCommand::Logs { id, before } => {
                    build_logs(client, console, *id, *before).await
                }
            },
            Command::Operation(args) => args.run(client, console).await,
            Command::Analytics(args) => args.run(client, console).await,
            Command::Event {
                scope,
                kind,
                errors_only,
                page,
            } => {
                let (application_id, environment_id) = scope.ids(client).await?;
                let filter = EventFilter {
                    application_id,
                    environment_id,
                    kind: kind.clone(),
                    errors_only: *errors_only,
                    descending: true,
                    ..EventFilter::default()
                };
                console.emit(
                    &client
                        .filtered_events(&filter, page.cursor.as_deref(), page.limit)
                        .await?,
                )
            }
        }
    }
}

impl Cli {
    /// Dispatches `piquelctl app` subcommands.
    async fn app(
        &self,
        client: &Client,
        console: &mut Console,
        command: &AppCommand,
    ) -> Result<()> {
        match command {
            AppCommand::List => self.list(client, console).await,
            AppCommand::Show { name_or_id } => self.show(client, console, name_or_id).await,
            AppCommand::Logs { name_or_id, window } => {
                let (_, environment) = environments::select(client, name_or_id, None).await?;
                console.logs(client, &environment, window).await
            }
            AppCommand::Exec(_) => Err(CliError::misrouted(
                "exec sessions run without the command timeout",
            )),
            AppCommand::Secret {
                application,
                action,
            } => action.run(client, console, application).await,
            AppCommand::GeneratedSecret { command } => command.run(client, console).await,
            AppCommand::Validate { .. } => {
                Err(CliError::misrouted("validation runs before connecting"))
            }
            AppCommand::Plan(args) => args.run(client, console).await,
            AppCommand::Apply(args) => args.run(client, console).await,
            AppCommand::Delete(args) => args.run(client, console).await,
            AppCommand::Reconcile(args) => {
                environments::Lifecycle::Reconcile
                    .run_on_application(client, console, args)
                    .await
            }
            AppCommand::Stop(args) => {
                environments::Lifecycle::Stop
                    .run_on_application(client, console, args)
                    .await
            }
            AppCommand::Start(args) => {
                environments::Lifecycle::Start
                    .run_on_application(client, console, args)
                    .await
            }
            AppCommand::Rename(args) => {
                let edit = piqueld_client::edit::ApplicationEdit::Name(args.new_name.clone());
                args.edit
                    .save(client, console, &args.name_or_id, &edit)
                    .await
            }
            AppCommand::Deploy(args) => {
                let (application, environment) =
                    environments::select(client, &args.target.name_or_id, None).await?;
                environments::deploy(
                    client,
                    console,
                    &application,
                    &environment,
                    &args.target.flags,
                    &args.overrides,
                )
                .await
            }
            AppCommand::Create(args) => args.run(client, console).await,
            AppCommand::Service { command } => command.run(client, console).await,
            AppCommand::File { command } => command.run(client, console).await,
            AppCommand::Volume { command } => command.run(client, console).await,
            AppCommand::Route { command } => command.run(client, console).await,
            AppCommand::Job { command } => command.run(client, console).await,
            AppCommand::Export { command } => command.run(client, console).await,
            AppCommand::Import { command } => command.run(client, console).await,
            AppCommand::Repository { command } => command.run(client, console).await,
            AppCommand::Variable { command } => command.run(client, console).await,
            AppCommand::Manifest { name_or_id } => {
                let app = resolve_application(client, name_or_id).await?;
                let manifest = client
                    .application_manifest(app.application.id().as_str())
                    .await?;
                console.emit(&ManifestReport(manifest))
            }
            AppCommand::Releases { name_or_id, cursor } => {
                let app = resolve_application(client, name_or_id).await?;
                let releases = client
                    .releases(app.application.id().as_str(), cursor.as_deref())
                    .await?;
                console.emit(&Named::new(&releases, &app))
            }
        }
    }
}

/// Emits one page of build output, then warns about expired or truncated output
/// and hints the `--before` offset for the previous page.
async fn build_logs(
    client: &Client,
    console: &mut Console,
    id: i64,
    before: Option<i64>,
) -> Result<()> {
    let page = client.build_logs(id, before, None).await?;
    console.emit(&page)?;
    if page.expired {
        console.warning("Build output has expired.")?;
    }
    if page.truncated {
        console.warning("Build output was truncated at the configured byte limit.")?;
    }
    if let Some(before) = page.previous_offset {
        console.info(format_args!("Load older output with --before {before}"))?;
    }
    Ok(())
}

impl Cli {
    /// Builds the API client from resolved connection settings: TCP for `--url`, else the
    /// Unix socket (default path if unset), plus insecure-HTTP opt-in, saved or
    /// `PIQUELD_TOKEN` credentials, the per-request timeout, and the request ID:
    /// `--request-id`, `PIQUELD_REQUEST_ID`, or a fresh one. Fails on invalid
    /// endpoint input or request ID before any request is sent.
    pub(crate) fn build_client(&self) -> Result<Client> {
        let client = self.endpoint().client()?;
        let client = if self.auth.allow_insecure_http {
            client.with_insecure_http()
        } else {
            client
        };
        let client = crate::auth::Credentials::attach(self, client)?;
        let request_id = match (&self.request_id, std::env::var("PIQUELD_REQUEST_ID")) {
            (Some(id), _) => id.clone(),
            (None, Ok(id)) => crate::cli::parse_request_id(&id).map_err(|problem| {
                CliError::new(
                    ErrorKind::Input,
                    format!("invalid PIQUELD_REQUEST_ID: {problem}"),
                )
            })?,
            (None, Err(_)) => uuid::Uuid::now_v7().to_string(),
        };
        Ok(client
            .with_timeout(self.timeout)
            .with_request_id(request_id))
    }
}

impl Cli {
    /// Reports daemon status together with the transport that was used.
    async fn status(&self, client: &Client, console: &mut Console) -> Result<()> {
        let status = client.system_status().await?;
        let readiness = client.system_readiness().await.ok();
        console.emit(&StatusReport {
            status: &status,
            transport: &self.endpoint().describe(),
            ingress: readiness.as_ref().map(|readiness| &readiness.ingress),
        })
    }
}

impl Cli {
    /// Reports the resolved connection, then the daemon's installation checks.
    /// The connection is reported even when the daemon cannot be reached or the
    /// request is interrupted, before that error. Fails with exit 6 when any
    /// check fails.
    pub(crate) async fn doctor(&self, client: &Client, console: &mut Console) -> Result<()> {
        let connection = Connection {
            endpoint: self.endpoint().describe(),
            endpoint_source: self.connection_sources.endpoint.to_string(),
            credential: crate::auth::Credentials::token(self)?.1.to_string(),
        };
        let checks = tokio::select! {
            checks = client.system_checks() => checks.map_err(CliError::from),
            error = CliError::on_interrupt("doctor interrupted") => Err(error),
        };
        let all = checks
            .as_ref()
            .ok()
            .map(|checks| checks.all().cloned().collect::<Vec<_>>());
        console.emit(&DoctorReport {
            connection: &connection,
            checks: all.as_deref(),
        })?;
        if checks?.failed() {
            return Err(CliError::new(
                ErrorKind::Unhealthy,
                "an installation check failed; follow its next step",
            ));
        }
        Ok(())
    }
}

/// Runs `command` and prints the update status it returns, failing when the
/// check it ran couldn't read the channel's feed.
async fn update(client: &Client, console: &mut Console, command: &UpdateCommand) -> Result<()> {
    let checked = !matches!(command, UpdateCommand::Status);
    let status = match command {
        UpdateCommand::Status => client.update_status().await?,
        UpdateCommand::Check => client.check_for_updates().await?,
        UpdateCommand::Apply => {
            return run_update(client, console, client.apply_update().await?).await;
        }
        UpdateCommand::Rollback => {
            if let Some(backup) = client.update_status().await?.rollback_restores {
                return Err(CliError::new(
                    ErrorKind::Conflict,
                    format!(
                        "the build you run updated the database, which the previous build can't read; to go back anyway, restore the backup it took before, which discards every change since: piquelctl update restore {backup}"
                    ),
                ));
            }
            return run_update(client, console, client.rollback_update().await?).await;
        }
        UpdateCommand::Restore { backup, yes } => {
            console
                .confirm(
                    *yes,
                    &format!("Restore backup {backup:?}, discarding every change since?"),
                )
                .await?;
            return run_update(client, console, client.restore_backup(backup).await?).await;
        }
    };
    console.emit(&status)?;
    match status.error {
        Some(error) if checked => Err(CliError::new(
            ErrorKind::Unhealthy,
            format!("couldn't check for updates: {error}"),
        )),
        _ => Ok(()),
    }
}

/// What a run's error says once the daemon accepted the request, such as
/// for a caller without `system:read`, which following it needs.
const UNFOLLOWED: &str = "piqueld accepted the request, but following it failed";
/// Time between reads of a running update's progress.
const UPDATE_POLL: Duration = Duration::from_secs(3);

/// Waits for the update or rollback `requested` started to finish, through
/// the daemon's restart, then prints the status, failing when it failed. A
/// build from before piqueld updated itself, which has no update status, has
/// finished once it reports the target version. The daemon, or a proxy in
/// front of it, doesn't answer while it restarts, so it retries then.
async fn run_update(client: &Client, console: &mut Console, requested: UpdateStatus) -> Result<()> {
    let Some(run) = requested.run else {
        return Err(CliError::new(
            ErrorKind::Unhealthy,
            "the daemon accepted the request but reports no run",
        ));
    };
    let (started, subject) = (run.started_at_ms, run.subject());
    let target = run.version.unwrap_or_default();
    let _waiting = Waiting::start();
    let progress = console.start_task(&subject);
    progress.update("waiting for the updater, which restarts piqueld");
    let status = loop {
        wait::pause(UPDATE_POLL).await;
        match client.update_status().await {
            Ok(status)
                if status
                    .run
                    .as_ref()
                    .map_or(status.current.number == target, |run| {
                        run.started_at_ms >= started && !run.in_progress()
                    }) =>
            {
                break status;
            }
            Ok(status) => {
                if let Some(phase) = status
                    .running()
                    .and_then(|run| run.phase.as_deref())
                    .and_then(UpdateRunPhase::parse)
                {
                    progress.update(phase.label());
                }
            }
            Err(error) if error.is_not_found() => match client.system_status().await {
                Ok(system) if system.daemon_version == target => {
                    drop(progress);
                    return console.info(format_args!("piqueld {target} is running"));
                }
                Ok(_) => {}
                Err(error) => {
                    let error = CliError::from(error);
                    if !error.is_unavailable() {
                        return Err(error.context(UNFOLLOWED));
                    }
                }
            },
            Err(error) => {
                let error = CliError::from(error);
                if !error.is_unavailable() {
                    return Err(error.context(UNFOLLOWED));
                }
            }
        }
    };
    drop(progress);
    console.emit(&status)?;
    match status.run.filter(|run| run.state == UpdateRunState::Failed) {
        Some(run) => Err(CliError::new(
            ErrorKind::Unhealthy,
            run.message.unwrap_or_else(|| "the update failed".into()),
        )),
        None => Ok(()),
    }
}

/// Checks the build machine now and prints it, failing like a deployment
/// that needs it when it is unreachable.
async fn check_builder(client: &Client, console: &mut Console) -> Result<()> {
    let check = client.check_builder().await?;
    console.emit(&check)?;
    if check.reachable {
        Ok(())
    } else {
        Err(CliError::new(
            ErrorKind::Unhealthy,
            "the build machine or its registry is unreachable; start it, then check again",
        ))
    }
}

impl Cli {
    /// Lists every application with its environments' statuses, which the
    /// listing carries.
    async fn list(&self, client: &Client, console: &mut Console) -> Result<()> {
        let applications = all_applications(client).await?;
        let mut items = Vec::with_capacity(applications.len());
        for application in applications {
            let listed = application
                .environments
                .iter()
                .map(|listed| (listed.environment.clone(), Ok(listed.status.clone())))
                .collect();
            let environments = self.rows(console, &application.name, listed)?;
            items.push(ApplicationRow {
                application,
                environments,
            });
        }
        console.emit(&Page {
            items,
            next_cursor: None,
        })
    }
}

impl Cli {
    /// Shows one application and its environments' statuses.
    async fn show(&self, client: &Client, console: &mut Console, name_or_id: &str) -> Result<()> {
        let application = resolve_application(client, name_or_id).await?;
        let environments = self.rows(
            console,
            application.application.metadata().name.as_str(),
            environments::statuses(client, &application.environments).await,
        )?;
        console.emit(&ShowReport {
            application: &application,
            environments: &environments,
        })
    }
}

impl Console {
    /// Validates a manifest with the same rules as the daemon, without a daemon.
    pub(crate) async fn validate(&mut self, file: &Path) -> Result<()> {
        let manifest = read_manifest(file).await?;
        self.emit(&ValidManifestReport {
            application: manifest_name(&manifest, file)?,
        })
    }
}

impl ManifestArgs {
    /// Previews a manifest (`app plan`), against `--env` when given. A blocked
    /// plan is still printed, then fails with a conflict error that repeats the
    /// blocking diagnostics.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let manifest = read_manifest(&self.file).await?;
        let environment = match &self.environment {
            Some(environment) => {
                let name = manifest_name(&manifest, &self.file)?;
                let (_, environment) =
                    environments::select(client, &name, Some(environment)).await?;
                Some(environment.id)
            }
            None => None,
        };
        let plan = client
            .plan_application_toml_with_generation(
                &manifest,
                self.expected_generation,
                environment
                    .as_ref()
                    .map(piqueld_client::EnvironmentId::as_str),
            )
            .await?;
        console.emit(&plan)?;
        if plan.plan.is_blocked() {
            return Err(CliError::blocked_plan(&plan));
        }
        Ok(())
    }
}

impl ApplyArgs {
    /// Saves a TOML manifest, optionally deploying it:
    /// 1. Reads the manifest and finds any existing application with the same name.
    /// 2. Confirms, naming the environments whose block the manifest removes,
    ///    which the save deletes, then saves with preconditions: the expected
    ///    generation (defaulting to the current one, or `0` for a new
    ///    application) and the existing ID, unless `--force`.
    /// 3. Unless `--no-wait`, waits for every accepted deployment to finish: one
    ///    per declared environment that builds, or the only environment.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let manifest = read_manifest(&self.file).await?;
        let template = parse_manifest(&manifest, &self.file)?;
        let name = template.name().to_string();
        let current = find_by_name(client, &name).await?;
        let generation = current.as_ref().map_or(0, |app| app.generation);
        let id = current.as_ref().map(|app| app.id.as_str());
        let delete_environments = match &current {
            Some(app) => client
                .application(app.id.as_str())
                .await?
                .removed_by(template.spec()),
            None => Vec::new(),
        };
        let action = if self.deployment.deploy {
            "Save and deploy"
        } else {
            "Save"
        };
        let deleting = console.deleting_removed(&delete_environments)?;
        console
            .confirm(
                self.yes,
                &format!("{action} application {name:?}?{deleting}"),
            )
            .await?;
        let options = ApplyOptions {
            force: self.force,
            deploy: self.deployment.deploy,
            delete_environments,
        };
        let saved = retry_transport(|| {
            client.apply_application_toml_with_preconditions(
                &manifest,
                expected_generation(self.force, self.expected_generation, generation),
                if self.force { None } else { id },
                &options,
            )
        })
        .await?;
        self.deployment.finish(client, console, &saved).await
    }
}

impl Console {
    /// Warns that a save deletes `environments`, whose block its manifest
    /// removes, and what goes with them, and returns the sentence its
    /// confirmation adds, empty without any.
    pub(crate) fn deleting_removed(&mut self, environments: &[EnvironmentName]) -> Result<String> {
        if environments.is_empty() {
            return Ok(String::new());
        }
        let names = join_or(environments, "");
        self.info(format_args!(
            "the manifest removes the blocks of {names}: saving it deletes them with their services, secrets, including generated ones, and deployment history; their volumes are detached and kept"
        ))?;
        Ok(format!(" It deletes environments {names}."))
    }
}

impl DeleteArgs {
    /// Confirms and deletes an application, all its environments (named volumes
    /// are detached and kept), and all its previews (their volumes are removed), guarded by
    /// the expected generation unless `--force`. With several environments,
    /// `--environments` must name every one. Waits until the application is gone
    /// unless `--no-wait`.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let application = resolve_application(client, &self.name_or_id).await?;
        let name = application.application.metadata().name.clone();
        let names = application
            .environments
            .iter()
            .map(|environment| environment.name.as_str())
            .collect::<Vec<_>>();
        let confirmed = self
            .environments
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        if names.len() > 1 {
            let (mut confirmed, mut expected) = (confirmed.clone(), names.clone());
            confirmed.sort_unstable();
            confirmed.dedup();
            expected.sort_unstable();
            if confirmed != expected {
                return Err(CliError::new(
                    ErrorKind::Input,
                    format!(
                        "application {name:?} has environments {}; confirm by naming every one with --environments {}",
                        names.join(", "),
                        names.join(",")
                    ),
                ));
            }
        }
        console.info(format_args!(
            "deleting {name} ({}) and its environments {}: managed services and networks are removed; environments' volumes are detached and kept",
            application.application.id(),
            join_or(&names, "(none)")
        ))?;
        let previews = if application.previews.is_empty() {
            ""
        } else {
            let slugs = application.previews.iter().map(|preview| &preview.name);
            console.info(format_args!(
                "its previews {} are deleted with their volumes",
                join_or(slugs, "")
            ))?;
            " Previews' volumes will be removed."
        };

        let flags = &self.deletion;
        console
            .confirm(
                flags.yes,
                &format!(
                    "Delete application {name:?}? Environments' volumes will be detached and kept.{previews}"
                ),
            )
            .await?;
        let deleted = retry_transport(|| {
            client.delete_application_with_preconditions(
                application.application.id().as_str(),
                expected_generation(
                    flags.force,
                    flags.expected_generation,
                    application.generation,
                ),
                flags.force,
                &confirmed,
            )
        })
        .await?;
        if flags.no_wait {
            return console.emit(&ApplicationDeletionReport::accepted(&deleted));
        }
        let operations = deleted
            .operations
            .iter()
            .map(|operation| operation.operation_id.clone())
            .collect::<Vec<_>>();
        console
            .wait_for_deletion(
                client,
                || client.application(deleted.application_id.as_str()),
                &operations,
            )
            .await?;
        console.emit(&ApplicationDeletionReport::completed(&deleted))
    }
}

impl OperationArgs {
    /// Shows one operation, polling until it reaches a terminal state unless `--no-wait`.
    async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let operation = if self.no_wait {
            client.operation(&self.operation_id).await?
        } else {
            console
                .wait_for_operation(client, &self.operation_id)
                .await?
        };
        console.emit(&operation)?;
        if let Some(message) = &operation.error_message {
            console.warning(message)?;
        }
        Ok(())
    }
}

/// Collects every application summary across all pages.
async fn all_applications(client: &Client) -> Result<Vec<ApplicationSummary>> {
    fold_applications(client, Vec::new(), |applications, application| {
        applications.push(application);
    })
    .await
}

/// Walks every page of the application list, folding each summary into `value`.
/// Fails if the daemon repeats a cursor, which would otherwise loop forever.
pub(crate) async fn fold_applications<T>(
    client: &Client,
    mut value: T,
    mut fold: impl FnMut(&mut T, ApplicationSummary),
) -> Result<T> {
    let mut cursor = None;
    let mut seen_cursors = BTreeSet::new();
    loop {
        let page: Page<ApplicationSummary> = client
            .applications_with(&ListApplicationsOptions {
                cursor: cursor.clone(),
                limit: Some(PAGE_SIZE),
                name: None,
            })
            .await?;
        for application in page.items {
            fold(&mut value, application);
        }
        let Some(next_cursor) = page.next_cursor else {
            return Ok(value);
        };
        if !seen_cursors.insert(next_cursor.clone()) {
            return Err(CliError::new(
                ErrorKind::General,
                "the daemon returned a repeated pagination cursor",
            )
            .invalid_response());
        }
        cursor = Some(next_cursor);
    }
}

/// The application and environment `build list` and `event` read the
/// history of; `///` on fields is user-facing help.
#[derive(Debug, clap::Args)]
pub(crate) struct HistoryScope {
    /// Only this application and its environments, by name or ID.
    #[arg(long, alias = "application", value_name = "APP")]
    app: Option<String>,
    /// Only this environment or preview: with `--app`, an environment by
    /// name or ID, or a preview by ID. Alone, it takes only an ID.
    #[arg(long, alias = "environment", value_name = "ENV")]
    env: Option<String>,
}

impl HistoryScope {
    /// The application and environment IDs to filter by. `--app`, and
    /// `--env` with it, must find a live application and one of its
    /// environments or previews, whose history is recorded under their own
    /// IDs. `--env` alone is used as an ID, unchecked, since a deleted
    /// environment's events outlive it.
    async fn ids(&self, client: &Client) -> Result<(Option<String>, Option<String>)> {
        let Some(name_or_id) = &self.app else {
            return Ok((None, self.env.clone()));
        };
        let application = resolve_application(client, name_or_id).await?;
        let environment = self
            .env
            .as_deref()
            .map(|environment| {
                application
                    .environment(environment)
                    .or_else(|| application.deployable(environment))
                    .map(|found| found.id.to_string())
                    .ok_or_else(|| CliError::environment_not_found(environment, &application))
            })
            .transpose()?;
        Ok((Some(application.application.id().to_string()), environment))
    }
}

/// Finds the application with exactly this name, which only one live
/// application can have. The name is checked here too: a daemon that
/// predates the filter ignores it and lists its first page, so a missing
/// application is then not found rather than mistaken for another.
async fn find_by_name(client: &Client, name: &str) -> Result<Option<ApplicationSummary>> {
    let page = client
        .applications_with(&ListApplicationsOptions {
            name: Some(name.to_owned()),
            ..ListApplicationsOptions::default()
        })
        .await?;
    Ok(page
        .items
        .into_iter()
        .find(|application| application.name == name))
}

/// Loads an application from a name or ID. Values shaped like an ID are tried as an
/// ID first and fall back to a name lookup on 404, since a name can look like an ID.
pub(crate) async fn resolve_application(
    client: &Client,
    name_or_id: &str,
) -> Result<ApplicationView> {
    if looks_like_application_id(name_or_id) {
        match client.application(name_or_id).await {
            Ok(application) => return Ok(application),
            Err(error) if error.is_not_found() => {}
            Err(error) => return Err(error.into()),
        }
    }
    let summary = find_by_name(client, name_or_id)
        .await?
        .ok_or_else(|| CliError::application_not_found(name_or_id))?;
    Ok(client.application(summary.id.as_str()).await?)
}

/// One wait for the daemon, reporting through `progress`: a spinner task,
/// or an operation's timeline. While it lives, `--wait-timeout` bounds the
/// command instead of `--timeout` (see [`Waiting`]). Reads back off from
/// `POLL_INTERVAL` to `MAX_POLL_INTERVAL`, and, once the daemon answered,
/// failures that reading again may fix, such as the daemon restarting, are
/// shown as progress instead of ending the wait.
pub(crate) struct Wait<P = ProgressTask> {
    /// What the wait reports its progress through.
    pub(crate) progress: P,
    /// The pause before the next read, growing as the wait goes on.
    interval: Duration,
    /// When the pause under way ends, kept if it is cut short so the next
    /// pause or [`Wait::resume`] finishes it rather than starting over.
    paused_until: Option<time::Instant>,
    /// Whether the daemon answered a read yet: until then, a failure is more
    /// likely a wrong endpoint than a restart, and ends the wait.
    answered: Cell<bool>,
    /// Bounds the command by `--wait-timeout` instead of `--timeout` while it
    /// lives.
    _waiting: Waiting,
}

impl Wait {
    /// Starts a wait shown as a spinner task labelled `label`.
    pub(crate) fn start(console: &mut Console, label: &str) -> Self {
        Self::new(console.start_task(label))
    }

    /// The code of `operation`'s failure when it is one the daemon retries
    /// on its own while the operation is its environment's latest.
    pub(crate) fn retryable(operation: &Operation) -> Option<DiagnosticCode> {
        operation
            .error_code
            .as_deref()
            .filter(|_| operation.state == OperationState::Failed)
            .and_then(DiagnosticCode::parse)
            .filter(|code| code.retryable())
    }

    /// The progress shown while the daemon retries `operation`, which failed
    /// with `code`.
    ///
    /// ```text
    /// attempt 2 failed with docker_unavailable, retry from 2026-01-03T11:35:10.000Z
    /// ```
    pub(crate) fn retrying(operation: &Operation, code: DiagnosticCode) -> String {
        let retry = operation.retry_at_ms().map_or_else(
            || "waiting for retry".to_owned(),
            |at| {
                format!(
                    "retry from {}",
                    piqueld_client::observability::UtcTime(at).rfc3339()
                )
            },
        );
        format!("attempt {} failed with {code}, {retry}", operation.attempt)
    }
}

impl<P: Progress> Wait<P> {
    /// Starts a wait reporting through `progress`.
    pub(crate) fn new(progress: P) -> Self {
        Self {
            progress,
            interval: POLL_INTERVAL,
            paused_until: None,
            answered: Cell::new(false),
            _waiting: Waiting::start(),
        }
    }

    /// `result`'s value, or `None` after a failure that reading again may
    /// fix, once the daemon answered a read of this wait.
    pub(crate) fn read<T>(
        &self,
        result: std::result::Result<T, impl Into<CliError>>,
    ) -> Result<Option<T>> {
        match result.map_err(Into::into) {
            Ok(value) => {
                self.answered.set(true);
                Ok(Some(value))
            }
            Err(error) if error.is_unavailable() && self.answered.get() => {
                Waiting::failed(error.code_name());
                self.progress.show(&format!("{error}; retrying"));
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Sleeps until the next read, twice as long each time up to
    /// `MAX_POLL_INTERVAL`. Cancel-safe: a pause cut short ends at the same
    /// time when resumed.
    pub(crate) async fn pause(&mut self) {
        let interval = self.interval;
        let until = *self
            .paused_until
            .get_or_insert_with(|| time::Instant::now() + interval);
        wait::pause(until).await;
        self.paused_until = None;
        self.interval = (self.interval * 2).min(MAX_POLL_INTERVAL);
    }

    /// Finishes a pause cut short, if any, before reading again.
    pub(crate) async fn resume(&mut self) {
        if self.paused_until.is_some() {
            self.pause().await;
        }
    }

    /// Whether the daemon retries `operation`'s failure on its own: its code
    /// is retryable, and it is still its environment's latest operation. A
    /// deleted environment retries nothing.
    pub(crate) async fn retried(&self, client: &Client, operation: &Operation) -> Result<bool> {
        let Some(code) = Wait::retryable(operation) else {
            return Ok(false);
        };
        let detail = match client
            .environment_detail(operation.environment_id.as_str())
            .await
        {
            Err(error) if error.is_not_found() => return Ok(false),
            detail => detail,
        };
        let Some(detail) = self.read(detail)? else {
            return Ok(true);
        };
        let latest = detail
            .latest_operation
            .is_some_and(|latest| latest.id == operation.id);
        if latest {
            Waiting::failed(code.to_string());
            self.progress.show(&Wait::retrying(operation, code));
        }
        Ok(latest)
    }
}

impl Console {
    /// Follows an operation's timeline, showing its steps live, until it is
    /// terminal. Returns an `ErrorKind::Operation` error unless it succeeded or
    /// was superseded.
    pub(crate) async fn wait_for_operation(
        &mut self,
        client: &Client,
        operation_id: &str,
    ) -> Result<Operation> {
        self.wait_for_operation_until(client, operation_id, async |operation| {
            Ok(Settled::Done(operation))
        })
        .await
    }
}

/// Whether a terminal operation's caller is done waiting.
pub(crate) enum Settled<T> {
    /// The wait is over, with this result.
    Done(T),
    /// Keep waiting; the message is shown as progress.
    Waiting(String),
}

impl Console {
    /// Follows an operation like [`Self::wait_for_operation`], through a
    /// [`Wait`] shown as its timeline. A failure the daemon retries on its own
    /// keeps the wait going, until the timeline shows the retry or another
    /// operation replaces it. Once it succeeded or was superseded, `settle`
    /// decides whether waiting is over; while it is not, `settle` runs again
    /// each `SETTLE_INTERVAL`, or as soon as the timeline changes, so a retry
    /// that ends differently counts.
    pub(crate) async fn wait_for_operation_until<T>(
        &mut self,
        client: &Client,
        operation_id: &str,
        mut settle: impl AsyncFnMut(Operation) -> Result<Settled<T>>,
    ) -> Result<T> {
        let mut wait = Wait::new(self.follow_timeline(operation_id));
        let mut timelines = TimelineFollower::new(client, operation_id);
        let mut timeline = timelines.next(&mut wait).await?;
        loop {
            wait.progress.update(&timeline);
            if !timeline.operation.state.terminal() {
                timeline = timelines.next(&mut wait).await?;
                continue;
            }
            if wait.retried(client, &timeline.operation).await? {
                if let Ok(next) = time::timeout(SETTLE_INTERVAL, timelines.next(&mut wait)).await {
                    timeline = next?;
                }
                continue;
            }
            let outcome = OperationProgress::outcome(&timeline.operation);
            let settled = match finish_operation(timeline.operation.clone()) {
                Ok(operation) => wait.read(settle(operation).await),
                Err(error) => {
                    wait.progress.finish(outcome, None);
                    return Err(error);
                }
            };
            match settled {
                Ok(Some(Settled::Done(value))) => {
                    wait.progress.finish(outcome, None);
                    return Ok(value);
                }
                Ok(Some(Settled::Waiting(waiting))) => wait.progress.show(&waiting),
                Ok(None) => {}
                Err(error) => {
                    wait.progress
                        .finish(TaskOutcome::Failed, Some(&error.to_string()));
                    return Err(error);
                }
            }
            if let Ok(next) = time::timeout(SETTLE_INTERVAL, timelines.next(&mut wait)).await {
                timeline = next?;
            }
        }
    }
}

/// Follows an operation's timeline from its stream, or by polling every
/// `POLL_INTERVAL` when the daemon refuses the stream for having too many
/// open. Its reads go through a [`Wait`]: once the daemon answered, a
/// stream that fails or ends is reopened.
struct TimelineFollower<'a> {
    /// The client to read through.
    client: &'a Client,
    /// The operation to follow.
    operation_id: &'a str,
    /// Where the next timeline comes from.
    source: TimelineSource,
}

/// Where a [`TimelineFollower`] reads timelines from.
enum TimelineSource {
    /// No stream is open: the next read opens one.
    Closed,
    /// A stream, ended unless it sends anything, even a keep-alive, by this
    /// instant: kept across reads cancelled before it, so frequent waits
    /// don't keep a stale stream open.
    Streaming(TimelineStream, time::Instant),
    /// Polling instead; the next poll is due at this instant.
    Polling(time::Instant),
}

impl<'a> TimelineFollower<'a> {
    /// Starts following `operation_id`, with no stream open.
    fn new(client: &'a Client, operation_id: &'a str) -> Self {
        Self {
            client,
            operation_id,
            source: TimelineSource::Closed,
        }
    }

    /// The operation's timeline as it next changed; the first call returns
    /// it as it is. Reads go through `wait`, so once the daemon answered, a
    /// failure is retried after `wait` pauses; an ended stream is reopened
    /// then too. Cancel-safe: a cancelled call loses nothing received.
    async fn next<P: Progress>(&mut self, wait: &mut Wait<P>) -> Result<Timeline> {
        loop {
            let next = match &mut self.source {
                TimelineSource::Closed => {
                    wait.resume().await;
                    let Ok(opened) = time::timeout(
                        STREAM_IDLE,
                        self.client.operation_timeline_stream(self.operation_id),
                    )
                    .await
                    else {
                        wait.pause().await;
                        continue;
                    };
                    match opened {
                        Err(ClientError::Api { status, .. })
                            if status == StatusCode::SERVICE_UNAVAILABLE =>
                        {
                            self.source = TimelineSource::Polling(time::Instant::now());
                        }
                        opened => match wait.read(opened)? {
                            Some(stream) => {
                                self.source = TimelineSource::Streaming(
                                    stream,
                                    time::Instant::now() + STREAM_IDLE,
                                );
                            }
                            None => wait.pause().await,
                        },
                    }
                    continue;
                }
                TimelineSource::Streaming(stream, idle) => {
                    let received = time::timeout_at(*idle, stream.next()).await.ok().flatten();
                    if matches!(received, Some(Ok(_))) {
                        *idle = time::Instant::now() + STREAM_IDLE;
                    }
                    match received {
                        Some(Ok(None)) => continue,
                        Some(Ok(Some(timeline))) => Ok(timeline),
                        Some(Err(error)) => Err(error),
                        None => {
                            self.source = TimelineSource::Closed;
                            wait.pause().await;
                            continue;
                        }
                    }
                }
                TimelineSource::Polling(due) => {
                    wait::pause(*due).await;
                    *due = time::Instant::now() + POLL_INTERVAL;
                    self.client.operation_timeline(self.operation_id).await
                }
            };
            if let Some(timeline) = wait.read(next)? {
                return Ok(timeline);
            }
            if matches!(self.source, TimelineSource::Streaming(..)) {
                self.source = TimelineSource::Closed;
            }
            wait.pause().await;
        }
    }
}

/// Accepts `Succeeded` and `Superseded` terminal states; any other state becomes an
/// operation error whose details carry the full operation for the error report.
pub(crate) fn finish_operation(operation: Operation) -> Result<Operation> {
    if matches!(
        operation.state,
        OperationState::Succeeded | OperationState::Superseded
    ) {
        Ok(operation)
    } else {
        let message = format!("operation ended in state {}", operation.state);
        Err(CliError::new(ErrorKind::Operation, message)
            .with_details(json!({"operation": operation})))
    }
}

impl Console {
    /// Polls until `resource` returns 404, which is the success condition.
    /// Meanwhile tracks the delete operations for progress and fails early if one
    /// ends unsuccessfully. A 404 for an operation itself is tolerated.
    pub(crate) async fn wait_for_deletion<T, F>(
        &mut self,
        client: &Client,
        resource: impl Fn() -> F,
        operation_ids: &[String],
    ) -> Result<()>
    where
        F: Future<Output = std::result::Result<T, ClientError>>,
    {
        let mut wait = Wait::start(
            self,
            operation_ids.first().map_or("deletion", String::as_str),
        );
        'poll: loop {
            match resource().await {
                Err(error) if error.is_not_found() => {
                    wait.progress.finish(TaskOutcome::Succeeded, "deleted");
                    return Ok(());
                }
                result => {
                    if wait.read(result)?.is_none() {
                        wait.pause().await;
                        continue;
                    }
                }
            }
            for operation_id in operation_ids {
                let operation = match client.operation(operation_id).await {
                    Err(error) if error.is_not_found() => continue,
                    result => wait.read(result)?,
                };
                let Some(operation) = operation else {
                    wait.pause().await;
                    continue 'poll;
                };
                let message = OperationProgress::message(&operation);
                wait.progress.update(&message);
                if operation.state.terminal()
                    && !wait.retried(client, &operation).await?
                    && let Err(error) = finish_operation(operation)
                {
                    wait.progress.finish(TaskOutcome::Failed, &message);
                    return Err(error);
                }
            }
            wait.pause().await;
        }
    }
}

/// Maps operations onto progress-task messages and outcomes.
struct OperationProgress;
impl OperationProgress {
    /// One-line progress text: its state, and what it is doing.
    ///
    /// ```text
    /// running, phase "remove_service", resource "web"  →  running · Remove service web
    /// ```
    fn message(operation: &Operation) -> String {
        let mut message = operation.state.to_string();
        if let Some(phase) = operation.phase {
            message.push_str(" · ");
            message.push_str(phase.label());
        }
        if let Some(resource) = &operation.resource {
            message.push(' ');
            message.push_str(resource);
        }
        message
    }
    /// Superseded operations are shown as skipped rather than failed.
    fn outcome(operation: &Operation) -> TaskOutcome {
        match operation.state {
            OperationState::Succeeded => TaskOutcome::Succeeded,
            OperationState::Superseded => TaskOutcome::Skipped,
            OperationState::Requested
            | OperationState::Running
            | OperationState::Failed
            | OperationState::Cancelled => TaskOutcome::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Quiet;

    impl Progress for Quiet {
        fn show(&self, _: &str) {}
    }

    #[tokio::test]
    async fn a_pause_cut_short_ends_when_it_would_have() {
        let mut wait = Wait::new(Quiet);
        let started = time::Instant::now();
        time::timeout(POLL_INTERVAL / 2, wait.pause())
            .await
            .expect_err("the pause outlasts the timeout");
        wait.resume().await;
        let paused = started.elapsed();
        assert!(paused >= POLL_INTERVAL, "{paused:?}");
        assert!(paused < POLL_INTERVAL * 3 / 2, "{paused:?}");
        assert_eq!(wait.interval, POLL_INTERVAL * 2);
    }
}
