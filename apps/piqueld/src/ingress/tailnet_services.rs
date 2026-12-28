//! Automatic management of Tailscale Services through `api.tailscale.com`,
//! from `[ingress.private.services]` or credentials stored through the API.
//!
//! Owned Services carry `piqueld.dev/installation = <instance_id>` and are
//! tracked in SQLite before creation; hand-defined Services are never
//! overwritten or deleted. After ensuring a Service, piqueld approves the apps
//! node as a host, and when a tag is set without a static `auth_key_file`,
//! mints a single-use auth key to log a waiting apps node in.

use super::{
    Ingress, Result,
    backoff::{BackoffPolicy, Schedule},
    node::Node,
};
use crate::ticker::Ticker;
use piqueld_config::{
    TailscaleApiConfig,
    tailscale::{TailnetTag, TailscaleApi, TailscaleApiError, VipService},
};
use piqueld_core::{
    ErrorChain as _, Phase, api::TailnetServicesApiStatus, manifest::TailnetService,
    observability::DiagnosticCode, tailnet::BackendState,
};
use piqueld_store::now_ms;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

/// Annotation key identifying which piqueld installation owns a Service.
const INSTALLATION_ANNOTATION: &str = "piqueld.dev/installation";
/// Comment shown on Services created by piqueld in the Tailscale admin console.
const MANAGED_COMMENT: &str = "Managed by piqueld";
/// Ports every piqueld Tailscale Service exposes to the apps node.
const SERVICE_PORTS: [&str; 2] = ["tcp:443", "tcp:80"];
/// How often [`Ingress::run_tailnet_services`] checks which Services are due.
const SERVICES_PERIOD: Duration = Duration::from_secs(10);
/// Full repair cadence for every planned Service.
const REPAIR: Duration = Duration::from_mins(5);
/// How often the Tailscale API credentials are checked when healthy.
const CREDENTIAL_CHECK_PERIOD: Duration = Duration::from_hours(1);
/// How quickly a failed Tailscale API credential check or node login is retried.
const CREDENTIAL_RETRY_PERIOD: Duration = Duration::from_mins(1);
/// Backoff after a failed Tailscale Service API change.
const RETRY: BackoffPolicy = BackoffPolicy {
    first_ms: 60 * 1000,
    max_ms: 3600 * 1000,
};

/// Desired state of one Tailscale Service in the Tailscale API.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Action {
    /// Create a missing Service and reconcile ports, tag and host approval
    /// on Services this installation owns.
    Ensure { ports: Vec<String>, dedicated: bool },
    /// Delete the Service if this installation owns it.
    Delete,
}

/// Configured Tailscale Services API manager and its live status.
pub(super) struct TailnetServices {
    /// Stops the pass between actions when credentials are removed or replaced.
    retired: CancellationToken,
    /// Authenticated Tailscale API client.
    api: TailscaleApi,
    /// Optional ACL tag attached to every created Service and minted auth key.
    tag: Option<TailnetTag>,
    /// Latest API credential health check result.
    status: parking_lot::RwLock<TailnetServicesApiStatus>,
    /// When the credentials should next be checked via `list_services`.
    next_check: Mutex<Option<Instant>>,
    /// When an automatic apps-node login may next be attempted.
    next_node_login: Mutex<Option<Instant>>,
    /// Latest automatic enrollment failure while the node waits for login.
    login_error: parking_lot::RwLock<Option<String>>,
    /// Virtual addresses of dedicated Tailscale Services this installation owns.
    addresses: parking_lot::RwLock<BTreeMap<TailnetService, Vec<std::net::IpAddr>>>,
    /// Per-service reconciliation schedule.
    schedule: Mutex<Schedule<TailnetService, Action>>,
    /// Latest per-service failure message, surfaced in route status.
    errors: parking_lot::RwLock<BTreeMap<TailnetService, String>>,
}

impl TailnetServices {
    /// Creates a manager from `config`. When `verified` is true (credentials
    /// were just checked before saving), starts in a healthy state.
    pub(super) fn new(config: &TailscaleApiConfig, verified: bool) -> reqwest::Result<Self> {
        let api = TailscaleApi::new(
            config.oauth_client_id.clone(),
            config.oauth_client_secret.clone(),
        )?;
        let manager = Self::from_api(api, config.tag.clone());
        if verified {
            manager.mark_healthy();
        }
        Ok(manager)
    }

    /// Creates a manager using a pre-built [`TailscaleApi`] (such as one
    /// pointed at a fake server in tests).
    pub(super) fn from_api(api: TailscaleApi, tag: Option<TailnetTag>) -> Self {
        Self {
            retired: CancellationToken::new(),
            api,
            tag,
            status: parking_lot::RwLock::new(TailnetServicesApiStatus {
                healthy: false,
                message: "Waiting for Tailscale API credential check".into(),
            }),
            next_check: Mutex::new(None),
            next_node_login: Mutex::new(None),
            login_error: parking_lot::RwLock::default(),
            addresses: parking_lot::RwLock::new(BTreeMap::new()),
            schedule: Mutex::new(Schedule::new(REPAIR, RETRY)),
            errors: parking_lot::RwLock::new(BTreeMap::new()),
        }
    }

    /// Latest credential and API health status.
    pub(super) fn status(&self) -> TailnetServicesApiStatus {
        let failure = self
            .login_error
            .read()
            .clone()
            .or_else(|| self.errors.read().values().next().cloned());
        failure.map_or_else(
            || self.status.read().clone(),
            |message| TailnetServicesApiStatus {
                healthy: false,
                message,
            },
        )
    }

    /// Latest failure message for `service`, if any.
    pub(super) fn problem(&self, service: &TailnetService) -> Option<String> {
        self.errors.read().get(service).cloned()
    }

    /// Records that a Service was checked and cannot be advertised.
    fn clear_addresses(&self, service: &TailnetService) {
        self.addresses
            .write()
            .entry(service.clone())
            .or_default()
            .clear();
    }

    /// Tags to attach to every Service piqueld creates.
    fn desired_tags(&self) -> Vec<String> {
        self.tag
            .as_ref()
            .map_or_default(|tag| vec![tag.to_string()])
    }

    /// Web ports and the additional TCP ports of the accepted Service route.
    fn desired_ports(route: &piqueld_core::manifest::ValidatedRoute) -> Vec<String> {
        let mut ports: Vec<_> = SERVICE_PORTS
            .iter()
            .filter(|_| route.target.serves_http())
            .map(|port| (*port).to_owned())
            .chain(
                route
                    .tcp_ports
                    .iter()
                    .map(|endpoint| format!("tcp:{}", endpoint.forwarding().0)),
            )
            .collect();
        ports.sort_unstable();
        ports
    }

    /// Records a healthy API interaction.
    fn mark_healthy(&self) {
        let message = match &self.tag {
            Some(tag) => format!("Tailscale API reachable; manages Services with {tag}"),
            None => "Tailscale API reachable; manages Services automatically".into(),
        };
        *self.status.write() = TailnetServicesApiStatus {
            healthy: true,
            message,
        };
    }

    /// Records a failed API interaction.
    fn mark_unhealthy(&self, message: String) {
        *self.status.write() = TailnetServicesApiStatus {
            healthy: false,
            message,
        };
    }
}

impl Ingress {
    /// Checks `config`'s OAuth credentials by listing Tailscale Services,
    /// without changing the running ingress.
    ///
    /// # Errors
    /// Returns client initialization or Tailscale API failures.
    pub async fn check_tailnet_services(
        &self,
        config: &TailscaleApiConfig,
    ) -> std::result::Result<(), TailscaleApiError> {
        let api = TailscaleApi::new(
            config.oauth_client_id.clone(),
            config.oauth_client_secret.clone(),
        )?;
        api.list_services().await?;
        Ok(())
    }

    /// Replaces the live Tailscale Services API manager, applying stored
    /// credential changes without a daemon restart.
    pub fn replace_tailnet_services(&self, config: Option<TailscaleApiConfig>, verified: bool) {
        let replacement = match config {
            Some(config) => match TailnetServices::new(&config, verified) {
                Ok(manager) => Some(Arc::new(manager)),
                Err(error) => {
                    log_error!(
                        ERROR,
                        error,
                        "could not build Tailscale Services API client"
                    );
                    return;
                }
            },
            None => None,
        };
        let mut current = self.tailnet_services.write();
        if let Some(manager) = current.as_ref() {
            manager.retired.cancel();
        }
        *current = replacement;
    }

    /// Every 10 seconds, reconciles Tailscale Services through the Tailscale
    /// API whenever credentials are configured.
    pub(super) async fn run_tailnet_services(&self, cancellation: &CancellationToken) {
        let mut ticks = Ticker::new(SERVICES_PERIOD);
        while ticks.tick(cancellation).await {
            let pass = self.maintain_tailnet_services(Instant::now(), now_ms());
            if cancellation.run_until_cancelled(pass).await.is_none() {
                return;
            }
        }
    }

    /// Runs one pass of Tailscale Service credential verification, automatic
    /// apps-node login, and create/update/approve/delete reconciliation.
    pub(super) async fn maintain_tailnet_services(&self, now: Instant, now_ms: i64) {
        let Some(manager) = self.tailnet_services.read().clone() else {
            return;
        };
        self.check_tailnet_services_credentials(&manager, now).await;
        if manager.retired.is_cancelled() {
            return;
        }
        self.auto_login_apps_node(&manager, now).await;
        if manager.retired.is_cancelled() {
            return;
        }
        let mut plan = match self.plan_tailnet_services().await {
            Ok(plan) => plan,
            Err(error) => {
                log_error!(WARN, error, "could not plan Tailscale Services; will retry");
                return;
            }
        };
        let due = manager.schedule.lock().await.due(&plan, now, now_ms);
        let mut failed = BTreeSet::new();
        for service in &due {
            if manager.retired.is_cancelled() {
                return;
            }
            let Some(action) = plan.get(service) else {
                continue;
            };
            let result = match action {
                Action::Ensure { ports, dedicated } => {
                    self.ensure_tailnet_service(&manager, service, ports, *dedicated)
                        .await
                }
                Action::Delete => self
                    .delete_tailnet_service(&manager, service)
                    .await
                    .map(Some),
            };
            match result {
                Ok(None) => {
                    plan.remove(service);
                }
                Ok(Some(())) => {
                    manager.errors.write().remove(service);
                }
                Err(error) => {
                    let message = error.chain();
                    log_error!(
                        WARN,
                        error,
                        service=%service,
                        "Tailscale Service reconciliation failed; will retry",
                    );
                    manager.errors.write().insert(service.clone(), message);
                    failed.insert(service.clone());
                }
            }
        }
        manager
            .errors
            .write()
            .retain(|service, _| plan.contains_key(service));
        manager
            .schedule
            .lock()
            .await
            .record(plan, &due, failed, now, now_ms);
    }

    /// When the apps node is waiting for login without a static `auth_key_file`
    /// and a tag is configured, mints a single-use preauthorized auth key and
    /// logs the apps node in through its `LocalAPI`.
    async fn auto_login_apps_node(&self, manager: &TailnetServices, now: Instant) {
        let Some(node) = self.node().filter(|node| !node.has_static_auth_key()) else {
            *manager.login_error.write() = None;
            return;
        };
        let Some(tag) = &manager.tag else {
            return;
        };
        if self.health.read().await.private.state != BackendState::NeedsLogin.to_string() {
            *manager.login_error.write() = None;
            return;
        }
        let mut next = manager.next_node_login.lock().await;
        if next.is_some_and(|due| now < due) {
            return;
        }
        *next = Some(now + CREDENTIAL_RETRY_PERIOD);
        let key = match manager.api.create_auth_key(tag, "piqueld apps node").await {
            Ok(key) => key,
            Err(error) => {
                *manager.login_error.write() = Some("Could not register the apps node. Check Auth Keys write access and tag ownership.".into());
                log_error!(
                    WARN,
                    error,
                    "could not mint a Tailscale auth key for the apps node; grant Auth Keys: Write or configure [ingress.private] auth_key_file"
                );
                return;
            }
        };
        if manager.retired.is_cancelled() {
            return;
        }
        if let Err(error) = node.login_with_auth_key(key.as_str()).await {
            *manager.login_error.write() =
                Some("The apps node could not start login. Check the daemon logs.".into());
            log_error!(
                WARN,
                error,
                "could not log the apps node into Tailscale with a minted auth key"
            );
            return;
        }
        *manager.login_error.write() = None;
        tracing::info!(tag=%tag, "started apps node login with a minted auth key");
    }

    /// Verifies the Tailscale OAuth credentials on startup, hourly while
    /// healthy, and every minute while failing.
    async fn check_tailnet_services_credentials(&self, manager: &TailnetServices, now: Instant) {
        let mut next_check = manager.next_check.lock().await;
        if next_check.is_some_and(|due| now < due) {
            return;
        }
        match manager.api.list_services().await {
            Ok(_) => {
                manager.mark_healthy();
                *next_check = Some(now + CREDENTIAL_CHECK_PERIOD);
            }
            Err(error) => {
                let message = error.chain();
                log_error!(
                    WARN,
                    error,
                    "Tailscale Services API credential check failed"
                );
                manager.mark_unhealthy(message);
                *next_check = Some(now + CREDENTIAL_RETRY_PERIOD);
            }
        }
    }

    /// Computes which Tailscale Services should exist and which tracked ones
    /// should be deleted. Waits until the apps node has reported its tailnet
    /// before planning changes, so a restart never deletes Services while the
    /// node is still starting.
    async fn plan_tailnet_services(&self) -> Result<BTreeMap<TailnetService, Action>> {
        let tracked = self.store.tailnet_services().await?;
        let mut plan = BTreeMap::new();
        if self.node().is_none() {
            for service in tracked {
                plan.insert(service, Action::Delete);
            }
            return Ok(plan);
        }
        let Some(tailnet) = self.health.read().await.private.tailnet() else {
            return Ok(plan);
        };
        let applied = self.store.applied_table().await?;
        let desired = self.store.routing_table().await?;
        let served = self.services_in(&applied, &tailnet);
        let wanted = self.services_in(&desired, &tailnet);
        for route in applied.values().flatten() {
            if let Some(service) = self.service_for(route, &tailnet) {
                plan.insert(
                    service,
                    Action::Ensure {
                        ports: TailnetServices::desired_ports(route),
                        dedicated: route.hostname.tailnet_service().is_none(),
                    },
                );
            }
        }
        let names: BTreeSet<_> = served.union(&wanted).map(TailnetService::name).collect();
        for service in tracked {
            if !names.contains(service.name()) {
                plan.insert(service, Action::Delete);
            } else if !served.contains(&service) && !wanted.contains(&service) {
                self.store.release_tailnet_service(&service).await?;
            }
        }
        Ok(plan)
    }

    /// Returns `None` before the first ownership check, or an empty list for
    /// a missing, unowned or unaddressed Service.
    pub(super) fn vip_addresses(&self, service: &TailnetService) -> Option<Vec<std::net::IpAddr>> {
        self.tailnet_services
            .read()
            .as_ref()
            .and_then(|m| m.addresses.read().get(service).cloned())
    }

    /// Ensures `service` exists in Tailscale with this installation's tag and
    /// ports. Only approves the apps node for Services this instance owns.
    /// Returns `None` if the pass was interrupted before approval, so the
    /// next pass retries it as soon as the apps node is ready.
    async fn ensure_tailnet_service(
        &self,
        manager: &TailnetServices,
        service: &TailnetService,
        ports: &[String],
        dedicated: bool,
    ) -> Result<Option<()>> {
        let name = service.to_string();
        let existing = manager.api.get_service(service).await?;
        if manager.retired.is_cancelled() {
            return Ok(None);
        }
        let mut desired = VipService {
            name: name.clone(),
            addrs: Vec::new(),
            comment: MANAGED_COMMENT.to_owned(),
            annotations: BTreeMap::from([(
                INSTALLATION_ANNOTATION.to_owned(),
                self.instance_id.clone(),
            )]),
            ports: ports.to_vec(),
            tags: manager.desired_tags(),
        };
        let mut changed = existing.is_none();
        match existing {
            None => {
                if dedicated {
                    manager.clear_addresses(service);
                }
                self.store.track_tailnet_service(service).await?;
                let journal = self
                    .journal_as(
                        DiagnosticCode::TailnetServicesFailed,
                        Phase::IngressTailnetServiceCreate,
                        &name,
                    )
                    .await?;
                let result = async {
                    journal.request().await?;
                    manager.api.upsert_service(&desired).await?;
                    tracing::info!(service=%service, "created Tailscale Service");
                    Ok(())
                }
                .await;
                journal.finish(result).await?;
            }
            Some(mut current) if self.owns_tailnet_service(&current) => {
                self.store.track_tailnet_service(service).await?;
                desired.addrs.clone_from(&current.addrs);
                desired.annotations.clone_from(&current.annotations);
                current.ports.sort_unstable();
                if current != desired {
                    changed = true;
                    let journal = self
                        .journal_as(
                            DiagnosticCode::TailnetServicesFailed,
                            Phase::IngressTailnetServiceUpdate,
                            &name,
                        )
                        .await?;
                    let result = async {
                        journal.request().await?;
                        manager.api.upsert_service(&desired).await?;
                        tracing::info!(service=%service, "updated Tailscale Service");
                        Ok(())
                    }
                    .await;
                    journal.finish(result).await?;
                }
            }
            Some(_) if dedicated => {
                manager.clear_addresses(service);
                return Err(super::IngressError::UnownedService(name));
            }
            Some(_) => return Ok(Some(())),
        }
        if dedicated {
            let Some(current) = manager.api.get_service(service).await? else {
                manager.clear_addresses(service);
                return Ok(None);
            };
            if !self.owns_tailnet_service(&current) {
                manager.clear_addresses(service);
                return Err(super::IngressError::UnownedService(name));
            }
            let addresses: Vec<_> = current
                .addrs
                .iter()
                .filter_map(|v| v.parse().ok())
                .filter(super::node::Subnet::tailnet_address)
                .collect();
            if addresses.is_empty() {
                manager.clear_addresses(service);
                return Ok(None);
            }
            manager.addresses.write().insert(service.clone(), addresses);
        }
        let Some(device_id) = self.node().and_then(Node::node_id) else {
            return Ok(None);
        };
        if manager.retired.is_cancelled() {
            return Ok(None);
        }
        manager
            .api
            .set_service_device_approval(service, &device_id, true)
            .await?;
        if changed || manager.errors.read().contains_key(service) {
            self.certificates.retry_tailnet_service(service);
        }
        Ok(Some(()))
    }

    /// Deletes a tracked `service` if it still exists and belongs to this
    /// installation, then forgets it from the store.
    async fn delete_tailnet_service(
        &self,
        manager: &TailnetServices,
        service: &TailnetService,
    ) -> Result<()> {
        manager.addresses.write().remove(service);
        let name = service.to_string();
        let existing = manager.api.get_service(service).await?;
        if manager.retired.is_cancelled() {
            return Ok(());
        }
        let Some(current) = existing else {
            self.store.release_tailnet_service(service).await?;
            return Ok(());
        };
        if !self.owns_tailnet_service(&current) {
            self.store.release_tailnet_service(service).await?;
            return Ok(());
        }
        let journal = self
            .journal_as(
                DiagnosticCode::TailnetServicesFailed,
                Phase::IngressTailnetServiceDelete,
                &name,
            )
            .await?;
        let result = async {
            journal.request().await?;
            manager.api.delete_service(service).await?;
            tracing::info!(service=%service, "deleted Tailscale Service");
            Ok(())
        }
        .await;
        journal.finish(result).await?;
        self.store.release_tailnet_service(service).await?;
        Ok(())
    }

    /// Whether `service` carries this installation's ownership annotation.
    fn owns_tailnet_service(&self, service: &VipService) -> bool {
        service.annotations.get(INSTALLATION_ANNOTATION) == Some(&self.instance_id)
    }

    /// Current status of automatic Tailscale Service management, if configured.
    pub fn tailnet_services_status(&self) -> Option<TailnetServicesApiStatus> {
        self.tailnet_services
            .read()
            .as_ref()
            .map(|manager| manager.status())
    }

    /// Why a route on a Tailscale Service fails before certificate issuance:
    /// wrong tailnet domain, or a failed Tailscale API operation.
    pub(super) fn tailnet_route_problem(
        &self,
        route: &piqueld_core::manifest::ValidatedRoute,
        service: &TailnetService,
        private: &piqueld_core::api::PrivateIngressStatus,
    ) -> Option<String> {
        if let Some(tailnet) = private.tailnet()
            && service.tailnet() != &tailnet
        {
            return Some(format!(
                "{} is not in the apps node's tailnet; name it {}.{tailnet}",
                route.hostname,
                service.name()
            ));
        }
        self.tailnet_services
            .read()
            .as_ref()
            .and_then(|manager| manager.problem(service))
            .map(|problem| format!("Tailscale Service failed: {problem}"))
    }
}
