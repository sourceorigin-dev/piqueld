//! Export of the daemon's telemetry, and environments receiving it.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{EnvironmentId, EnvironmentName};

/// Export of the daemon's traces, metrics and logs over OTLP, and of its
/// containers' logs and resource usage.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TelemetryStatus {
    /// The collector, from `[telemetry] endpoint` or saved through the API,
    /// if set and the caller has `system:read`, then the receiving service of each granted environment
    /// the caller can read.
    pub destinations: Vec<TelemetryDestinationStatus>,
    /// Whether container log and resource usage collection is enabled.
    /// Queued records may still be delivered after collection stops.
    #[serde(default)]
    pub containers: bool,
}

impl TelemetryStatus {
    /// What is exported, as status output describes it.
    #[must_use]
    pub const fn exported(&self) -> &'static str {
        if self.containers {
            "daemon traces, metrics and logs; container logs and resource usage"
        } else {
            "daemon traces, metrics and logs. Container collection off. Queued records may still arrive."
        }
    }
}

/// One collector receiving the daemon's telemetry.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TelemetryDestinationStatus {
    /// OTLP/gRPC endpoint: `https://`, `http://` or `unix://`.
    pub endpoint: String,
    /// Where request headers come from, such as
    /// `from /run/credentials/piqueld.service/otlp-headers`, or `saved` for
    /// headers saved through the API; never their values. Absent without
    /// headers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<String>,
    /// The environment whose receiving service this is; absent for the
    /// collector.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver: Option<TelemetryReceiver>,
    /// When the collector last accepted an export, in Unix milliseconds;
    /// absent before the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_success_ms: Option<i64>,
    /// Records dropped since the daemon started, because the queue was full
    /// or the collector failed or rejected them.
    pub dropped: u64,
    /// Whether the collector accepted the last export.
    #[serde(default)]
    pub connected: bool,
    /// Whether exports have failed for at least a minute without a success.
    pub failing: bool,
}

impl TelemetryDestinationStatus {
    /// How export is going, in a few words: failing for a minute,
    /// connected, reconnecting after a success, or not connected yet.
    #[must_use]
    pub const fn state(&self) -> &'static str {
        match (self.failing, self.connected, self.last_success_ms) {
            (true, _, _) => "failing",
            (false, true, _) => "connected",
            (false, false, Some(_)) => "reconnecting",
            (false, false, None) => "not connected yet",
        }
    }
}

/// The environment a telemetry destination is the receiving service of.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TelemetryReceiver {
    /// Stable environment ID.
    pub environment_id: EnvironmentId,
    /// Its application's current name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<crate::ApplicationName>,
    /// Its current name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<EnvironmentName>,
}

impl TelemetryReceiver {
    /// Environment `environment_id`, before its names are looked up.
    #[must_use]
    pub const fn new(environment_id: EnvironmentId) -> Self {
        Self {
            environment_id,
            application: None,
            environment: None,
        }
    }
}

/// The collector the daemon exports its own telemetry to: the
/// `[telemetry]` endpoint, or one saved through the API.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TelemetryExport {
    /// The selected OTLP/gRPC endpoint. Absent while nothing is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// Whether the daemon could not load the saved collector, for example
    /// because its headers cannot be decrypted.
    #[serde(default)]
    pub unavailable: bool,
    /// Whether the collector has headers. Never includes their values.
    #[serde(default)]
    pub headers: bool,
    /// Where the endpoint in use comes from: none (`default`), saved through
    /// the API (`changed`), or `[telemetry] endpoint` in the configuration
    /// file (`configured`).
    #[serde(default)]
    pub source: super::SettingSource,
    /// Whether one is saved in the database, including one left unused
    /// while the configuration file sets the endpoint.
    #[serde(default)]
    pub stored: bool,
}

/// What `PUT /api/v1/system/telemetry/export` takes: the collector and the
/// headers sent to it.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TelemetryExportRequest {
    /// OTLP/gRPC collector. Use `https://host[:port]` or `http://host[:port]`
    /// without credentials or a path, or `unix:///absolute/path` for a Unix socket.
    pub endpoint: String,
    /// gRPC metadata sent with every export, such as a collector token, one
    /// `name: value` per line. Omit it to keep saved headers for the same
    /// endpoint. To change endpoints, replace them or send an empty string
    /// to remove them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<String>,
}

/// Shows whether headers are given, never their values.
impl std::fmt::Debug for TelemetryExportRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TelemetryExportRequest")
            .field("endpoint", &self.endpoint)
            .field("headers", &self.headers.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Grants or revokes an environment's telemetry.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentTelemetryRequest {
    /// Whether its receiving service gets every application's telemetry.
    pub granted: bool,
}

/// Whether an environment receives the daemon's telemetry.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TelemetryReport {
    /// Whether the environment is granted the daemon's telemetry.
    pub granted: bool,
    /// The deployed service receiving it, if the current runtime target has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver: Option<crate::ServiceName>,
    /// The daemon's export to that service, while it is granted and deployed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<TelemetryDestinationStatus>,
}
