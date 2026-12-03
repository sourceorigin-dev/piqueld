//! Production service construction and reconciliation startup.

use super::ApplicationService;
use super::StartupError;
use crate::{operations::OperationError, reconcile::Controller};
use piqueld_config::DaemonConfig;
use piqueld_core::ErrorChain as _;
use piqueld_core::Phase;
use piqueld_core::manifest::Hostname;
use piqueld_core::wait;
use piqueld_docker::{BollardDocker, DockerApi};
use piqueld_store::{Store, StoreError};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Notify, task::JoinHandle};
use tokio_util::sync::CancellationToken;
use tracing::info;

/// First wait between attempts to ensure the Swarm; it grows up to
/// [`MAX_SWARM_RETRY_DELAY`].
const INITIAL_SWARM_RETRY_DELAY: Duration = Duration::from_secs(1);
/// Longest wait between attempts to reach Docker as a Swarm manager, and so
/// how long readiness, which probes Docker directly, can report ready before
/// reconciliation starts.
const MAX_SWARM_RETRY_DELAY: Duration = Duration::from_secs(10);

impl ApplicationService {
    /// Opens persistence, initializes authentication, and starts reconciliation and
    /// ingress once Docker is a Swarm manager, serving without it until then.
    ///
    /// The process must hold its data-directory lock and bind its listeners first.
    /// Cancelling the token stops both workers; join the returned task before
    /// releasing the lock. A controller failure cancels the token. Operations wait
    /// until `establish_swarm` reaches a manager; readiness reports ready up to
    /// `MAX_SWARM_RETRY_DELAY` before then.
    /// # Errors
    /// Returns contextual storage, authentication, or client initialization errors.
    pub async fn start(
        config: &DaemonConfig,
        telemetry: crate::telemetry::Telemetry,
        cancellation: CancellationToken,
    ) -> Result<(Self, crate::auth::Auth, JoinHandle<Result<(), StoreError>>), StartupError> {
        let (store, journaled) = Self::open_store(config, &telemetry).await?;
        let auth = crate::auth::Auth::initialize(&store, config).await?;
        let reserved = Self::installation_hostnames(config)?;
        for hostname in store.reserve_installation_hostnames(&reserved).await? {
            tracing::error!(%hostname, "route hostname is reserved for the piqueld website or its webhooks; the gateway will not publish it");
        }
        let docker = Arc::new(Self::connect_docker(config).await?);
        Self::follow_machines(&store, docker.nodes());
        store.interrupt_actions(None).await?;
        store.resume_volume_removals().await?;
        store.restart_failure_windows().await?;
        let ingress = Arc::new(crate::ingress::Ingress::from_config(
            config,
            Arc::clone(&store),
        )?);
        let sources = Arc::new(
            crate::git::Sources::open(&config.server.data_dir)
                .await
                .map_err(StartupError::PrepareSources)?
                .configured(config),
        );
        let wake = Arc::new(Notify::new());
        let reconciler = Controller::new(
            Arc::clone(&docker),
            Arc::clone(&store),
            Arc::clone(&sources),
        )
        .with_config(config)
        .with_ingress(Arc::clone(&ingress))
        .with_telemetry(telemetry.sockets().cloned());
        let service = Self::new(store, reconciler.runtime(Arc::clone(&wake)), sources)?
            .with_image_status(reconciler.image_status())
            .with_docker(&docker)
            .with_configuration(config)
            .with_ingress(Arc::clone(&ingress))
            .with_webhook_hostname(config.ingress.webhook_hostname.clone())
            .with_public_url(config.public_url())
            .with_telemetry(telemetry)
            .with_shutdown(cancellation.clone());
        let webhook_listener = ingress
            .bind_webhooks()
            .await
            .map_err(StartupError::BindWebhooks)?;
        let traffic = ingress.bind_traffic().await?;
        service.record_start(config).await?;
        let auto_initialize_swarm = config.docker.auto_initialize_swarm;
        let background = service.clone();
        let controller = tokio::spawn(async move {
            let _cancel_on_drop = cancellation.clone().drop_guard();
            let runtime = async {
                let ready = background
                    .establish_swarm(&docker, auto_initialize_swarm, &cancellation)
                    .await
                    .inspect_err(|_| cancellation.cancel())?;
                if !ready {
                    return Ok(());
                }
                let reconcile = async {
                    let result = reconciler.run(wake, None, cancellation.child_token()).await;
                    cancellation.cancel();
                    result
                };
                let (result, (), (), ()) = tokio::join!(
                    reconcile,
                    reconciler.run_image_cleanup(cancellation.child_token()),
                    reconciler.run_volume_survey(cancellation.child_token()),
                    ingress.run(cancellation.child_token()),
                );
                result
            };
            let (result, (), (), (), (), (), _) = tokio::join!(
                runtime,
                background.observe_notifications(cancellation.child_token()),
                background.deliver_notifications(cancellation.child_token()),
                background.sync(cancellation.child_token()),
                background.serve_webhooks(webhook_listener, cancellation.child_token()),
                background.export_telemetry(journaled, cancellation.child_token()),
                futures_util::future::OptionFuture::from(
                    traffic.map(|traffic| traffic.run(cancellation.child_token()))
                )
            );
            result
        });
        Ok((service, auth, controller))
    }

    /// Waits until Docker Engine answers as its Swarm's only manager,
    /// initializing one when `auto_initialize`, however long that takes.
    /// Attempts are journaled under one daemon-scoped `ensure_swarm` action,
    /// with failures recorded as retries backing off up to
    /// `MAX_SWARM_RETRY_DELAY`. Returns whether Swarm is ready: `false` once
    /// `cancellation` fires.
    async fn establish_swarm(
        &self,
        docker: &BollardDocker,
        auto_initialize: bool,
        cancellation: &CancellationToken,
    ) -> Result<bool, StoreError> {
        let action = self
            .store
            .begin_action(None, Phase::EnsureSwarm, None)
            .await?;
        let mut delay = INITIAL_SWARM_RETRY_DELAY;
        let mut attempt = 0_u32;
        let error = loop {
            attempt = attempt.saturating_add(1);
            self.store.action_request(&action, attempt).await?;
            let result = tokio::select! {
                () = cancellation.cancelled() => break OperationError::Cancelled,
                result = docker.ensure_swarm(auto_initialize) => result,
            };
            let diagnostic = match result {
                Ok(_) => {
                    self.store.finish_action(&action, None).await?;
                    info!(
                        auto_initialize_swarm = auto_initialize,
                        "connected to Docker Engine as its Swarm's manager"
                    );
                    Self::warn_swarm_address(docker).await;
                    return Ok(true);
                }
                Err(error) => OperationError::from(error).diagnostic(),
            };
            self.store
                .action_retry(&action, attempt, delay, &diagnostic)
                .await?;
            tracing::warn!(
                diagnostic_id = %diagnostic.id,
                attempt,
                retry_delay_ms = delay.as_secs_f64() * 1000.0,
                "Docker Swarm is not ready; deployments wait for it"
            );
            tokio::select! {
                () = cancellation.cancelled() => break OperationError::Cancelled,
                () = wait::pause(delay) => {}
            }
            delay = delay.saturating_mul(2).min(MAX_SWARM_RETRY_DELAY);
        };
        self.store
            .finish_action(&action, Some(error.diagnostic()))
            .await?;
        Ok(false)
    }

    /// Records this start, then reports the roll-back it follows, if any.
    /// A report that can't be sent is logged rather than stopping the
    /// daemon, and is sent on the next start.
    async fn record_start(&self, config: &DaemonConfig) -> Result<(), StartupError> {
        self.store
            .record_daemon_started(env!("CARGO_PKG_VERSION"))
            .await
            .map_err(StartupError::RecordStart)?;
        if let Err(error) = crate::backup::Backups::new(&config.server.data_dir)
            .report_roll_back(&self.store)
            .await
        {
            tracing::error!(error = error.chain(), "failed to report the roll-back");
        }
        Ok(())
    }

    /// Keeps `nodes`, the Swarm's other machines, those `store` has, now and
    /// after every change, for as long as the store runs.
    fn follow_machines(store: &Store, nodes: &Arc<piqueld_docker::Nodes>) {
        let mut changes = store.machine_changes();
        let nodes = Arc::clone(nodes);
        let set = move |machines: &[piqueld_core::machines::Machine]| {
            nodes.set_machines(machines.iter().filter_map(|machine| {
                Some((machine.name.clone(), machine.settings.docker.clone()?))
            }));
        };
        set(&changes.borrow_and_update());
        tokio::spawn(async move {
            while changes.changed().await.is_ok() {
                set(&changes.borrow_and_update());
            }
        });
    }

    /// Warns when the Swarm advertises another address than
    /// `docker.swarm_address`, where no other machine can stay joined, until
    /// `piqueld swarm recreate` re-creates it.
    async fn warn_swarm_address(docker: &BollardDocker) {
        let (address, _) = docker.machine_health().await;
        if address.needs_recreate() {
            tracing::warn!(
                advertised = address.advertised,
                configured = address.configured,
                "the Swarm advertises another address than docker.swarm_address, so other machines can't stay joined; stop piqueld and run `piqueld swarm recreate`"
            );
        }
    }

    /// Configures the Docker Engine client, which builds on the build machine
    /// when one is configured. Neither need be reachable yet:
    /// `establish_swarm` waits for Docker and its socket, and registering the
    /// build machine only records its address.
    async fn connect_docker(config: &DaemonConfig) -> Result<BollardDocker, StartupError> {
        let docker = BollardDocker::connect(&config.docker.socket)
            .map_err(StartupError::ConfigureDocker)?
            .with_nodes(Arc::new(piqueld_docker::Nodes::new(
                config.docker.swarm_address,
            )));
        let Some(remote) = &config.build.remote else {
            return Ok(docker);
        };
        let builder = piqueld_docker::RemoteBuilder::register(remote, &config.server.data_dir)
            .await
            .map_err(StartupError::RegisterBuilder)?;
        Ok(docker.with_builder(builder))
    }

    /// Opens the control-plane state, records the daemon settings the
    /// configuration file sets and what the installation offers those that
    /// need it, starts `telemetry` export now that
    /// it names the installation, so even a start that fails later is
    /// exported, and reads where the journal stands before this start
    /// changes it.
    async fn open_store(
        config: &DaemonConfig,
        telemetry: &crate::telemetry::Telemetry,
    ) -> Result<(Arc<Store>, piqueld_store::JournalPosition), StartupError> {
        let store = Store::open(config.server.database_path())
            .await
            .map_err(StartupError::OpenStore)?;
        store.configure_settings(config.settings.clone(), config.requirements());
        info!(path = %config.server.database_path().display(), "opened control-plane state");
        telemetry.start(store.instance_id());
        let journaled = store.journal_position().await?;
        if let Some(sockets) = telemetry.sockets() {
            for id in sockets.environments() {
                if matches!(store.get(&id).await, Err(StoreError::NotFound)) {
                    sockets.remove(&id);
                }
            }
        }
        telemetry.receive(store.telemetry_receivers()).await?;
        Ok((Arc::new(store), journaled))
    }

    /// The hostnames the installation serves itself, which application routes
    /// may not claim, nor their subdomains: the website's, which could
    /// otherwise act on its passkeys or cookies, the dashboard's, and the
    /// webhooks'.
    fn installation_hostnames(config: &DaemonConfig) -> Result<Vec<Hostname>, StartupError> {
        let website = piqueld_config::AuthConfig::validate_origin(config.public_url())?
            .domain()
            .and_then(|host| Hostname::parse_canonical(host).ok());
        let dashboard = config.ingress.private.dashboard_hostname.clone();
        let webhooks = config.ingress.webhook_hostname.clone();
        let hostnames: std::collections::BTreeSet<_> = website
            .into_iter()
            .chain(dashboard)
            .chain(webhooks)
            .collect();
        Ok(hostnames.into_iter().collect())
    }
}
