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
        config: &mut DaemonConfig,
        telemetry: crate::telemetry::Telemetry,
        tailnet: crate::tailnet::TailnetControl,
        cancellation: CancellationToken,
    ) -> Result<(Self, crate::auth::Auth, JoinHandle<Result<(), StoreError>>), StartupError> {
        let (store, journaled) = Self::open_store(config, &telemetry).await?;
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
        if config.ingress.tunnel.credentials.is_none() {
            Self::restore_tunnel(&ingress, &store).await?;
        }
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
            .with_build_machine(docker.build_machine().clone())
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
                        background.restore_dns_providers().await;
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

    /// Waits until Docker Engine answers as a single-node Swarm manager,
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
                        "connected to Docker Engine as a single-node Swarm manager"
                    );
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

    /// Configures the Docker Engine client, which builds on the build machine
    /// the configuration file pins, if any. Logs failures to remove stale
    /// Buildx registrations. The service applies a stored one instead (see
    /// [`Self::apply_build_machine`]). Neither need be reachable yet:
    /// `establish_swarm` waits for Docker and its socket, and registering the
    /// build machine only records its address.
    async fn connect_docker(config: &DaemonConfig) -> Result<BollardDocker, StartupError> {
        let docker =
            BollardDocker::connect(&config.docker.socket).map_err(StartupError::ConfigureDocker)?;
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
    /// set none, and returns where each comes from. Before the first account
    /// exists, a stored dashboard address private traffic can't
    /// serve is logged and forgotten, so the default origin applies. A
    /// stored MCP or webhook hostname that collides with
    /// another of the installation's hostnames is logged and left unused.
    ///
    /// # Errors
    /// When the store can't be read, the configuration file's own addresses
    /// collide, or, once the first account exists, the stored dashboard address
    /// isn't served.
    async fn resolve(store: &Store, config: &mut DaemonConfig) -> Result<Self, StartupError> {
        let mut stored = store.addresses().await?;
        let public_url = match (&config.auth.public_url, stored.origin()) {
            (Some(_), _) => SettingSource::Configured,
            (None, Some(url)) => {
                let mut candidate = config.clone();
                let switches = store.settings().ingress;
                candidate.ingress.private.dashboard_hostname = stored.dashboard_hostname.clone();
                let applied = candidate
                    .ingress
                    .check_dashboard(switches.private)
                    .map_err(StartupError::from)
                    .and_then(|()| Ok(piqueld_config::AuthConfig::validate_origin(&url)?));
                match applied {
                    Ok(origin) => {
                        candidate.auth.public_url = Some(origin.origin().ascii_serialization());
                        *config = candidate;
                        SettingSource::Changed
                    }
                    Err(error) if store.auth_initialized().await? => return Err(error),
                    Err(error) => {
                        tracing::error!(error = %error.chain_line(), %url, "the stored dashboard address is not served; forgetting it and serving the default address");
                        let kept = piqueld_store::Addresses {
                            dashboard_hostname: None,
                            public_url: None,
                            ..stored.clone()
                        };
                        store
                            .set_addresses(piqueld_store::Actor::Setup, &kept, None)
                            .await?;
                        SettingSource::Default
                    }
                }
            }
            (None, None) => SettingSource::Default,
        };
        config.check_mcp_hostname()?;
        let mcp_hostname = Self::resolve_hostname(config, PublicHostname::Mcp, &mut stored);
        let webhook_hostname =
            Self::resolve_hostname(config, PublicHostname::Webhooks, &mut stored);
        Ok(Self {
            public_url,
            mcp_hostname,
            webhook_hostname,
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
mod tests {
    use super::*;
    use piqueld_store::Actor;

    #[tokio::test]
    async fn stale_buildx_files_do_not_block_local_startup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut config = DaemonConfig::validated_default().expect("default");
        config.server.data_dir = dir.path().to_owned();
        config.docker.socket = dir.path().join("docker.sock");
        std::fs::write(
            dir.path().join(piqueld_docker::RemoteBuilder::DIRECTORY),
            "stale",
        )
        .expect("file instead of a directory");
        let client = ApplicationService::connect_docker(&config)
            .await
            .expect("local startup");
        assert!(
            client
                .build_machine()
                .current()
                .expect("no failure")
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_stored_dashboard_binds_the_private_gateway_unless_the_file_overrides_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open_unsynced(dir.path().join("state.db"))
            .await
            .expect("open store");
        let hostname = Hostname::parse("dashboard.example.com").expect("hostname");
        let stored = piqueld_store::Addresses {
            dashboard_hostname: Some(hostname.clone()),
            ..piqueld_store::Addresses::default()
        };
        store
            .set_addresses(Actor::Setup, &stored, None)
            .await
            .expect("store");
        let mut config = DaemonConfig::validated_default().expect("default");
        store.assume_settings(|settings| {
            settings.ingress.private = true;
        });
        let sources = AddressSources::resolve(&store, &mut config)
            .await
            .expect("resolve");
        assert_eq!(sources.public_url, SettingSource::Changed);
        assert_eq!(config.public_url(), "https://dashboard.example.com");
        assert_eq!(config.ingress.private.dashboard_hostname, Some(hostname));

        let mut override_config =
            DaemonConfig::from_toml("[auth]\npublic_url = 'https://other.example.com'")
                .expect("override");
        AddressSources::resolve(&store, &mut override_config)
            .await
            .expect("resolve override");
        assert_eq!(override_config.public_url(), "https://other.example.com");
        assert_eq!(override_config.ingress.private.dashboard_hostname, None);
    }

    #[tokio::test]
    async fn a_stored_dashboard_the_gateway_cant_serve_is_forgotten_until_an_account_exists() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open_unsynced(dir.path().join("state.db"))
            .await
            .expect("open store");
        let mcp_only = piqueld_store::Addresses {
            mcp_hostname: Some(Hostname::parse("mcp.example.com").expect("hostname")),
            ..piqueld_store::Addresses::default()
        };
        let stored = piqueld_store::Addresses {
            dashboard_hostname: Some(Hostname::parse("dashboard.example.com").expect("hostname")),
            ..mcp_only.clone()
        };
        store
            .set_addresses(Actor::Setup, &stored, None)
            .await
            .expect("store");
        let mut config = DaemonConfig::validated_default().expect("default");
        let sources = AddressSources::resolve(&store, &mut config)
            .await
            .expect("resolve");
        assert_eq!(sources.public_url, SettingSource::Default);
        assert_eq!(config.public_url(), "http://localhost:7845");
        assert_eq!(config.ingress.private.dashboard_hostname, None);
        assert_eq!(store.addresses().await.expect("read"), mcp_only);

        store
            .set_addresses(Actor::Setup, &stored, None)
            .await
            .expect("store");
        let user = piqueld_core::auth::User {
            id: "alice".into(),
            username: "alice".into(),
            display_name: String::new(),
        };
        store
            .seed_auth_user(&user, &piqueld_core::access::Grants::admin())
            .await;
        let mut claimed = DaemonConfig::validated_default().expect("default");
        AddressSources::resolve(&store, &mut claimed)
            .await
            .expect_err("an installation with accounts keeps its address");
    }

    #[tokio::test]
    async fn stored_addresses_apply_only_where_the_file_sets_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open_unsynced(dir.path().join("state.db"))
            .await
            .expect("open store");
        let mcp = Hostname::parse("mcp.example.com").expect("hostname");
        let hooks = Hostname::parse("hooks.example.com").expect("hostname");
        let stored = piqueld_store::Addresses {
            dashboard_hostname: None,
            public_url: Some("https://piqueld.tail.ts.net/".into()),
            mcp_hostname: Some(mcp.clone()),
            webhook_hostname: Some(hooks.clone()),
        };
        store
            .set_addresses(Actor::Setup, &stored, None)
            .await
            .expect("store addresses");

        let mut unpinned = DaemonConfig::validated_default().expect("default config");
        let sources = AddressSources::resolve(&store, &mut unpinned)
            .await
            .expect("resolve unpinned");
        assert_eq!(
            sources,
            AddressSources {
                public_url: SettingSource::Changed,
                mcp_hostname: SettingSource::Changed,
                webhook_hostname: SettingSource::Changed,
            }
        );
        assert_eq!(unpinned.public_url(), "https://piqueld.tail.ts.net");
        assert_eq!(unpinned.ingress.mcp_hostname, Some(mcp));
        assert_eq!(unpinned.ingress.webhook_hostname, Some(hooks));

        let mut collision = DaemonConfig::validated_default().expect("default config");
        collision.ingress.mcp_hostname =
            Some(Hostname::parse("piqueld.tail.ts.net").expect("hostname"));
        AddressSources::resolve(&store, &mut collision)
            .await
            .expect_err("stored URL conflicts with configured MCP hostname");

        let mut configured = DaemonConfig::validated_default().expect("default config");
        configured.auth.public_url = Some("https://pinned.example.com".into());
        configured.ingress.webhook_hostname =
            Some(Hostname::parse("mcp.example.com").expect("hostname"));
        let sources = AddressSources::resolve(&store, &mut configured)
            .await
            .expect("resolve pinned");
        assert_eq!(
            sources,
            AddressSources {
                public_url: SettingSource::Configured,
                mcp_hostname: SettingSource::Default,
                webhook_hostname: SettingSource::Configured,
            }
        );
        assert_eq!(configured.public_url(), "https://pinned.example.com");
        assert_eq!(configured.ingress.mcp_hostname, None);
    }
}
