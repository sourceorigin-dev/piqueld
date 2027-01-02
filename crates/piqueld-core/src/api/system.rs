//! Control-plane status, readiness and installation checks.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{DnsStatus, IngressStatus, PreviewUsage, TailnetStatus, TelemetryStatus};
use crate::names::string_enum;

/// Current control-plane status.
#[derive(Clone, Debug, Default, Deserialize, Serialize, ToSchema)]
pub struct SystemStatus {
    /// Machine-readable service status.
    pub status: String,
    /// Version of the exposed API.
    pub api_version: String,
    /// Version of the running daemon binary; [`Self::version`] also says
    /// what it was built from.
    pub daemon_version: String,
    /// The running daemon's version, with the commit and channel it was
    /// built from; absent from older daemons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<crate::version::Version>,
    /// Control-plane instance identifier.
    pub instance_id: String,
    /// Dedicated tailnet node serving the website over HTTPS.
    #[serde(default)]
    pub tailscale: TailnetStatus,
    /// DNS providers and the certificates issued through them with DNS-01.
    #[serde(default)]
    pub dns: DnsStatus,
    /// Previews against the `previews` limits; absent when they could not
    /// be counted.
    #[serde(default)]
    pub previews: Option<PreviewUsage>,
    /// The images this installation built, and their cleanup.
    #[serde(default)]
    pub images: ImageStatus,
    /// How large a local snapshot may be; absent from older daemons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshots: Option<SnapshotLimits>,
    /// Export of the daemon's own telemetry over OTLP.
    #[serde(default)]
    pub telemetry: TelemetryStatus,
    /// The build machine images build on, when the host has one and the
    /// caller has `system:read`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder: Option<BuilderStatus>,
    /// Public MCP endpoint URL when `ingress.mcp_hostname` is configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_url: Option<String>,
}

/// A build machine: where it is, and whether its `BuildKit` daemon and its
/// build registry answered.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct BuilderStatus {
    /// Its `BuildKit` daemon, as `tls://host:port`, or `tcp://host:port` on
    /// this host's loopback.
    pub endpoint: String,
    /// The image repository it pushes to, and the host pulls from.
    pub repository: String,
    /// The latest check of its `BuildKit` daemon and its build registry,
    /// before a build or on request; absent until the first.
    pub last_check: Option<BuilderCheck>,
}

/// One check of a build machine's `BuildKit` daemon and its build registry.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct BuilderCheck {
    /// Whether Buildx found a running node and the registry API check passed.
    pub reachable: bool,
    /// When it was checked, in Unix milliseconds.
    pub checked_at_ms: i64,
    /// What failed and why, such as
    /// `build registry: no answer within 5 seconds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Which service failed its check, if any. Absent from older daemons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<crate::build_machine::BuildMachinePart>,
}

/// The build machine images build on, and where it is set: the
/// configuration file's `[build]`, the one connected through the API, or
/// none, so images build on this host's Docker Engine.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct BuildMachine {
    /// Where the build machine in use is set: `configured` while
    /// `[build] builder` and `repository` pin it, `changed` when one is
    /// connected through the API, `default` while images build on this host.
    pub source: SettingSource,
    /// Whether one is connected through the API, in use or not: the
    /// configuration file's overrides it.
    pub stored: bool,
    /// The build machine in use and its latest check; absent while images
    /// build on this host, or while a stored one could not be registered at
    /// startup: the daemon log says why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<BuilderStatus>,
}

/// How large a snapshot `piquelctl preview deploy --local` uploads may be,
/// so it can refuse one before writing it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SnapshotLimits {
    /// The largest bundle an upload may carry: the `snapshots.max_upload_bytes` setting.
    pub max_upload_bytes: u64,
    /// The most bytes its files may take, each file and directory charged
    /// [`Self::file_cost`]: the `checkouts.max_bytes` setting.
    pub max_tree_bytes: u64,
    /// The most files and directories it may have.
    pub max_files: u64,
}

impl SnapshotLimits {
    /// Filesystem block size files are charged in.
    const BLOCK: u64 = 4096;
    /// Each file's share of Git's index.
    const METADATA: u64 = 256;

    /// The disk a checked-out file of `size` bytes, or a directory of
    /// none, is charged: whole blocks, at least one, and its share of the
    /// index.
    ///
    /// ```
    /// use piqueld_core::api::SnapshotLimits;
    /// assert_eq!(SnapshotLimits::file_cost(1), 4096 + 256);
    /// assert_eq!(SnapshotLimits::file_cost(4097), 8192 + 256);
    /// ```
    #[must_use]
    pub const fn file_cost(size: u64) -> u64 {
        let blocks = if size == 0 {
            1
        } else {
            size.div_ceil(Self::BLOCK)
        };
        blocks
            .saturating_mul(Self::BLOCK)
            .saturating_add(Self::METADATA)
    }
}

/// The images this installation built, as of the last cleanup.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct ImageStatus {
    /// Built images still present after the last cleanup.
    pub images: u32,
    /// Total size of the images cleanup removed since the daemon started.
    /// Layers they shared with kept images stay, so less space may be freed.
    pub reclaimed_bytes: u64,
    /// When cleanup last ran, in Unix milliseconds; absent before it first
    /// ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleaned_at_ms: Option<i64>,
    /// Images this host's builds pushed to the build registry, as of the
    /// last cleanup. Absent without a build machine or `system:read`, and
    /// before cleanup first ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<RegistryImageStatus>,
}

/// The images this host's builds pushed to the build registry,
/// which cleanup deletes once no deployment it keeps there uses them.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct RegistryImageStatus {
    /// The repository they are in, as `build.repository` names it.
    pub repository: String,
    /// Pushed images still in the registry as of the last cleanup that
    /// listed it; absent before one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<u32>,
    /// Images cleanup deleted from the registry since the daemon started.
    /// The registry's garbage collection frees their layers.
    pub deleted_images: u32,
    /// Why the last cleanup didn't delete every image no deployment keeps:
    /// the registry didn't answer, or refused a deletion. Absent when it
    /// deleted them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// The daemon's settings: the host's, which only its configuration file
/// changes, and the daemon settings, which the API changes.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct HostConfiguration {
    /// The settings only the configuration file changes, grouped by section,
    /// such as `Server` or `Docker`, as display strings. Integrations, such
    /// as DNS providers or the build machine, have their own endpoints.
    pub groups: BTreeMap<String, BTreeMap<String, String>>,
    /// Every daemon setting, in sections, with its effective value, as
    /// `GET /api/v1/system/settings` lists them.
    #[serde(default)]
    pub settings: Vec<Setting>,
}

/// A daemon setting: installation policy, such as how long history is kept,
/// which `PUT /api/v1/system/settings/{key}` changes and `DELETE` resets.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct Setting {
    /// Its key, `section.field`, such as `retention.event_days`.
    pub key: String,
    /// The title of its section, such as `History`.
    pub section: String,
    /// A short name, such as `Application events (days)`.
    pub label: String,
    /// What it does, a paragraph per line.
    pub description: String,
    /// Its effective value.
    pub value: serde_json::Value,
    /// Its value until it is changed.
    pub default: serde_json::Value,
    /// Where `value` comes from.
    pub source: SettingSource,
    /// The value set through the API that the configuration file overrides,
    /// which applies again once the file no longer sets the setting. `null`
    /// is a value here: no limit. Absent unless the file overrides a value
    /// set through the API.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "Setting::present"
    )]
    pub overridden: Option<serde_json::Value>,
    /// Whether the API takes a new value: the configuration file doesn't
    /// set it, and the installation has what it needs. A setting the file
    /// doesn't set can be reset even without what it needs, to clear a value
    /// stored while it had it.
    #[serde(default)]
    pub editable: bool,
    /// When a change applies.
    #[serde(default)]
    pub applies: SettingApplies,
    /// The values it takes.
    pub kind: SettingKind,
    /// What the installation lacks for the setting to apply, such as a
    /// build machine; while set, the setting can't be changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<String>,
    /// What it keeps, when a lower value deletes what only a higher one
    /// kept, for good.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prunes: Option<Pruning>,
    /// What changing it interrupts, to confirm first; absent when a change
    /// interrupts nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupts: Option<String>,
}

/// What a daemon setting keeps, so that a lower value deletes the rest.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Pruning {
    /// History, for a time or a count, where `0` keeps everything.
    History,
    /// Each environment's latest successful deployments' images, where `0`
    /// keeps none beyond what runs; fewer also lets their deployments go
    /// from history sooner.
    Images,
}

impl Setting {
    /// Reads a value that is present, `null` included.
    fn present<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<serde_json::Value>, D::Error> {
        serde_json::Value::deserialize(deserializer).map(Some)
    }

    /// Whether changing it to `value` keeps less than it does now, which
    /// deletes the rest for good.
    #[must_use]
    pub fn keeps_less(&self, value: &serde_json::Value) -> bool {
        let kept = |value: &serde_json::Value| match (self.prunes, value.as_u64()) {
            (Some(Pruning::History), Some(0)) | (_, None) => u64::MAX,
            (_, Some(kept)) => kept,
        };
        self.prunes.is_some() && kept(value) < kept(&self.value)
    }
}

/// Where a daemon setting's value comes from.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingSource {
    /// Its default: nothing changed it.
    #[default]
    Default,
    /// Changed through the API, `piquelctl settings set` or the dashboard.
    Changed,
    /// Pinned in the daemon's configuration file: the API,
    /// `piquelctl settings` and the dashboard can't change it.
    Configured,
}

impl SettingSource {
    /// How the CLI and the dashboard name it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Changed => "changed",
            Self::Configured => "configuration file",
        }
    }
}

/// When a change to a daemon setting applies.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingApplies {
    /// At once, without a restart.
    #[default]
    Live,
    /// When the daemon next starts.
    OnRestart,
}

impl SettingApplies {
    /// How the CLI and the dashboard say it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Live => "at once",
            Self::OnRestart => "after a restart",
        }
    }
}

/// The values a daemon setting takes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SettingKind {
    /// A whole number from `minimum` to `maximum`, or `null` where
    /// `nullable`, which means no limit.
    Integer {
        /// The smallest value.
        minimum: u64,
        /// The largest value; absent when only the integer's size bounds it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        maximum: Option<u64>,
        /// Whether `null` is a value.
        nullable: bool,
    },
    /// `true` or `false`.
    Boolean,
    /// One of `values`.
    Choice {
        /// Every value it takes.
        values: Vec<String>,
    },
    /// A name that is a single DNS label.
    DnsLabel,
}

impl std::fmt::Display for SettingKind {
    /// What it takes, as error messages, the CLI and the dashboard say it:
    ///
    /// ```text
    /// a whole number from 1 to 86400
    /// a whole number of at least 1, or none for no limit
    /// true or false
    /// one of fail or local
    /// a single DNS label: 1 to 63 letters, digits or hyphens, starting and ending with a letter or digit
    /// ```
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Boolean => f.write_str("true or false"),
            Self::Choice { values } => write!(f, "one of {}", values.join(" or ")),
            Self::DnsLabel => f.write_str(
                "a single DNS label: 1 to 63 letters, digits or hyphens, starting and ending with a letter or digit",
            ),
            &Self::Integer {
                minimum,
                maximum,
                nullable,
            } => {
                match maximum {
                    Some(maximum) => write!(f, "a whole number from {minimum} to {maximum}")?,
                    None => write!(f, "a whole number of at least {minimum}")?,
                }
                if nullable {
                    f.write_str(", or none for no limit")?;
                }
                Ok(())
            }
        }
    }
}

/// A new value for a daemon setting.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingChange {
    /// The value, of the setting's kind.
    pub value: serde_json::Value,
}

/// One diagnostic dependency probe, independent of application health.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DependencyStatus {
    /// The dependency is usable.
    Ready,
    /// The probe failed with a safe explanation.
    Failed {
        /// Explanation when the probe fails.
        message: String,
    },
}

impl DependencyStatus {
    /// Creates a dependency verdict with a safe failure explanation.
    #[must_use]
    pub fn new(ready: bool, failure: &str) -> Self {
        if ready {
            Self::Ready
        } else {
            Self::Failed {
                message: failure.to_owned(),
            }
        }
    }
}

/// Deployment prerequisites. Configuration APIs remain available when false.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct ReadinessStatus {
    /// All deployment dependencies are ready.
    pub ready: bool,
    /// `SQLite` can execute a read query.
    pub database: DependencyStatus,
    /// Docker answers its ping endpoint.
    pub docker: DependencyStatus,
    /// Docker is a compatible single-node Swarm manager.
    pub swarm: DependencyStatus,
    /// Managed ingress is independent of core deployment dependencies.
    #[serde(default)]
    pub ingress: IngressStatus,
}

/// Installation health from `GET /api/v1/system/checks`, rendered by
/// `piquelctl doctor` and the dashboard. Each check runs against the live
/// installation with a bounded timeout.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SystemChecks {
    /// One verdict per check of the host, in a stable order.
    pub checks: Vec<SystemCheck>,
    /// One verdict per optional feature, such as ingress, in a stable order.
    /// They are listed apart from [`Self::checks`], whose check IDs clients
    /// released before them can name; absent from older daemons.
    #[serde(default)]
    pub features: Vec<SystemCheck>,
}

impl SystemChecks {
    /// Every check, the host's then the features'.
    pub fn all(&self) -> impl Iterator<Item = &SystemCheck> {
        self.checks.iter().chain(&self.features)
    }

    /// Whether any check failed, which makes `piquelctl doctor` exit nonzero.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.all().any(|check| check.status == CheckStatus::Fail)
    }
}

/// One check's verdict, what was found, and what to do about it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SystemCheck {
    /// Which check this is.
    pub id: SystemCheckId,
    /// The verdict, which follows from [`Self::state`].
    pub status: CheckStatus,
    /// Where the checked feature stands; absent from older daemons.
    #[serde(
        default,
        deserialize_with = "CheckState::known",
        skip_serializing_if = "Option::is_none"
    )]
    pub state: Option<CheckState>,
    /// What was found, without secrets.
    pub message: String,
    /// What to do next; absent when nothing is needed.
    pub next_step: Option<String>,
    /// What [`Self::next_step`] changes, for a client to act on; absent when
    /// nothing is needed, or the fix lies outside piqueld, such as in Docker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<CheckAction>,
}

impl SystemCheck {
    /// A verdict in `state`, needing no action.
    #[must_use]
    pub fn new(id: SystemCheckId, state: CheckState, message: impl Into<String>) -> Self {
        Self {
            id,
            status: state.status(),
            state: Some(state),
            message: message.into(),
            next_step: None,
            action: None,
        }
    }

    /// Adds what the operator should do next.
    #[must_use]
    pub fn next_step(mut self, step: impl Into<String>) -> Self {
        self.next_step = Some(step.into());
        self
    }

    /// Its state, as the CLI and the dashboard name it, or its status from an
    /// older daemon, such as `degraded` or `warn`.
    #[must_use]
    pub fn state_label(&self) -> &'static str {
        self.state.map_or(self.status.as_str(), CheckState::as_str)
    }

    /// Adds what the next step changes.
    #[must_use]
    pub fn action(mut self, action: CheckAction) -> Self {
        self.action = Some(action);
        self
    }
}

string_enum! {
    #[serde]
    /// Where a checked feature stands; [`CheckState::status`] gives its
    /// verdict.
    pub enum CheckState {
        /// Set up and working.
        Ready => "ready",
        /// Set up and on its way, such as a node still starting, or waiting
        /// for a person, such as to approve one; warns.
        Pending => "pending",
        /// Works, but only partly, through a fallback, or not as intended; warns.
        Degraded => "degraded",
        /// Can't work until the next step is taken; fails.
        Blocked => "blocked",
        /// Turned off on purpose; skipped.
        Disabled => "disabled",
        /// Never set up; skipped.
        Unconfigured => "unconfigured",
    }
}

impl CheckState {
    /// Reads an optional state, `None` for one a newer daemon added.
    pub(super) fn known<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Self>, D::Error> {
        let state = Option::<String>::deserialize(deserializer)?;
        Ok(state.as_deref().and_then(Self::parse))
    }

    /// A part's `readiness` as its status reports it, or from an older daemon,
    /// which doesn't, ready or degraded by whether it is `healthy`.
    #[must_use]
    pub const fn reported(readiness: Option<Self>, healthy: bool) -> Self {
        match readiness {
            Some(state) => state,
            None if healthy => Self::Ready,
            None => Self::Degraded,
        }
    }

    /// The verdict it gives.
    #[must_use]
    pub const fn status(self) -> CheckStatus {
        match self {
            Self::Ready => CheckStatus::Pass,
            Self::Pending | Self::Degraded => CheckStatus::Warn,
            Self::Blocked => CheckStatus::Fail,
            Self::Disabled | Self::Unconfigured => CheckStatus::Skip,
        }
    }
}

/// What a check's next step changes in piqueld.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckAction {
    /// Change the setting `key`, such as `auth.public_url`.
    Configure {
        /// The setting, as `section.field`.
        key: String,
    },
    /// Run `command`, a `piquelctl` command line, such as
    /// `piquelctl dns refresh`.
    Command {
        /// The command line.
        command: String,
    },
    /// Restart piqueld.
    Restart,
    /// An action a newer daemon added, which this client can't name.
    #[serde(other)]
    Other,
}

impl CheckAction {
    /// The action that changes the setting `key`, such as `auth.public_url`.
    #[must_use]
    pub fn configure(key: &str) -> Self {
        Self::Configure {
            key: key.to_owned(),
        }
    }

    /// The action that runs `command`, such as `piquelctl dns refresh`.
    #[must_use]
    pub fn command(command: &str) -> Self {
        Self::Command {
            command: command.to_owned(),
        }
    }
}

/// Identifies a check. A new check adds its own variant, and goes in
/// [`SystemChecks::features`], since older clients can't read a variant they
/// lack.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SystemCheckId {
    /// `auth.public_url` is HTTPS and reachable from the daemon.
    PublicUrl,
    /// Docker Engine and API versions meet ingress requirements.
    Docker,
    /// Ports 80 and 443 are free, or held by the managed gateway.
    IngressPorts,
    /// The managed gateway serves routes while ingress is on.
    Ingress,
    /// DNS providers answered their latest zone discovery with zones.
    Dns,
    /// The build machine and its registry answered their latest check.
    Builder,
    /// The `[telemetry]` collector accepts the daemon's exports.
    Telemetry,
    /// `secrets.key` is private and matches the stored verifier.
    SecretKey,
    /// The runtime directory and API socket have the expected permissions.
    RuntimeDirectory,
    /// The daemon's tailnet node is logged in with a valid certificate,
    /// whether or not people sign in at its address.
    Tailnet,
    /// Backups are recent.
    Backups,
    /// The ACME account has a contact email and no DNS-01 certificate fails.
    Certificates,
    /// A GitHub App is connected and installed, and its pushes arrive when
    /// it reports them.
    GithubApp,
    /// A delivery confirmed that the webhook hostname reaches piqueld.
    WebhookHostname,
    /// The public MCP hostname answers its OAuth discovery requests.
    Mcp,
    /// The installation is registered with the push relay while
    /// `push.enabled` is on.
    PushRelay,
    /// Whether the daemon checks in with the relay every minute.
    Heartbeat,
    /// A check a newer daemon added, which this client can't name.
    #[serde(other)]
    Other,
}

impl SystemCheckId {
    /// Display name, e.g. `Public URL`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::PublicUrl => "Public URL",
            Self::Docker => "Docker Engine",
            Self::IngressPorts => "Ports 80/443",
            Self::Ingress => "Ingress",
            Self::Dns => "DNS providers",
            Self::Builder => "Build machine",
            Self::Telemetry => "Telemetry export",
            Self::SecretKey => "Secret key",
            Self::RuntimeDirectory => "API socket",
            Self::Tailnet => "Tailnet node",
            Self::Backups => "Backups",
            Self::Certificates => "Certificates",
            Self::GithubApp => "GitHub App",
            Self::WebhookHostname => "Webhook hostname",
            Self::Mcp => "Public MCP endpoint",
            Self::PushRelay => "Push relay",
            Self::Heartbeat => "Daemon heartbeat",
            Self::Other => "Other check",
        }
    }
}

string_enum! {
    #[serde]
    /// A check's verdict. Only `fail` makes `piquelctl doctor` exit nonzero.
    pub enum CheckStatus {
        /// As expected.
        Pass => "pass",
        /// Works, but likely not as intended.
        Warn => "warn",
        /// Broken; follow the next step.
        Fail => "fail",
        /// Not applicable to this configuration, or not available to check.
        Skip => "skip",
    }
}
