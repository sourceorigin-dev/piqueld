//! Daemon status and dependency probes.

use super::{ApplicationError, ApplicationService, readiness::Readiness};
use crate::ingress::GatewayHealth;
use piqueld_core::access::Scope;
use piqueld_core::api::{
    DependencyStatus, DnsStatus, HostConfiguration, ReadinessStatus, SystemStatus,
};
use piqueld_core::settings::{
    APPS_HOSTNAME, INGRESS_PRIVATE, PUSH_HEARTBEAT, PUSH_HEARTBEAT_MISSES, PUSH_HEARTBEAT_PAUSED,
    PushSettings, SettingSpec,
};
use std::time::Duration;

/// Bounds the storage probe of a readiness check.
const DATABASE_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// Bounds the Docker and Swarm probes of a readiness check together.
const RUNTIME_PROBE_TIMEOUT: Duration = Duration::from_secs(6);

impl ApplicationService {
    /// Returns daemon identity and version information, with the tailnet node,
    /// DNS providers and DNS-01 certificates, previews against their limits
    /// and telemetry receivers, naming only `readable` applications, and the
    /// built images.
    pub async fn system_status(&self, readable: &Scope) -> SystemStatus {
        let previews = self
            .store
            .preview_usage(readable)
            .await
            .inspect_err(|error| log_error!(WARN, *error, "could not count previews"))
            .ok();
        SystemStatus {
            status: "running".into(),
            api_version: "v1".into(),
            daemon_version: piqueld_core::version::NUMBER.into(),
            version: Some(piqueld_core::version::Version::current()),
            instance_id: self.store.instance_id().to_string(),
            tailscale: self.tailnet_status(),
            dns: self.dns_status().await,
            previews,
            images: self
                .images
                .as_ref()
                .map_or_default(|status| status.borrow().clone()),
            snapshots: Some(piqueld_core::api::SnapshotLimits {
                max_upload_bytes: self.store.settings().snapshots.max_upload_bytes,
                max_tree_bytes: self.sources.checkouts().max_bytes(),
                max_files: crate::git::Checkouts::FILES as u64,
            }),
            telemetry: self.telemetry_status(readable).await,
            builder: self
                .build_machine
                .registered()
                .map(|builder| builder.status()),
            mcp_url: self
                .mcp_hostname
                .as_ref()
                .map(|hostname| format!("https://{hostname}/api/v1/mcp")),
        }
    }

    /// The DNS providers piqueld has loaded, as of their latest zone
    /// discovery, and the DNS-01 certificates; empty without managed ingress.
    pub(super) async fn dns_status(&self) -> DnsStatus {
        match &self.ingress {
            Some(ingress) => Readiness::of_dns(ingress.dns_status().await),
            None => DnsStatus::default(),
        }
    }

    /// Checks every DNS provider's credentials and zones now, returning the
    /// updated providers and certificates.
    pub async fn refresh_dns(&self) -> DnsStatus {
        match &self.ingress {
            Some(ingress) => Readiness::of_dns(ingress.refresh_dns().await),
            None => DnsStatus::default(),
        }
    }

    /// Returns the host's settings, read-only, and every daemon setting in
    /// effect now.
    /// # Errors
    /// Returns an error if no host configuration was supplied at construction.
    pub fn host_configuration(&self) -> Result<HostConfiguration, ApplicationError> {
        let mut view = self.configuration()?.view.clone();
        view.settings = self.settings();
        Ok(view)
    }

    /// Every daemon setting in effect now, with its value and source.
    #[must_use]
    pub fn settings(&self) -> Vec<piqueld_core::api::Setting> {
        self.store.setting_views()
    }

    /// Sets the daemon setting `key` to `value`, or resets it to its default
    /// when `None`; it applies at once (see `Store::set_setting`).
    /// # Errors
    /// Refusal, a restart in progress, an unknown setting, a value it doesn't
    /// take or one that doesn't apply here, an apps node name that the
    /// dashboard node or a private route's Tailscale Service has, or storage
    /// errors.
    pub async fn set_setting(
        &self,
        author: impl Into<piqueld_store::Author<'_>>,
        key: &str,
        value: Option<serde_json::Value>,
    ) -> Result<piqueld_core::api::Setting, ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        self.apply_setting_locked(author, key, value).await
    }

    /// Applies a setting with the caller's routing and address lock held.
    pub(super) async fn apply_setting_locked(
        &self,
        author: impl Into<piqueld_store::Author<'_>>,
        key: &str,
        value: Option<serde_json::Value>,
    ) -> Result<piqueld_core::api::Setting, ApplicationError> {
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        if SettingSpec::find(key).is_ok_and(|spec| spec.key == INGRESS_PRIVATE)
            && value.as_ref().and_then(serde_json::Value::as_bool) != Some(true)
        {
            if self
                .configuration
                .as_ref()
                .is_some_and(|config| config.daemon.ingress.private.dashboard_hostname.is_some())
            {
                return Err(ApplicationError::DashboardInUse(
                    "Move the dashboard off its private hostname before turning off private traffic.",
                ));
            }
            if (self.rollback_address().await?)
                .is_some_and(|previous| previous.dashboard_hostname.is_some())
            {
                return Err(ApplicationError::DashboardMovePending);
            }
        }
        if let Ok(spec) = SettingSpec::find(key)
            && spec.key == APPS_HOSTNAME
            && !self
                .configuration()
                .is_ok_and(|config| config.daemon.settings.pins(APPS_HOSTNAME))
            && let Ok(name) = serde_json::from_value(value.clone().unwrap_or(spec.default_value()))
        {
            self.check_apps_hostname(&name).await?;
        }
        let setting = self.store.set_setting(author, key, value).await?;
        match setting.key.as_str() {
            PushSettings::ENABLED => self.push.wake(),
            PUSH_HEARTBEAT | PUSH_HEARTBEAT_PAUSED | PUSH_HEARTBEAT_MISSES => {
                self.push.wake_heartbeat();
            }
            _ => {}
        }
        let limit = self.store.settings().checkouts.max_bytes();
        let checkouts = self.sources.checkouts();
        if checkouts.max_bytes() != limit.get() {
            checkouts.resize(limit);
        }
        Ok(setting)
    }

    /// The attached host configuration.
    pub(super) fn configuration(&self) -> Result<&super::Configuration, ApplicationError> {
        self.configuration
            .as_deref()
            .ok_or(ApplicationError::ConfigurationUnavailable)
    }

    /// Probes storage, Docker, and Swarm using bounded deadlines. Ingress
    /// routes are limited to the environments of `readable` applications.
    pub async fn readiness(&self, readable: &Scope) -> ReadinessStatus {
        let (database, runtime) = tokio::join!(
            tokio::time::timeout(DATABASE_PROBE_TIMEOUT, self.store.probe()),
            tokio::time::timeout(RUNTIME_PROBE_TIMEOUT, self.runtime.readiness())
        );
        let database = database.is_ok_and(|result| result.is_ok());
        let (docker, swarm) = runtime.unwrap_or((false, false));
        let mut ingress = self.ingress_readiness(self.ingress_status().await);
        ingress.routes = self
            .store
            .readable_routes(readable, ingress.routes)
            .await
            .unwrap_or_else(|error| {
                log_error!(
                    WARN,
                    error,
                    "could not limit ingress routes to readable applications"
                );
                Vec::new()
            });
        ReadinessStatus {
            ingress,
            ready: database && docker && swarm,
            database: DependencyStatus::new(database, "Database is unavailable or timed out"),
            docker: DependencyStatus::new(docker, "Docker Engine is unavailable or timed out"),
            swarm: DependencyStatus::new(
                swarm,
                "A compatible single-node Swarm manager is required",
            ),
        }
    }

    /// Managed ingress status; empty when the daemon runs no ingress.
    pub(super) async fn ingress_status(&self) -> GatewayHealth {
        match &self.ingress {
            Some(ingress) => ingress.status().await,
            None => GatewayHealth::default(),
        }
    }

    /// Whether managed ingress is enabled, which compiled targets attach to.
    pub(super) fn ingress_enabled(&self) -> bool {
        self.ingress
            .as_ref()
            .is_some_and(|ingress| ingress.enabled())
    }
}
