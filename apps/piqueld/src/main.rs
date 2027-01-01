//! Process entry point for the piqueld daemon.

use anyhow::{Context, Result};
use axum::{extract::connect_info::Connected, serve::IncomingStream};
use clap::Parser;
use piqueld::api::ApplicationService;
use piqueld::api::http::{self, ApiState, UiAssets, UnixPeer};
use piqueld::auth::Auth;
use piqueld::backup::{Backups, Chosen, CompatibleRestore};
use piqueld::cli::{Args, Command, DEFAULT_CONFIG_PATH};
use piqueld::ingress::{DashboardSocket, Ingress, McpSocket};
use piqueld::tailnet::{
    Node, ProgramPath, Supervisor, TailnetControl, TailnetError, TailnetLookup, Whois,
};
use piqueld::telemetry::{Sockets, Telemetry};
use piqueld_config::{ConfigError, DaemonConfig};
use piqueld_core::{ErrorChain as _, wait};
use std::{net::SocketAddr, path::PathBuf, sync::Arc};
use tokio::net::{TcpListener, UnixListener};
use tokio_util::sync::CancellationToken;
use tracing::info;

/// How [`serve`] ended once its tasks finished.
enum Exit {
    /// Stopped cleanly on a shutdown signal.
    Stopped,
    /// Stopped cleanly so the service manager restarts the daemon.
    Restart,
}
/// A served listener, which ends after shutdown or on failure.
type ApiTask = tokio::task::JoinHandle<Result<(), std::io::Error>>;
/// Time open connections get to finish after shutdown is requested.
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(10);
/// Time every task gets to stop after shutdown is requested, well within
/// the NixOS unit's `TimeoutStopSec`. A second signal exits at once instead.
const SHUTDOWN_DEADLINE: std::time::Duration = std::time::Duration::from_mins(1);
/// Time queued telemetry gets to reach its collectors on exit.
const TELEMETRY_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// Runs a one-shot [`Command`], or the daemon until a shutdown signal.
#[tokio::main]
#[expect(clippy::print_stdout, reason = "the daemon binary reports on stdout")]
async fn main() -> Result<()> {
    let args = Args::parse();
    match &args.command {
        Some(Command::Doctor {
            fix,
            remove,
            yes,
            install,
        }) => {
            use piqueld::updater::policy::Policy;

            let config = load_config(args.config.as_deref(), DaemonConfig::load_structural)?;
            let action = if *install {
                Policy::Offer
            } else if *fix {
                Policy::Install
            } else if *remove {
                Policy::Remove
            } else {
                return piqueld::doctor::check(&config).await;
            };
            anyhow::ensure!(
                args.config.is_none(),
                "policy changes use the installed service's configuration"
            );
            action.apply(&config, *yes)
        }
        Some(Command::CheckConfig { config }) => {
            DaemonConfig::check(config)
                .with_context(|| format!("failed to check configuration {}", config.display()))?;
            println!("configuration {} is valid", config.display());
            Ok(())
        }
        Some(Command::TailnetLoginUrl) => {
            let config = load_config(args.config.as_deref(), DaemonConfig::load_structural)?;
            println!("{}", Node::login_url(&config).await?);
            Ok(())
        }
        Some(Command::Restore {
            backup,
            data_dir,
            check,
        }) => {
            let data_dir = match data_dir {
                Some(data_dir) => data_dir.clone(),
                None => {
                    load_config(args.config.as_deref(), DaemonConfig::load)?
                        .server
                        .data_dir
                }
            };
            let manifest = Backups::new(&data_dir)
                .restore(backup, *check)
                .await
                .with_context(|| format!("failed to restore {}", backup.display()))?;
            let what = format!(
                "{} (schema {}, instance {})",
                backup.display(),
                manifest.schema_version,
                manifest.instance_id
            );
            if *check {
                println!("backup {what} is valid");
            } else {
                println!("restored backup {what} into {}", data_dir.display());
            }
            Ok(())
        }
        Some(Command::RestoreCompatible {
            backup,
            replace_damaged,
        }) => {
            let config = load_config(args.config.as_deref(), DaemonConfig::load_structural)?;
            let socket = &config.docker.socket;
            let data_dir = &config.server.data_dir;
            let chosen = backup.as_deref().map(|backup| Chosen {
                backup,
                replace_damaged: *replace_damaged,
            });
            let rolled_back = Backups::new(data_dir)
                .restore_compatible(chosen, async |instance| {
                    let stopped = Ingress::stop_offline(socket, instance).await?;
                    println!("stopped {stopped} ingress containers");
                    Ok(())
                })
                .await
                .with_context(|| format!("failed to roll back {}", data_dir.display()))?;
            match rolled_back {
                CompatibleRestore::Unneeded => {
                    println!("nothing to roll back in {}", data_dir.display());
                }
                CompatibleRestore::Finished => {
                    println!("finished the interrupted restore in {}", data_dir.display());
                }
                CompatibleRestore::Restored {
                    backup,
                    manifest,
                    aside,
                    damage,
                } => {
                    if let Some(why) = damage {
                        println!("the database it replaces is damaged: {why}");
                    }
                    println!(
                        "restored backup {} (schema {}); the state it replaced is in {}",
                        backup.display(),
                        manifest.schema_version,
                        aside.display()
                    );
                }
            }
            Ok(())
        }
        Some(Command::SchemaVersion { database }) => {
            let version = if *database {
                let config = load_config(args.config.as_deref(), DaemonConfig::load_structural)?;
                Backups::new(&config.server.data_dir)
                    .schema_version()
                    .await?
            } else {
                piqueld_store::SCHEMA_VERSION
            };
            println!("{version}");
            Ok(())
        }
        Some(Command::ManagedBuild) => args
            .managed_build()
            .map(|directory| println!("{}", directory.display())),
        Some(Command::Update {
            action,
            version,
            from,
            request,
        }) => {
            args.update(
                action.as_ref(),
                version.as_deref(),
                from.as_deref(),
                request.as_deref(),
            )
            .await
        }
        None => Box::pin(run_daemon(&args)).await,
    }
}

/// Starts telemetry, serves the daemon and flushes telemetry on exit. Exits
/// with [`piqueld_core::RESTART_EXIT_CODE`] when the daemon requested a
/// restart.
async fn run_daemon(args: &Args) -> Result<()> {
    let config = load_config(args.config.as_deref(), DaemonConfig::load)?;
    let telemetry = Telemetry::new(&config.telemetry, Sockets::new(&config.server.data_dir))
        .context("failed to prepare telemetry export")?;
    telemetry
        .init_tracing(args.open_log_file()?)
        .context("failed to initialize tracing")?;
    let result = Box::pin(serve(config, telemetry.clone())).await;
    telemetry.shutdown(TELEMETRY_GRACE).await;
    match result {
        Ok(Exit::Stopped) => Ok(()),
        Ok(Exit::Restart) => std::process::exit(i32::from(piqueld_core::RESTART_EXIT_CODE)),
        Err(error) => Err(error),
    }
}

/// Starts the daemon with loaded configuration and runs until a shutdown signal.
/// Tracing is already initialized, exporting through `telemetry`.
///
/// 1. Prepares and locks the data directory and runtime directory and binds every
///    listener, then refuses a data directory an unfinished restore left, and
///    backs it up if its database needs migrating ([`Backups::before_migration`]).
/// 2. Opens the database, joins the tailnet if the configuration file says so,
///    and starts the application service and reconciliation controller.
/// 3. Serves the dashboard/API over TCP and the Unix API socket.
/// 4. After cancellation, waits up to `SHUTDOWN_DEADLINE` for every task, then
///    exits the process; a second shutdown signal exits at once.
async fn serve(mut config: DaemonConfig, telemetry: Telemetry) -> Result<Exit> {
    piqueld_config::directories::prepare_data_dir(&config.server.data_dir)
        .await
        .with_context(|| {
            format!(
                "failed to prepare data directory {}",
                config.server.data_dir.display()
            )
        })?;

    let _lock = piqueld_config::directories::DirectoryLock::acquire(&config.server.data_dir)
        .with_context(|| {
            format!(
                "failed to lock data directory {}",
                config.server.data_dir.display()
            )
        })?;
    let runtime_dir =
        piqueld_config::runtime_dir::RuntimeDir::acquire(&config.server.runtime_dir).await?;
    let listeners = Listeners::bind(&config, &runtime_dir).await?;
    let backups = Backups::new(&config.server.data_dir);
    backups.ensure_restore_complete()?;
    if let Some(backup) = backups.before_migration().await.context(
        "failed to back up the data directory before migrating its database; nothing was migrated",
    )? {
        info!(backup = %backup.display(), "backed up the data directory before migrating its database");
    }
    let state = ApplicationService::open_store(&config, &telemetry).await?;
    let (control, tailnet) = if let Some(node) = Node::join(&mut config).await? {
        let control = TailnetControl::pinned(node.status());
        (control, Tailnet::Pinned(Box::new(node)))
    } else if config.tailscale.is_off() {
        (TailnetControl::off(), Tailnet::Off)
    } else {
        let (control, supervisor) = TailnetControl::connectable(ProgramPath::from_env());
        (control, Tailnet::Connectable(supervisor))
    };

    let cancellation = CancellationToken::new();
    let configured = config.clone();
    let started = async {
        let service = ApplicationService::start(
            &mut config,
            state,
            telemetry.clone(),
            control,
            cancellation.clone(),
        )
        .await?;
        let listeners = listeners.with_gateway(&config).await?;
        Ok::<_, anyhow::Error>((service, listeners))
    }
    .await;
    let ((state, auth, controller), listeners) = match started {
        Ok(started) => started,
        Err(error) => {
            cancellation.cancel();
            if let Err(source) =
                ApplicationService::abandon_dashboard_move(&configured, &format!("{error:#}")).await
            {
                tracing::error!(error = %source.chain_line(), "could not roll back the pending dashboard move");
            }
            if let Tailnet::Pinned(node) = tailnet {
                node.leave().await;
            }
            return Err(error);
        }
    };
    state.apply_tailnet_node().await;

    let signal_cancellation = cancellation.clone();
    let signal_task = tokio::spawn(async move {
        let result = piqueld::handle_shutdown_signals(signal_cancellation.clone()).await;
        signal_cancellation.cancel();
        result
    });

    let service = state.clone();
    let (apis, tailnet_supervisor) = listeners.serve(&config, state, auth, tailnet, &cancellation);

    piqueld::run_until_cancelled(cancellation).await;

    let shutdown = drain_tasks(apis, &service, controller, tailnet_supervisor);
    let Ok(result) = tokio::time::timeout(SHUTDOWN_DEADLINE, shutdown).await else {
        tracing::error!(
            deadline_seconds = SHUTDOWN_DEADLINE.as_secs(),
            "shutdown did not finish in time; exiting with tasks still running"
        );
        telemetry.shutdown(TELEMETRY_GRACE).await;
        std::process::exit(1);
    };
    let signals = if signal_task.is_finished() {
        signal_task
            .await
            .context("signal handler failed")
            .and_then(|result| result.context("signal handler stopped"))
    } else {
        Ok(())
    };
    let restart = service.restart_requested();
    signals.and(result).map(|()| {
        if restart {
            info!(
                exit_code = piqueld_core::RESTART_EXIT_CODE,
                "exiting so the service manager restarts piqueld"
            );
            Exit::Restart
        } else {
            Exit::Stopped
        }
    })
}

/// Joins the HTTP listeners, the tailnet supervisor and the reconciliation
/// controller, whose sync makes changes too. Then closes the service to changes,
/// waits for the running ones, and drains pending audit records. Returns the
/// first of the tasks' errors, once all have ended.
async fn drain_tasks(
    apis: Vec<ApiTask>,
    service: &ApiState,
    controller: tokio::task::JoinHandle<Result<(), piqueld_store::StoreError>>,
    tailnet_supervisor: tokio::task::JoinHandle<Result<(), TailnetError>>,
) -> Result<()> {
    let mut results = Vec::new();
    for api in apis {
        results.push(
            api.await
                .context("HTTP API task failed")
                .and_then(|served| served.context("HTTP API failed")),
        );
    }
    results.push(
        tailnet_supervisor
            .await
            .context("tailnet supervisor failed")
            .and_then(|result| result.map_err(anyhow::Error::from)),
    );
    results.push(
        controller
            .await
            .context("reconciliation controller failed")
            .and_then(|result| result.context("reconciliation controller stopped unexpectedly")),
    );
    service.close_changes().await;
    service.drain_audit(SHUTDOWN_GRACE).await;
    results.into_iter().collect()
}

/// The daemon's tailnet node.
enum Tailnet {
    /// The node `[tailscale]` sets, already logged in.
    Pinned(Box<Node>),
    /// No node: `[tailscale] enabled = false`.
    Off,
    /// The node the API connects, run by its supervisor.
    Connectable(Supervisor),
}

/// Daemon listeners. Gateway sockets bind after the stored addresses apply.
struct Listeners {
    /// The website on `server.listen_mode`'s addresses.
    tcp: Vec<TcpListener>,
    /// The API alone, on the runtime directory's socket.
    unix: UnixListener,
    /// The socket the gateway forwards the dashboard hostname to.
    dashboard: Option<DashboardSocket>,
    /// The socket the gateway forwards the MCP hostname to.
    mcp: Option<McpSocket>,
}

impl Listeners {
    /// Binds the TCP listeners and the API socket in `runtime_dir`.
    async fn bind(
        config: &DaemonConfig,
        runtime_dir: &piqueld_config::runtime_dir::RuntimeDir,
    ) -> Result<Self> {
        Ok(Self {
            tcp: config.server.bind_tcp().await?,
            unix: runtime_dir.bind_api().await?,
            dashboard: None,
            mcp: None,
        })
    }

    /// Binds the dashboard and MCP sockets for the effective hostnames.
    async fn with_gateway(mut self, config: &DaemonConfig) -> Result<Self> {
        self.dashboard = Ingress::bind_dashboard(config)
            .await
            .context("failed to bind the dashboard socket")?;
        self.mcp = Ingress::bind_mcp(config)
            .await
            .context("failed to bind the MCP socket")?;
        Ok(self)
    }

    /// Serves each listener, and the `tailnet` node's, with its router until
    /// `cancellation`. Returns the API tasks and the node's supervisor.
    fn serve(
        self,
        config: &DaemonConfig,
        state: ApiState,
        auth: Auth,
        tailnet: Tailnet,
        cancellation: &CancellationToken,
    ) -> (
        Vec<ApiTask>,
        tokio::task::JoinHandle<Result<(), TailnetError>>,
    ) {
        let ui_assets = UiAssets::resolve();
        log_ui_status(&ui_assets);
        let make_router = {
            let (state, auth) = (state.clone(), auth.clone());
            move |hosts| {
                state
                    .clone()
                    .web_router_with_hosts(ui_assets, auth.clone(), hosts)
            }
        };
        let mut apis: Vec<_> = self
            .tcp
            .into_iter()
            .map(|listener| {
                spawn_api::<_, SocketAddr>(
                    listener,
                    make_router(config.server.allowed_hosts.clone()),
                    cancellation.clone(),
                )
            })
            .collect();
        let tailnet_router = {
            let hosts = config.server.allowed_hosts.clone();
            move |host: String, whois: Arc<dyn TailnetLookup>| {
                let mut hosts = hosts.clone();
                hosts.push(host);
                make_router(hosts).layer(axum::Extension(whois))
            }
        };
        if let Some(dashboard) = self.dashboard {
            let router = tailnet_router(dashboard.hostname.to_string(), dashboard.whois);
            apis.push(spawn_api::<_, UnixPeer>(
                dashboard.listener,
                http::gateway_router(router),
                cancellation.clone(),
            ));
        }
        if let Some(mcp) = self.mcp {
            apis.push(spawn_api::<_, UnixPeer>(
                mcp.listener,
                state.clone().mcp_router(auth.clone(), &mcp.hostname),
                cancellation.clone(),
            ));
        }
        let supervisor = match tailnet {
            Tailnet::Pinned(node) => {
                let router = tailnet_router(node.dns_name().to_owned(), node.whois());
                let (listener, supervisor) = node.listener(cancellation.clone());
                apis.push(spawn_api::<_, SocketAddr>(
                    listener,
                    router,
                    cancellation.clone(),
                ));
                supervisor
            }
            Tailnet::Off => tokio::spawn(std::future::ready(Ok(()))),
            Tailnet::Connectable(supervisor) => {
                let serve = move |host, whois: Arc<Whois>, listener, token| {
                    spawn_api::<_, SocketAddr>(listener, tailnet_router(host, whois), token)
                };
                let (config, cancellation) = (config.clone(), cancellation.clone());
                tokio::spawn(async move {
                    supervisor.run(config, cancellation, serve).await;
                    Ok(())
                })
            }
        };
        apis.push(spawn_api::<_, UnixPeer>(
            self.unix,
            state.api_router(auth),
            cancellation.clone(),
        ));
        (apis, supervisor)
    }
}

/// Reports dashboard availability once at startup so a binary without the
/// embedded bundle is identifiable in the log without probing `/dashboard`.
fn log_ui_status(ui_assets: &UiAssets) {
    match ui_assets {
        UiAssets::Disabled => info!("dashboard disabled: built without a dashboard"),
        UiAssets::Embedded(bundle) => {
            info!(
                assets = bundle.len(),
                "dashboard enabled: bundle is embedded"
            );
        }
    }
}

/// Loads configuration with `load` from `--config` when given, where any
/// failure is fatal. Otherwise reads `DEFAULT_CONFIG_PATH`, falling back to
/// validated built-in defaults only when that file does not exist.
#[expect(clippy::print_stderr, reason = "the daemon binary reports on stderr")]
fn load_config(
    explicit_path: Option<&std::path::Path>,
    load: fn(PathBuf) -> Result<DaemonConfig, ConfigError>,
) -> Result<DaemonConfig> {
    if let Some(path) = explicit_path {
        return load(path.to_path_buf()).with_context(|| {
            format!(
                "failed to load explicitly supplied configuration from {}",
                path.display()
            )
        });
    }

    let default_path = PathBuf::from(DEFAULT_CONFIG_PATH);
    match load(default_path.clone()) {
        Ok(config) => Ok(config),
        Err(ConfigError::Read(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!(
                "{} is absent; using validated built-in defaults. Developers can select the shipped example with --config examples/piqueld.toml",
                default_path.display()
            );
            DaemonConfig::validated_default().context("validated built-in defaults are invalid")
        }
        Err(error) => Err(error).with_context(|| {
            format!(
                "failed to load default configuration from {}",
                default_path.display()
            )
        }),
    }
}

/// Serves `router` on `listener` (plain TCP, the tailnet node's forwarded
/// connections, or a Unix socket) until cancellation, recording each
/// connection's `C` (its peer address, or its Unix credentials) for
/// throttling and host operator checks. In-flight connections get
/// `SHUTDOWN_GRACE` to finish. The task cancels `cancellation` however it ends,
/// a panic included.
fn spawn_api<L, C>(listener: L, router: axum::Router, cancellation: CancellationToken) -> ApiTask
where
    L: axum::serve::Listener,
    L::Addr: std::fmt::Debug,
    C: Clone + Send + Sync + 'static,
    for<'a> C: Connected<IncomingStream<'a, L>>,
{
    info!(address = ?listener.local_addr(), "HTTP API listening");
    tokio::spawn(async move {
        let _cancel_on_drop = cancellation.clone().drop_guard();
        let shutdown = cancellation.clone();
        let serve = IntoFuture::into_future(
            axum::serve(listener, router.into_make_service_with_connect_info::<C>())
                .with_graceful_shutdown(async move { shutdown.cancelled().await }),
        );
        tokio::pin!(serve);
        let grace = async {
            cancellation.cancelled().await;
            wait::pause(SHUTDOWN_GRACE).await;
        };
        tokio::pin!(grace);
        tokio::select! {
            result = &mut serve => result,
            () = &mut grace => {
                tracing::warn!(
                    "HTTP graceful shutdown grace elapsed; closing remaining connections"
                );
                Ok(())
            }
        }
    })
}
