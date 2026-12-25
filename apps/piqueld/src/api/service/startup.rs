//! Production service construction and reconciliation startup.

use super::ApplicationService;
use super::StartupError;
use super::addresses::PublicHostname;
use crate::{operations::OperationError, reconcile::Controller};
use piqueld_config::DaemonConfig;
use piqueld_core::ErrorChain as _;
use piqueld_core::Phase;
use piqueld_core::api::SettingSource;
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
    /// Initializes authentication on the state [`Self::open_store`] opened, and
    /// starts reconciliation and ingress once Docker is a Swarm manager, serving without it until then.
    ///
    /// The process must hold its data-directory lock and bind its listeners first.
    /// Cancelling the token stops both workers; join the returned task before
    /// releasing the lock. A controller failure cancels the token. Operations wait
    /// until `establish_swarm` reaches a manager; readiness reports ready up to
    /// `MAX_SWARM_RETRY_DELAY` before then.
    /// # Errors
    /// Returns contextual storage, authentication, or client initialization errors.
    pub async fn start(
        config: &mut DaemonConfig,
        (store, journaled): (Arc<Store>, piqueld_store::JournalPosition),
        telemetry: crate::telemetry::Telemetry,
        tailnet: crate::tailnet::TailnetControl,
        cancellation: CancellationToken,
    ) -> Result<(Self, crate::auth::Auth, JoinHandle<Result<(), StoreError>>), StartupError> {
        let address_sources = AddressSources::resolve(&store, config).await?;
        let tokens = crate::auth::TokenPolicy::new(config, Some(tailnet.clone()));
        let auth = crate::auth::Auth::initialize(&store, config, tokens).await?;
        let reserved = Self::installation_hostnames(config)?;
        for hostname in store.reserve_installation_hostnames(&reserved).await? {
            tracing::error!(%hostname, "route hostname is reserved for the piqueld website, its webhooks or its MCP endpoint; the gateway will not publish it");
        }
        let docker = Arc::new(Self::connect_docker(config).await?);
        store.interrupt_actions(None).await?;
        store.resume_volume_removals().await?;
        store.restart_failure_windows().await?;
        let ingress = Arc::new(crate::ingress::Ingress::from_config(
            config,
            Arc::clone(&store),
        )?);
        Self::restore_tunnel(&ingress, &store, &config.ingress.tunnel).await?;
        let pinned = config.ingress.public_addresses.is_some();
        Self::restore_public_addresses(&ingress, &store, pinned).await?;
        Self::restore_acme(&ingress, &store, &config.ingress.acme.pinned()).await?;
        let sources = Arc::new(
            crate::git::Sources::open_with_ssh(
                &config.server.data_dir,
                Arc::clone(&store),
                &config.checkouts,
            )
            .await?,
        );
        let wake = Arc::new(Notify::new());
        let reconciler = Controller::new(
            Arc::clone(&docker),
            Arc::clone(&store),
            Arc::clone(&sources),
        )
        .with_ingress(Arc::clone(&ingress))
        .with_telemetry(telemetry.sockets().cloned());
        let service = Self::new(store, reconciler.runtime(Arc::clone(&wake)), sources)?
            .with_image_status(reconciler.image_status())
            .with_docker(&docker)
            .with_configuration(config)
            .with_ingress(Arc::clone(&ingress))
            .with_webhook_hostname(config.ingress.webhook_hostname.clone())
            .with_mcp_hostname(config.ingress.mcp_hostname.clone())
            .with_public_url(&config.public_url())
            .with_address_sources(address_sources)
            .with_telemetry(telemetry)
            .with_tailnet(tailnet)
            .with_shutdown(cancellation.clone());
        let webhook_listener = ingress
            .bind_webhooks()
            .await
            .map_err(StartupError::BindWebhooks)?;
        let traffic = ingress.bind_traffic().await?;
        Box::pin(service.apply_build_machine(None)).await?;
        service.apply_telemetry_export().await;
        service.restore_dns_providers().await;
        service.apply_machines().await;
        service.record_start(config).await?;
        if let Err(error) = service
            .store
            .check_apps_routes(&service.apps_hostname())
            .await
        {
            log_error!(ERROR, error, "the apps node's name failed its check");
        }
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
                let reconcile: futures_util::future::BoxFuture<'_, _> = Box::pin(async {
                    let result = reconciler.run(wake, None, cancellation.child_token()).await;
                    cancellation.cancel();
                    result
                });
                let (result, (), (), (), ()) = tokio::join!(
                    reconcile,
                    reconciler.run_build_limit(cancellation.child_token()),
                    reconciler.run_image_cleanup(cancellation.child_token()),
                    reconciler.run_volume_survey(cancellation.child_token()),
                    async {
                        background.apply_tailnet_services().await;
                        Box::pin(ingress.run(cancellation.child_token())).await;
                    },
                );
                result
            };
            let (result, (), (), (), (), (), (), (), ()) = tokio::join!(
                runtime,
                background.watch_updates(cancellation.child_token()),
                background.watch_update_runs(cancellation.child_token()),
                background.observe_notifications(cancellation.child_token()),
                background.deliver_notifications(cancellation.child_token()),
                background.sync(cancellation.child_token()),
                background.serve_webhooks(webhook_listener, cancellation.child_token()),
                background.export_telemetry(journaled, cancellation.child_token()),
                traffic.run(cancellation.child_token())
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
            .record_daemon_started(piqueld_core::version::NUMBER)
            .await
            .map_err(StartupError::RecordStart)?;
        if let Err(error) = crate::backup::Backups::new(&config.server.data_dir)
            .report_roll_back(&self.store)
            .await
        {
            log_error!(ERROR, error, "failed to report the roll-back");
        }
        Ok(())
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
    /// the configuration file pins, if any. Logs failures to remove stale
    /// Buildx registrations. The service applies a stored one instead (see
    /// [`Self::apply_build_machine`]). Neither need be reachable yet:
    /// `establish_swarm` waits for Docker and its socket, and registering the
    /// build machine only records its address.
    async fn connect_docker(config: &DaemonConfig) -> Result<BollardDocker, StartupError> {
        let docker = BollardDocker::connect(&config.docker.socket)
            .map_err(StartupError::ConfigureDocker)?
            .with_nodes(Arc::new(piqueld_docker::Nodes::new(
                config.docker.swarm_address,
            )));
        let data_dir = &config.server.data_dir;
        if let Err(error) = piqueld_docker::RemoteBuilder::remove_registrations(data_dir).await {
            log_error!(WARN, error, "could not remove stale Buildx registrations");
        }
        if let Some(remote) = &config.build.remote {
            let builder = piqueld_docker::RemoteBuilder::register(remote, data_dir)
                .await
                .map_err(StartupError::RegisterBuilder)?;
            docker.build_machine().replace(Some(Arc::new(builder)));
        }
        Ok(docker)
    }

    /// Opens the control-plane state with the configuration file's settings,
    /// starts `telemetry` export, so even a start that fails later is
    /// exported, and reads where the journal stands before this start changes
    /// it. Call it before the dashboard node joins the tailnet. A stored node
    /// this version can't read is left to [`Self::apply_tailnet_node`].
    ///
    /// # Errors
    /// Storage errors, or a dashboard node that would run, set by
    /// `[tailscale]` or stored, named like the apps node.
    pub async fn open_store(
        config: &DaemonConfig,
        telemetry: &crate::telemetry::Telemetry,
    ) -> Result<(Arc<Store>, piqueld_store::JournalPosition), StartupError> {
        let mut store = Store::open(config.server.database_path())
            .await
            .map_err(StartupError::OpenStore)?;
        store.configure_settings(config.settings.clone(), config.requirements());
        store.upgrade_renamed_settings().await?;
        info!(path = %config.server.database_path().display(), "opened control-plane state");
        telemetry.start(store.instance_id());
        let journaled = store.journal_position().await?;
        let destinations = config
            .notifications
            .destinations
            .iter()
            .map(|destination| piqueld_store::ConfiguredDestination {
                name: destination.name.clone(),
                settings: destination.settings.clone(),
                url: zeroize::Zeroizing::new(destination.url.expose().to_owned()),
            })
            .collect();
        store
            .configure_notification_destinations(destinations)
            .await?;
        if let Some(sockets) = telemetry.sockets() {
            for id in sockets.environments() {
                if matches!(store.get(&id).await, Err(StoreError::NotFound)) {
                    sockets.remove(&id);
                }
            }
        }
        telemetry.receive(store.telemetry_receivers()).await?;
        let apps = store.settings().ingress.apps_hostname;
        config.check_apps_hostname(&apps)?;
        if config.tailscale.enabled.is_none() {
            let node = match store.tailnet_node().await {
                Err(StoreError::CorruptSource(_)) => None,
                node => node?,
            };
            if let Some(node) = node {
                node.check_name(&apps)?;
            }
        }
        Ok((Arc::new(store), journaled))
    }

    /// The hostnames the installation serves itself, which application routes
    /// may not claim, nor their subdomains: the website's, which could
    /// otherwise act on its passkeys or cookies, the dashboard's, the
    /// webhooks' and the MCP endpoint's.
    fn installation_hostnames(config: &DaemonConfig) -> Result<Vec<Hostname>, StartupError> {
        let website = piqueld_config::AuthConfig::validate_origin(&config.public_url())?
            .domain()
            .and_then(|host| Hostname::parse_canonical(host).ok());
        let dashboard = config.ingress.private.dashboard_hostname.clone();
        let webhooks = config.ingress.webhook_hostname.clone();
        let mcp = config.ingress.mcp_hostname.clone();
        let hostnames: std::collections::BTreeSet<_> = website
            .into_iter()
            .chain(dashboard)
            .chain(webhooks)
            .chain(mcp)
            .collect();
        Ok(hostnames.into_iter().collect())
    }
}

/// Where each address piqueld serves itself at comes from: the
/// configuration file, the stored addresses, or the default.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AddressSources {
    /// Where `auth.public_url` comes from. The configuration file sets it
    /// directly, through `ingress.private.dashboard_hostname`, or through
    /// `[tailscale]`.
    pub public_url: SettingSource,
    /// Where `ingress.mcp_hostname` comes from.
    pub mcp_hostname: SettingSource,
    /// Where `ingress.webhook_hostname` comes from.
    pub webhook_hostname: SettingSource,
}

impl AddressSources {
    /// Applies the stored addresses to `config` where its configuration file
    /// set none, and returns where each comes from. A pending dashboard move
    /// `config` doesn't serve is rolled back if the previous address applies.
    /// Any other stored address that can't apply is logged, and before the
    /// first account exists, a stored dashboard address is forgotten.
    ///
    /// # Errors
    /// When the store can't be read, the file's own addresses collide, the
    /// file turns off the only thing serving the address it sets, or, once
    /// an account exists, the dashboard would no longer be served.
    async fn resolve(store: &Store, config: &mut DaemonConfig) -> Result<Self, StartupError> {
        let stored = store.addresses().await?;
        let mut served = Self::serve_dashboard(store, config, stored).await;
        if let Some(moved) = store.dashboard_move().await? {
            let origin = match &served {
                Ok((served, _)) => served.served_origin().map_err(|error| error.chain_line()),
                Err(error) => Err(error.chain_line()),
            };
            let problem = match origin {
                Ok(origin) if origin == moved.destination => None,
                Ok(origin) => Some(format!(
                    "piqueld's configuration serves the dashboard at {origin} instead"
                )),
                Err(problem) => Some(problem),
            };
            if let Some(problem) = problem {
                served = Self::serve_dashboard(store, config, moved.previous).await;
                if served.is_ok() {
                    tracing::error!(%problem, destination = %moved.destination, "rolling back the pending dashboard move");
                    store
                        .roll_back_dashboard_move(piqueld_store::Actor::Daemon, &problem)
                        .await?;
                } else {
                    tracing::error!(%problem, destination = %moved.destination, "the pending dashboard move can't be served");
                }
            }
        }
        let public_url;
        (*config, public_url) = served?;
        let mut stored = store.addresses().await?;
        let mcp_hostname = Self::resolve_hostname(config, PublicHostname::Mcp, &mut stored);
        let webhook_hostname =
            Self::resolve_hostname(config, PublicHostname::Webhooks, &mut stored);
        Ok(Self {
            public_url,
            mcp_hostname,
            webhook_hostname,
        })
    }

    /// `config` with the dashboard address of `stored` where its configuration
    /// file sets none, and where the address comes from. Before the first
    /// account exists, a stored dashboard address private traffic can't
    /// serve is logged and forgotten, so the default origin applies.
    ///
    /// # Errors
    /// When the store can't be read, the dashboard's address and the
    /// configuration file's MCP hostname collide, the file turns off the only
    /// thing serving the address it sets, or, once the first account exists,
    /// the dashboard would no longer be served.
    pub(super) async fn serve_dashboard(
        store: &Store,
        config: &DaemonConfig,
        stored: piqueld_store::Addresses,
    ) -> Result<(DaemonConfig, SettingSource), StartupError> {
        let mut config = config.clone();
        let node_off = Self::turns_node_off(store, &config).await?;
        let public_url = match (&config.auth.public_url, stored.origin()) {
            (Some(url), _) => {
                Self::check_node(node_off, &config, url)?;
                SettingSource::Configured
            }
            (None, Some(url)) => {
                let mut candidate = config.clone();
                let switches = store.settings().ingress;
                candidate.ingress.private.dashboard_hostname = stored.dashboard_hostname.clone();
                let applied = (candidate.ingress.check_dashboard(switches.private))
                    .map_err(StartupError::from)
                    .and_then(|()| Ok(piqueld_config::AuthConfig::canonical_origin(&url)?))
                    .and_then(|origin| {
                        Self::check_node(node_off, &candidate, &origin)?;
                        Ok(origin)
                    });
                match applied {
                    Ok(origin) => {
                        candidate.auth.public_url = Some(origin);
                        config = candidate;
                        SettingSource::Changed
                    }
                    Err(error) if store.auth_initialized().await? => return Err(error),
                    Err(error) => {
                        tracing::error!(error = %error.chain_line(), %url, "the stored dashboard address is not served; forgetting it and serving the default address");
                        let kept = piqueld_store::Addresses {
                            dashboard_hostname: None,
                            public_url: None,
                            ..stored
                        };
                        store
                            .set_addresses(piqueld_store::Actor::Setup, &kept, None)
                            .await?;
                        SettingSource::Default
                    }
                }
            }
            (None, None) => {
                if store.auth_initialized().await? {
                    Self::check_node(node_off, &config, &config.public_url())?;
                }
                SettingSource::Default
            }
        };
        config.check_mcp_hostname()?;
        Ok((config, public_url))
    }

    /// Checks that a start with `config` would serve the dashboard at
    /// `previous`, the address a rollback of the pending move restores.
    ///
    /// # Errors
    /// When the store can't be read, or `config` doesn't allow the address or
    /// turns off the node that alone serves it.
    pub(super) async fn check_rollback(
        store: &Store,
        config: &DaemonConfig,
        previous: piqueld_store::Addresses,
    ) -> Result<(), StartupError> {
        let mut config = config.clone();
        config.auth.public_url = previous.origin();
        config.ingress.private.dashboard_hostname = previous.dashboard_hostname;
        (config.ingress).check_dashboard(store.settings().ingress.private)?;
        config.check_mcp_hostname()?;
        let origin = config.served_origin()?;
        Self::check_node(
            Self::turns_node_off(store, &config).await?,
            &config,
            &origin,
        )
    }

    /// Checks that something still serves the dashboard at `url` when
    /// `node_off` says `config` turns its node off.
    fn check_node(node_off: bool, config: &DaemonConfig, url: &str) -> Result<(), StartupError> {
        let origin = piqueld_config::AuthConfig::validate_origin(url)?;
        if node_off && Self::needs_node(config, &origin) {
            return Err(StartupError::DashboardNodeOff(url.into()));
        }
        Ok(())
    }

    /// Whether `config` turns off a node this installation has: one saved in
    /// `store`, or one that has run with this data directory.
    async fn turns_node_off(store: &Store, config: &DaemonConfig) -> Result<bool, StartupError> {
        if !config.tailscale.is_off() {
            return Ok(false);
        }
        let state = config.server.tailscale_dir().join("tailscaled.state");
        Ok(store.tailnet_node().await?.is_some()
            || (tokio::fs::try_exists(state).await).map_err(StartupError::NodeState)?)
    }

    /// Whether `config` serves the dashboard at `origin` only through a
    /// tailnet node: a `ts.net` address or localhost, which neither the
    /// private gateway nor the localhost listener serves. The gateway serves
    /// its hostname on port 443 only, and the listener serves localhost and
    /// the names a reverse proxy forwards to it.
    fn needs_node(config: &DaemonConfig, origin: &url::Url) -> bool {
        origin.host_str().is_some_and(|host| {
            let gateway = config.ingress.private.dashboard_hostname.as_ref();
            let mut proxied = config.server.allowed_hosts.iter();
            let served = gateway.is_some_and(|name| origin.as_str() == format!("https://{name}/"))
                || config.server.listener_port().is_some()
                    && (host == "localhost" || proxied.any(|name| name.eq_ignore_ascii_case(host)));
            !served && (host == "localhost" || host.ends_with(".ts.net"))
        })
    }

    /// Applies the stored `address` to `config` where its configuration file
    /// set none, unless it collides with another of the installation's
    /// hostnames, which is logged, and returns where it comes from.
    fn resolve_hostname(
        config: &mut DaemonConfig,
        address: PublicHostname,
        stored: &mut piqueld_store::Addresses,
    ) -> SettingSource {
        if address.configured(config).is_some() {
            return SettingSource::Configured;
        }
        let Some(hostname) = address.stored(stored).take() else {
            return SettingSource::Default;
        };
        *address.configured(config) = Some(hostname);
        if let Err(error) = address.check(config) {
            tracing::error!(error = %error.chain_line(), setting = address.setting(), "the stored hostname is not served");
            *address.configured(config) = None;
            SettingSource::Default
        } else {
            SettingSource::Changed
        }
    }
}

#[cfg(test)]
mod tests;
