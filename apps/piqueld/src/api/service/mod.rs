//! Shared daemon operations, independent of transport adapters.

mod acme;
mod addresses;
mod admission;
mod build_machine;
mod checks;
mod dashboard_move;
mod dns;
mod exec;
mod github;
mod history;
mod integration;
mod live_logs;
mod notification_message;
mod notification_worker;
mod observability;
mod previews;
mod promotions;
mod public_dns;
mod queries;
mod registries;
mod restores;
mod setup;
mod setup_plan;
mod ssh_hosts;
mod startup;
mod startup_error;
mod sync;
mod system;
mod tailnet;
mod telemetry;
mod tunnel;
mod updates;
mod views;
mod volumes;
mod webhooks;

use crate::application::{BoundaryError, RuntimeBoundary};
pub use addresses::{HostnameChange, PublicHostname};
pub use admission::Expensive;
pub use exec::ExecSession;
pub use history::ManifestExport;
pub use live_logs::LogFollower;
use piqueld_core::Phase;
use piqueld_core::{
    ApplicationId, EnvironmentId,
    access::Grants,
    api::{SecretAccess, SecretMetadata, StoredSecret},
};
use piqueld_store::{Store, StoreError};
pub use startup::AddressSources;
pub(super) use startup_error::StartupError;
use std::sync::Arc;
pub use webhooks::{Delivery, WEBHOOK_BODY_LIMIT, WebhookError};

/// Errors returned by transport-independent daemon operations.
#[derive(Debug, thiserror::Error)]
pub enum ApplicationError {
    /// A mutation needs an inspected revision and identity or an explicit force override.
    #[error("mutation preconditions are required")]
    PreconditionRequired,
    /// Application pagination is outside its supported bounds or has an invalid cursor.
    #[error("pagination parameters are invalid")]
    InvalidPagination,
    /// Workload log bounds or service filter are invalid.
    #[error("invalid log query")]
    InvalidLogQuery,
    /// A traffic window ends before it starts, or is too long.
    #[error("invalid traffic query")]
    InvalidTrafficQuery,
    /// A Tailscale connection names neither a dashboard node nor an OAuth
    /// client.
    #[error("name a dashboard node, an OAuth client, or both")]
    EmptyTailscaleRequest,
    /// The requested service has no running task to execute a command in.
    #[error("service has no running task")]
    ServiceNotRunning,
    /// The dedicated dashboard name is reserved for private ingress.
    #[error(transparent)]
    AppsNodeName(#[from] piqueld_core::api::AppsNodeNameConflict),
    /// No effective host configuration was attached to this service.
    #[error("effective host configuration is unavailable")]
    ConfigurationUnavailable,
    /// Saved configuration could not be rendered as TOML.
    #[error("could not render saved configuration")]
    ManifestSerialization(#[source] toml::ser::Error),
    /// Persistence failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Connecting the GitHub App failed.
    #[error(transparent)]
    Github(#[from] crate::github::GithubError),
    /// The runtime plan contains a known conflict.
    #[error("runtime plan contains blocking conflicts")]
    PlanBlocked(Vec<piqueld_core::PlanDiagnostic>),
    /// Image resolution or compilation failed.
    #[error(transparent)]
    Runtime(#[from] BoundaryError),
    /// The manifest repository could not be read, so no branch is known gone.
    #[error("the manifest repository could not be read")]
    RepositoryUnavailable {
        /// Why, as the failure's text.
        reason: String,
    },
    /// An uploaded local snapshot was refused.
    #[error(transparent)]
    Snapshot(#[from] crate::git::snapshot::SnapshotError),
    /// As much of this kind of expensive work already runs as it may.
    #[error("too much {0:?} work is running")]
    Busy(Expensive),
    /// This host can't update from piqueld, or has no build to go to.
    #[error("{0}")]
    UpdateUnavailable(String),
    /// An update or rollback hasn't finished.
    #[error("an update or rollback is running")]
    UpdateRunning,
    /// The configuration file sets this integration, so the API can't
    /// change it.
    #[error("{0} are set in the configuration file, so the API can't change them")]
    IntegrationPinned(&'static str),
    /// The configuration file turns this integration off, so the API can't
    /// connect it.
    #[error(
        "The configuration file turns {integration} off. Remove {setting} = false from it and restart piqueld first."
    )]
    IntegrationOff {
        /// The integration, such as `the tailnet node`.
        integration: &'static str,
        /// The setting that turns it off.
        setting: &'static str,
    },
    /// The tunnel change conflicts with the current public route mode.
    #[error("{0}")]
    TunnelConflict(&'static str),
    /// A Cloudflare Tunnel request, input check or secret generation failed.
    #[error(transparent)]
    Tunnel(#[from] piqueld_config::dns::provider::CloudflareTunnelError),
    /// The build machine didn't connect: Buildx refused it, or its
    /// `BuildKit` daemon or its build registry didn't answer.
    #[error("the build machine could not be connected")]
    BuildMachineCheck(#[source] piqueld_docker::ConnectError),
    /// The task changing the build machine panicked, or the daemon stopped
    /// it while shutting down.
    #[error("the build machine change stopped before it finished")]
    BuildMachineChange(#[source] tokio::task::JoinError),
    /// The task changing public routing stopped unexpectedly.
    #[error("the tunnel change stopped before it finished")]
    TunnelChange(#[source] tokio::task::JoinError),
    /// The registry refused the login, or it or the Engine couldn't be
    /// reached to check it.
    #[error("the registry login could not be checked")]
    RegistryLoginCheck(#[source] BoundaryError),
    /// The task changing a registry login panicked, or the daemon stopped it
    /// while shutting down.
    #[error("the registry login change stopped before it finished")]
    RegistryLoginChange(#[source] tokio::task::JoinError),
    /// The DNS provider refused the credentials, or couldn't be reached to
    /// check them.
    #[error("the DNS provider's credentials could not be checked")]
    DnsProviderCheck(#[source] piqueld_config::dns::provider::DnsError),
    /// The account change committed, but ingress still uses its previous providers.
    #[error("could not reload the saved DNS providers")]
    DnsProviderApply(#[source] StoreError),
    /// The task changing a DNS provider account panicked, or the daemon
    /// stopped it while shutting down.
    #[error("the DNS provider change stopped before it finished")]
    DnsProviderChange(#[source] tokio::task::JoinError),
    /// A public address no other machine reaches, such as a loopback or
    /// unspecified one.
    #[error("{0} can't be a public address: no other machine reaches it")]
    PublicAddressLocal(std::net::IpAddr),
    /// The task changing the webhook or MCP hostname, or the public
    /// addresses, panicked, or the daemon stopped it while shutting down.
    #[error("the address change stopped before it finished")]
    AddressesChange(#[source] tokio::task::JoinError),
    /// The ACME settings name a directory that isn't an HTTPS URL, or an
    /// email that isn't an email address.
    #[error(transparent)]
    AcmeSettings(#[from] piqueld_core::api::AcmeSettingsError),
    /// The certificate authority refused the ACME account, or couldn't be
    /// reached to open it.
    #[error("the certificate authority could not open the ACME account")]
    AcmeCheck(#[source] crate::ingress::IngressError),
    /// The task changing the ACME account panicked, or the daemon stopped
    /// it while shutting down.
    #[error("the ACME account change stopped before it finished")]
    AcmeChange(#[source] tokio::task::JoinError),
    /// The task changing the tailnet node panicked, or the daemon stopped it
    /// while shutting down.
    #[error("the tailnet change stopped before it finished")]
    TailnetChange(#[source] tokio::task::JoinError),
    /// The task turning the GitHub App's push delivery on or off panicked,
    /// or the daemon stopped it while shutting down.
    #[error("the GitHub App change stopped before it finished")]
    GithubChange(#[source] tokio::task::JoinError),
    /// A Tailscale program the tailnet node runs isn't on the daemon's
    /// `PATH`, so the node can't connect.
    #[error(transparent)]
    TailscaleMissing(crate::tailnet::MissingProgram),
    /// Tailscale refused the OAuth credentials, or couldn't be reached to
    /// check them.
    #[error("the Tailscale Services OAuth credentials could not be checked")]
    TailnetServicesCheck(#[source] piqueld_config::tailscale::TailscaleApiError),
    /// An SSH host has no host key, or a private key OpenSSH can't read
    /// without a passphrase.
    #[error("{0}")]
    SshHostInvalid(String),
    /// OpenSSH couldn't generate a key, or read a host's keys.
    #[error("the SSH host could not be checked")]
    SshHostKey(#[source] crate::git::ssh::OpenSshError),
    /// Git couldn't list a repository on an SSH host.
    #[error("Git could not list the repository")]
    SshHostCheck(#[source] crate::git::GitError),
    /// The telemetry endpoint or headers don't parse.
    #[error("{0}")]
    TelemetryExportInvalid(String),
    /// The collector refused a test export, or couldn't be reached.
    #[error("the telemetry collector could not be checked")]
    TelemetryExportCheck(#[source] crate::telemetry::TelemetryError),
    /// The task changing the telemetry collector panicked, or the daemon
    /// stopped it while shutting down.
    #[error("the telemetry collector change stopped before it finished")]
    TelemetryExportChange(#[source] tokio::task::JoinError),
    /// The task recovering the secret master key stopped before finishing.
    #[error("secret key recovery stopped before it finished")]
    SecretKeyRecovery(#[source] tokio::task::JoinError),
    /// A requested change would stop serving the dashboard's active origin.
    #[error("{0}")]
    DashboardInUse(&'static str),
    /// A requested change would stop serving the address a rollback of the
    /// pending dashboard move restores.
    #[error(
        "a dashboard move is pending, and rolling it back needs this; finish the move first by signing in at the new address as an administrator"
    )]
    DashboardMovePending,
    /// The dashboard can't move to the requested address.
    #[error("{0}")]
    DashboardMove(&'static str),
    /// The next start would refuse the address a rollback of the pending
    /// dashboard move restores.
    #[error(
        "the dashboard move wasn't rolled back, because piqueld wouldn't start at the previous address"
    )]
    RollbackAddress(#[source] Box<StartupError>),
    /// The chosen onboarding dashboard address is not ready yet.
    #[error("{0}")]
    SetupAddressNotReady(&'static str),
    /// The daemon is already restarting to apply a chosen address.
    #[error("piqueld is already restarting to apply the new addresses")]
    SetupRestarting,
    /// The GitHub App's push delivery needs a webhook hostname, and piqueld
    /// runs without one.
    #[error(
        "piqueld has no webhook hostname for the GitHub App to deliver pushes to; set one first"
    )]
    WebhookHostnameMissing,
    /// The dashboard hostname has no unique DNS zone.
    #[error(transparent)]
    DashboardZone(piqueld_config::dns::ZoneError),
    /// A chosen address conflicts with another installation hostname.
    #[error(transparent)]
    HostnameConflict(piqueld_config::ConfigError),
    /// The task applying a setup change panicked, or the daemon stopped it
    /// while shutting down.
    #[error("the setup change stopped before it finished")]
    SetupChange(#[source] tokio::task::JoinError),
    /// Authentication or setup-link failure while applying a setup change.
    #[error(transparent)]
    Auth(#[from] crate::auth::AuthError),
    /// The updater's request or run file, `path`, couldn't be written.
    #[error("couldn't ask the updater: write {}", path.display())]
    UpdateFile {
        /// The file.
        path: std::path::PathBuf,
        /// Why writing it failed.
        #[source]
        source: std::io::Error,
    },
}

pub(crate) use piqueld_store::Author;
pub use piqueld_store::{
    Actor, ListedHead, Mutation, MutationResponse, PreviewMutation, PromotionMutation, Restore,
    SourceChoice, SyncOutcome,
};

/// Cheaply clonable entry point for all daemon operations.
///
/// HTTP, MCP, and scheduled jobs share this service; adapters only decode inputs
/// and encode results. Runtime and persistence stay private to this layer.
///
/// This service validates request IDs and names, commits intent and the replay
/// receipt atomically through the store, then wakes reconciliation. Keeping this
/// here makes those callers share the same acceptance rules without requiring
/// the database layer to know about the controller.
#[derive(Clone)]
pub struct ApplicationService {
    /// Managed ingress state, reported by readiness and used by plan previews.
    ingress: Option<Arc<crate::ingress::Ingress>>,
    /// Serializes updates to stored DNS accounts at the running ingress.
    dns: integration::Integration,
    /// The tailnet node: its status, and connecting it unless the
    /// configuration file pins it.
    tailnet: Option<crate::tailnet::TailnetControl>,
    /// Held from reading the stored tailnet node until the supervisor sees it,
    /// so concurrent changes apply in the order they were stored.
    tailnet_applying: Arc<tokio::sync::Mutex<()>>,
    /// The Tailscale Services API credentials, pinned with the client ID
    /// and tag of `[ingress.private.services]` while the configuration file
    /// sets it.
    tailnet_services: integration::Integration<piqueld_store::TailnetServicesSettings>,
    /// The GitHub App, pinned while the configuration file sets
    /// `[github.app]`.
    github_app: integration::Integration,
    /// The collector the daemon exports its telemetry to, pinned by
    /// `[telemetry] endpoint`.
    telemetry_export: integration::Integration<Arc<piqueld_config::TelemetryConfig>>,
    /// The built images as of the last cleanup; `None` without a controller.
    images: Option<tokio::sync::watch::Receiver<piqueld_core::api::ImageStatus>>,
    /// The build machine images build on, if any, shared with the Docker
    /// boundary, which builds on it.
    build_machine: piqueld_docker::BuildMachine,
    /// The build machine's integration, pinned by `[build] builder` and
    /// `repository` while the configuration file sets them.
    builds: integration::Integration<piqueld_core::build_machine::RemoteBuild>,
    /// The registry logins application image pulls send, shared with the
    /// Docker boundary, which sends them.
    registry_logins: piqueld_docker::RegistryLogins,
    /// Orders changes to stored registry logins at the Docker boundary. The
    /// configuration file pins each `[[registries]]` host on its own.
    registries: integration::Integration,
    /// Effective host settings; `None` unless attached at startup.
    configuration: Option<Arc<Configuration>>,
    /// Database holding the control plane's state.
    store: Arc<Store>,
    /// Receives local snapshots and reports checkout limits.
    sources: Arc<crate::git::Sources>,
    /// Docker/Swarm adapter used for runtime requests and reconciliation wakeups.
    runtime: Arc<dyn RuntimeBoundary>,
    /// Export of the daemon's traces, metrics and logs; disabled by default.
    telemetry: crate::telemetry::Telemetry,
    /// Slots for audit records waiting to be written.
    audit_backlog: Arc<tokio::sync::Semaphore>,
    /// The share of `audit_backlog` anonymous records may hold.
    anonymous_backlog: Arc<tokio::sync::Semaphore>,
    /// Audit records dropped or not written since the last one written (see
    /// [`Self::record_audit`]).
    audit_lost: Arc<std::sync::atomic::AtomicU64>,
    /// Credential and network pairs already noted (see `observe_address`).
    known_addresses: Arc<observability::KnownAddresses>,
    /// Applications a webhook said moved, waiting for the sync worker.
    hints: Arc<sync::Hints>,
    /// When piqueld received the last signed GitHub delivery it accepted, in
    /// Unix milliseconds; `0` for none since it started.
    github_delivery_ms: Arc<std::sync::atomic::AtomicI64>,
    /// When the GitHub App or its webhook last changed, or was first seen to
    /// deliver to the webhook hostname again, in Unix milliseconds; `0` for
    /// not since piqueld started.
    github_changed_ms: Arc<std::sync::atomic::AtomicI64>,
    /// Whether GitHub last said that the app delivers to another URL than the
    /// webhook hostname's, with no delivery to that hostname since.
    github_elsewhere: Arc<std::sync::atomic::AtomicBool>,
    /// What GitHub last answered about the app; held while the installation
    /// checks ask again.
    github_observed: Arc<tokio::sync::Mutex<Option<github::GithubObservation>>>,
    /// Held while the GitHub App's credentials change, on GitHub and in the
    /// store, so changes apply in order.
    github_changing: Arc<tokio::sync::Mutex<()>>,
    /// Public hostname serving webhook deliveries, `ingress.webhook_hostname`.
    webhook_hostname: Option<piqueld_core::manifest::Hostname>,
    /// Public hostname serving the MCP endpoint, `ingress.mcp_hostname`.
    mcp_hostname: Option<piqueld_core::manifest::Hostname>,
    /// Cancelled when the daemon shuts down, ending long-lived connections.
    shutdown: tokio_util::sync::CancellationToken,
    /// How those long-lived connections are paced.
    connection_timing: crate::api::http::ConnectionTiming,
    /// Branch listings shared by concurrent preview reads.
    listings: Arc<crate::git::Listings>,
    /// Budgets of expensive work (see [`Self::admit`]).
    admission: Arc<admission::Admission>,
    /// Sends notifications, queued or tests.
    notifier: notification_worker::Notifier,
    /// The website's origin, `auth.public_url`, which notifications link to.
    public_url: String,
    /// Where `auth.public_url`, `ingress.mcp_hostname` and
    /// `ingress.webhook_hostname` come from.
    address_sources: AddressSources,
    /// Set when the daemon shuts down so its service manager restarts it.
    restart_requested: Arc<std::sync::atomic::AtomicBool>,
    /// Latches `true` once the first account exists so `/health` and dashboard
    /// headers never touch SQLite after setup closes.
    auth_initialized: Arc<std::sync::atomic::AtomicBool>,
    /// Serializes address and ACME account changes, so only one restart
    /// runs and saves apply in order.
    addresses_applying: Arc<tokio::sync::Mutex<()>>,
    /// Checks for newer builds on the release channel.
    updates: Arc<updates::Updates>,
}

/// Effective host settings, as attached by
/// [`ApplicationService::with_configuration`].
struct Configuration {
    /// Read-only settings for the API.
    view: piqueld_core::api::HostConfiguration,
    /// What installation checks inspect.
    checks: checks::CheckSettings,
    /// The effective configuration, which a chosen address is checked
    /// against.
    daemon: piqueld_config::DaemonConfig,
}

/// Audit records allowed to wait for the writer at once.
pub(crate) const AUDIT_BACKLOG: usize = 1024;

impl ApplicationService {
    /// Checks what submitting `mutation` needs before any state is read or
    /// work is done for it: the revision precondition unless `force`d (see
    /// `lacks_precondition`) and a well-formed idempotency key `request_id`.
    ///
    /// # Errors
    /// `PreconditionRequired`, or invalid input.
    fn check_submission(
        mutation: &Mutation,
        expected_generation: Option<u64>,
        force: bool,
        request_id: Option<&str>,
    ) -> Result<(), ApplicationError> {
        if !force && mutation.lacks_precondition(expected_generation) {
            return Err(ApplicationError::PreconditionRequired);
        }
        if request_id.is_some_and(|id| !piqueld_core::is_request_id(id)) {
            return Err(StoreError::InvalidInput.into());
        }
        Ok(())
    }

    /// Creates a service over supplied storage and runtime adapters.
    /// No background work is started; use [`Self::start`] for daemon startup.
    ///
    /// # Errors
    /// Returns the webhook HTTP client's initialization error with context.
    pub fn new(
        store: Arc<Store>,
        runtime: Arc<dyn RuntimeBoundary>,
        sources: Arc<crate::git::Sources>,
    ) -> Result<Self, StartupError> {
        let listings = Arc::new(crate::git::Listings::new(Arc::clone(sources.checkouts())));
        Ok(Self {
            store,
            runtime,
            sources,
            configuration: None,
            ingress: None,
            dns: integration::Integration::new("DNS providers"),
            tailnet: None,
            tailnet_applying: Arc::default(),
            tailnet_services: integration::Integration::new("Tailscale Services settings"),
            github_app: integration::Integration::new("GitHub App credentials"),
            telemetry_export: integration::Integration::new("Telemetry export settings"),
            images: None,
            build_machine: piqueld_docker::BuildMachine::default(),
            builds: integration::Integration::new("the build machine's builder and repository"),
            registry_logins: piqueld_docker::RegistryLogins::default(),
            registries: integration::Integration::new("registry logins"),
            telemetry: crate::telemetry::Telemetry::default(),
            audit_backlog: Arc::new(tokio::sync::Semaphore::new(AUDIT_BACKLOG)),
            anonymous_backlog: Arc::new(tokio::sync::Semaphore::new(AUDIT_BACKLOG / 2)),
            audit_lost: Arc::default(),
            known_addresses: Arc::default(),
            hints: Arc::default(),
            github_delivery_ms: Arc::default(),
            github_changed_ms: Arc::default(),
            github_elsewhere: Arc::default(),
            github_observed: Arc::default(),
            github_changing: Arc::default(),
            webhook_hostname: None,
            mcp_hostname: None,
            shutdown: tokio_util::sync::CancellationToken::new(),
            connection_timing: crate::api::http::ConnectionTiming::default(),
            listings,
            admission: Arc::default(),
            notifier: notification_worker::Notifier::new()
                .map_err(StartupError::NotificationClient)?,
            public_url: String::new(),
            address_sources: AddressSources::default(),
            restart_requested: Arc::default(),
            auth_initialized: Arc::default(),
            addresses_applying: Arc::default(),
            updates: Arc::new(updates::Updates::new().map_err(StartupError::UpdateClient)?),
        })
    }

    /// Links notifications to the dashboard at `public_url`, the website's origin.
    #[must_use]
    pub fn with_public_url(mut self, public_url: &str) -> Self {
        public_url
            .trim_end_matches('/')
            .clone_into(&mut self.public_url);
        self
    }

    /// The website's origin, `auth.public_url`, without a trailing slash.
    pub(crate) fn public_url(&self) -> &str {
        &self.public_url
    }

    /// Records where `auth.public_url`, `ingress.mcp_hostname` and
    /// `ingress.webhook_hostname` come from.
    #[must_use]
    pub const fn with_address_sources(mut self, sources: AddressSources) -> Self {
        self.address_sources = sources;
        self
    }

    /// Requests a graceful daemon shutdown with [`piqueld_core::RESTART_EXIT_CODE`]
    /// so the service manager or `just dev` starts it again.
    pub fn request_restart(&self) {
        self.restart_requested
            .store(true, std::sync::atomic::Ordering::Release);
        self.shutdown.cancel();
    }

    /// Whether shutdown was requested for a restart rather than a stop.
    #[must_use]
    pub fn restart_requested(&self) -> bool {
        self.restart_requested
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Ends long-lived connections, like event streams and commands, once
    /// `shutdown` is cancelled.
    #[must_use]
    pub fn with_shutdown(mut self, shutdown: tokio_util::sync::CancellationToken) -> Self {
        self.shutdown = shutdown;
        self
    }

    /// Cancelled when the daemon shuts down.
    #[must_use]
    pub fn shutdown(&self) -> &tokio_util::sync::CancellationToken {
        &self.shutdown
    }

    /// Paces long-lived connections with `timing` instead of the defaults.
    #[must_use]
    pub fn with_connection_timing(mut self, timing: crate::api::http::ConnectionTiming) -> Self {
        self.connection_timing = timing;
        self
    }

    /// How long-lived connections are paced.
    #[must_use]
    pub(crate) fn connection_timing(&self) -> crate::api::http::ConnectionTiming {
        self.connection_timing
    }

    /// Notifies after every change to accounts, credentials, or grants.
    #[must_use]
    pub fn access_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.store.access_changes()
    }

    /// Notifies after every write to the database, for streams following it
    /// and tests awaiting background work.
    #[must_use]
    pub fn written(&self) -> tokio::sync::watch::Receiver<()> {
        self.store.written()
    }

    /// `actor`'s current grants, for connections that outlive a request.
    /// # Errors
    /// Returns a revoked credential or storage errors.
    pub async fn grants(&self, actor: Actor<'_>) -> Result<Grants, ApplicationError> {
        Ok(self.store.grants(actor).await?)
    }

    /// Current grants for a subscription authenticated with an OAuth access token.
    ///
    /// # Errors
    /// Returns a credential error for an expired token or paused agent, or a storage error.
    pub(crate) async fn oauth_grants(&self, hash: &str) -> Result<Grants, ApplicationError> {
        let owner = self
            .store
            .credential_owner(hash)
            .await?
            .filter(|owner| !owner.paused && owner.resource.is_some())
            .ok_or(StoreError::CredentialRevoked)?;
        Ok(owner.grants)
    }

    /// Names the public hostname webhook deliveries arrive on, for the
    /// payload URLs shown to users.
    #[must_use]
    pub fn with_webhook_hostname(
        mut self,
        hostname: Option<piqueld_core::manifest::Hostname>,
    ) -> Self {
        self.webhook_hostname = hostname;
        self
    }

    /// Names the public hostname serving the MCP endpoint, whose tokens the
    /// website's consent page also issues.
    #[must_use]
    pub fn with_mcp_hostname(mut self, hostname: Option<piqueld_core::manifest::Hostname>) -> Self {
        self.mcp_hostname = hostname;
        self
    }

    /// The public hostname serving the MCP endpoint, if any.
    pub(crate) const fn mcp_hostname(&self) -> Option<&piqueld_core::manifest::Hostname> {
        self.mcp_hostname.as_ref()
    }

    /// Reports, and connects unless pinned, the tailnet node through
    /// `control`.
    #[must_use]
    pub fn with_tailnet(mut self, control: crate::tailnet::TailnetControl) -> Self {
        self.tailnet = Some(control);
        self
    }

    /// Exports through `telemetry`, already started, and reports its state.
    #[must_use]
    pub fn with_telemetry(mut self, telemetry: crate::telemetry::Telemetry) -> Self {
        self.telemetry = telemetry;
        self
    }

    /// Telemetry export, which records API latency.
    #[must_use]
    pub fn telemetry(&self) -> &crate::telemetry::Telemetry {
        &self.telemetry
    }

    /// Reports image cleanup's latest status.
    #[must_use]
    pub fn with_image_status(
        mut self,
        status: tokio::sync::watch::Receiver<piqueld_core::api::ImageStatus>,
    ) -> Self {
        self.images = Some(status);
        self
    }

    /// Reports, and changes, `machine`, the build machine the Docker
    /// boundary builds images on.
    #[must_use]
    pub fn with_build_machine(mut self, machine: piqueld_docker::BuildMachine) -> Self {
        self.build_machine = machine;
        self
    }

    /// Reports, and changes, `logins`, the registry logins the Docker
    /// boundary's application image pulls send.
    #[must_use]
    pub fn with_registry_logins(mut self, logins: piqueld_docker::RegistryLogins) -> Self {
        self.registry_logins = logins;
        self
    }

    /// Shares managed ingress state with transport-independent daemon operations.
    #[must_use]
    pub fn with_ingress(mut self, ingress: Arc<crate::ingress::Ingress>) -> Self {
        self.ingress = Some(ingress);
        self
    }

    /// Attaches the effective host configuration for read-only API
    /// inspection, installation checks and update checks.
    #[must_use]
    pub fn with_configuration(mut self, config: &piqueld_config::DaemonConfig) -> Self {
        self.configuration = Some(Arc::new(Configuration {
            view: config.view(),
            checks: checks::CheckSettings::from(config),
            daemon: config.clone(),
        }));
        self.updates = Arc::new(self.updates.configured(config));
        self.builds = self.builds.pinned_by(config.build.remote.clone());
        if let Some(app) = &config.github.app {
            self.sources.github().configure(app.clone());
            self.github_app = self.github_app.pinned_by(Some(()));
        }
        let services = config.ingress.private.services.api.as_ref();
        self.tailnet_services = self.tailnet_services.pinned_by(services.map(|api| {
            piqueld_store::TailnetServicesSettings {
                oauth_client_id: api.oauth_client_id.clone(),
                tag: api.tag.clone(),
            }
        }));
        let telemetry = &config.telemetry;
        self.telemetry_export = (self.telemetry_export).pinned_by(
            telemetry
                .endpoint
                .is_some()
                .then(|| Arc::new(telemetry.clone())),
        );
        self
    }

    /// Recovers from a lost master key by discarding every stored and generated
    /// secret value; see `Store::recover_secret_key`.
    /// # Errors
    /// Returns an error if the current key still works or is not lost, or
    /// storage errors.
    pub async fn recover_secret_key(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<piqueld_core::api::SecretKeyRecovery, ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        let recovery = self.store.recover_secret_key(author).await;
        let removed = match &recovery {
            Ok(report) => report.deleted_telemetry_collectors > 0,
            Err(StoreError::Secret(piqueld_store::SecretFailure::Source(_))) => {
                matches!(self.store.telemetry_export().await, Ok(None))
            }
            Err(_) => false,
        };
        if removed {
            self.apply_telemetry_export().await;
        }
        let recovery = recovery?;
        if recovery.disconnected_tunnel
            && let Some(ingress) = &self.ingress
        {
            Self::restore_tunnel(ingress, &self.store, self.tunnel_config()).await?;
        }
        self.restore_dns_providers().await;
        self.apply_registry_logins().await;
        self.apply_tailnet_services().await;
        Ok(recovery)
    }

    /// Lists an environment's generated secrets without exposing their values.
    ///
    /// # Errors
    /// Returns a storage error when the environment or its metadata cannot be read.
    pub async fn secrets(
        &self,
        environment: &EnvironmentId,
    ) -> Result<Vec<SecretMetadata>, ApplicationError> {
        Ok(self.store.secrets(environment).await?)
    }

    /// Lists an application's stored secrets and their access, never values.
    ///
    /// # Errors
    /// Returns a storage error when the application or its metadata cannot be read.
    pub async fn stored_secrets(
        &self,
        application: &ApplicationId,
    ) -> Result<Vec<StoredSecret>, ApplicationError> {
        Ok(self.store.stored_secrets(application).await?)
    }

    /// Stores a new version of an application's secret after checking the
    /// inspected generation, and its access when the caller read one;
    /// `access` replaces its access list.
    ///
    /// # Errors
    /// Returns a validation, generation or access conflict, or storage error.
    pub async fn put_stored_secret<'a>(
        &self,
        author: impl Into<Author<'_>>,
        application: &ApplicationId,
        name: &str,
        expected: impl Into<piqueld_store::SecretPrecondition<'a>>,
        value: Vec<u8>,
        access: Option<&SecretAccess>,
    ) -> Result<StoredSecret, ApplicationError> {
        Ok(self
            .store
            .put_stored_secret(author, application, name, expected, value, access)
            .await?)
    }

    /// Replaces the access list of an application's secret, if it is still
    /// `expected` when given.
    ///
    /// # Errors
    /// Returns absence, unknown environments, a changed access, or storage
    /// errors.
    pub async fn set_secret_access(
        &self,
        author: impl Into<Author<'_>>,
        application: &ApplicationId,
        name: &str,
        access: &SecretAccess,
        expected: Option<&SecretAccess>,
    ) -> Result<StoredSecret, ApplicationError> {
        Ok(self
            .store
            .set_secret_access(author, application, name, access, expected)
            .await?)
    }

    /// Generates a new version of an environment's generated secret after
    /// checking the inspected generation; see `Store::regenerate_secret`.
    ///
    /// # Errors
    /// Returns absence, generation conflict, or storage errors.
    pub async fn regenerate_secret(
        &self,
        author: impl Into<Author<'_>>,
        environment: &EnvironmentId,
        name: &str,
        expected_generation: i64,
    ) -> Result<SecretMetadata, ApplicationError> {
        Ok(self
            .store
            .regenerate_secret(author, environment, name, expected_generation)
            .await?)
    }

    /// Removes an unreferenced generated secret and all of its runtime versions,
    /// holding off the controller's Docker mutations throughout (see
    /// `RuntimeBoundary::lock_mutations`). See `remove_secret_versions`.
    ///
    /// # Errors
    /// Returns when the secret is referenced or storage or runtime cleanup fails.
    pub async fn delete_secret(
        &self,
        author: impl Into<Author<'_>>,
        environment: &EnvironmentId,
        name: &str,
        expected_generation: i64,
    ) -> Result<(), ApplicationError> {
        let author = author.into();
        let _mutations = self.runtime.lock_mutations().await;
        let deletion = self
            .store
            .begin_secret_deletion(author, environment, name, expected_generation)
            .await?;
        self.remove_secret_versions(author.actor, name, &deletion)
            .await?;
        self.store
            .finish_secret_deletion(author, environment, name, &deletion.id)
            .await?;
        Ok(())
    }

    /// Removes an application's secret that no environment uses, and every
    /// environment's Docker secrets for it, holding off the controller's
    /// Docker mutations as `delete_secret` does. See `remove_secret_versions`.
    ///
    /// # Errors
    /// Returns when the secret is referenced or storage or runtime cleanup fails.
    pub async fn delete_stored_secret(
        &self,
        author: impl Into<Author<'_>>,
        application: &ApplicationId,
        name: &str,
        expected_generation: i64,
    ) -> Result<(), ApplicationError> {
        let author = author.into();
        let _mutations = self.runtime.lock_mutations().await;
        let deletion = self
            .store
            .begin_stored_secret_deletion(author, application, name, expected_generation)
            .await?;
        self.remove_secret_versions(author.actor, name, &deletion)
            .await?;
        self.store
            .finish_stored_secret_deletion(author, application, name, &deletion.id)
            .await?;
        Ok(())
    }

    /// Removes the Docker secrets of a reserved deletion, environment by
    /// environment:
    ///
    /// 1. Journals a `remove_secrets` action by `actor` and removes the Swarm
    ///    secret versions.
    /// 2. Records the action outcome.
    ///
    /// A failed runtime cleanup leaves the reservation in place, so retrying the
    /// deletion resumes it (see `secret_deleting`).
    async fn remove_secret_versions(
        &self,
        actor: Actor<'_>,
        name: &str,
        deletion: &piqueld_store::SecretDeletion,
    ) -> Result<(), ApplicationError> {
        for (environment, versions) in &deletion.versions {
            let journal = self
                .store
                .begin_application_action(
                    actor.attribution(),
                    environment,
                    Phase::RemoveSecrets,
                    Some(name),
                )
                .await?;
            let result = match self.store.action_request(&journal, 1).await {
                Ok(()) => self.runtime.remove_secrets(environment, versions).await,
                Err(error) => Err(error.into()),
            };
            self.store
                .end_action(&journal, result, BoundaryError::diagnostic)
                .await?;
        }
        Ok(())
    }

    /// Accepts a mutation from `author` and records its receipt, and its audit
    /// record when it comes from an API request, in the same transaction.
    /// `expected_generation` is the last inspected intent revision: zero requires
    /// absence. Mutations other than reconcile require a revision; saves also
    /// require the inspected identity when the revision is nonzero. A force override
    /// bypasses both checks. `request_id` is the caller's idempotency key: replay
    /// returns the original response.
    /// # Errors
    /// Returns validation, conflict, or persistence errors.
    pub async fn accept(
        &self,
        author: impl Into<Author<'_>>,
        mutation: Mutation,
        expected_generation: Option<u64>,
        force: bool,
        request_id: Option<&str>,
    ) -> Result<MutationResponse, ApplicationError> {
        Self::check_submission(&mutation, expected_generation, force, request_id)?;
        let receivers = mutation.changes_receivers();
        let stops = matches!(mutation, Mutation::Stop { .. });
        let started = match &mutation {
            Mutation::Reconcile { id } => Some(id.clone()),
            _ => None,
        };
        let (response, wake) =
            Box::pin(
                self.store
                    .accept(author, mutation, expected_generation, force, request_id),
            )
            .await?;
        if stops
            && let Some(ingress) = &self.ingress
            && let Err(error) = ingress.refresh().await
        {
            log_error!(
                WARN,
                error,
                "withdrawing a stopped environment's routes failed"
            );
        }
        if wake {
            self.runtime.trigger_reconciliation();
        }
        if let Some(id) = started
            && let Ok(stored) = self.store.get(&id).await
        {
            self.hints.hint(stored.environment.application_id);
        }
        if receivers {
            if let Err(error) = self.receive_telemetry().await {
                log_error!(WARN, error, "updating telemetry receivers failed");
            }
            self.runtime.trigger_full_scan();
        }
        Ok(response)
    }
}

#[cfg(test)]
impl ApplicationService {
    /// A service over `store`, with its Git sources in `dir`, whose runtime
    /// never reaches Docker: its socket in `dir` does not exist, so any
    /// Docker call fails at once.
    pub(crate) async fn unconnected(store: Arc<Store>, dir: &std::path::Path) -> Self {
        let docker = Arc::new(
            piqueld_docker::BollardDocker::connect(&dir.join("docker.sock"))
                .expect("the connection opens"),
        );
        let sources = Arc::new(
            crate::git::Sources::open(dir, Arc::clone(&store))
                .await
                .expect("the store opens"),
        );
        let runtime =
            crate::reconcile::Controller::new(docker, Arc::clone(&store), Arc::clone(&sources))
                .runtime(Arc::new(tokio::sync::Notify::new()));
        Self::new(store, runtime, sources).expect("the value is valid")
    }
}
