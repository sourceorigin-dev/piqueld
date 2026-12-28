//! Machines: the host, the only manager of its Swarm, and the other machines
//! that join it, each reached through its Docker Engine at an
//! [`EngineEndpoint`]. A machine with the previews role runs previews within
//! its [`PreviewCapacity`]; placement prefers the active machine with the
//! highest priority.
//!
//! A machine joins the Swarm by hand. The daemon then finds which machine a
//! new node is by asking each machine's engine for its node ID, and labels
//! the node with [`NODE_LABEL`], so it knows it by name even while it is off.
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub use crate::names::{MachineName, MachineNameError};

/// The Swarm node label, and the resource label, naming the machine a node
/// is or a resource lives on, such as `io.piqueld.node=nixosbtw`.
pub const NODE_LABEL: &str = "io.piqueld.node";

/// A machine's Docker Engine, reached at `tcp://host:port`, without
/// credentials or a path. Displays as configured.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(try_from = "String")]
#[schema(value_type = String)]
pub struct EngineEndpoint(String);

/// An endpoint that is not `tcp://host:port`.
#[derive(Debug, thiserror::Error)]
#[error("must be tcp://host:port")]
pub struct InvalidEndpoint;

impl TryFrom<String> for EngineEndpoint {
    type Error = InvalidEndpoint;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        let address = value
            .strip_prefix("tcp://")
            .map(|rest| rest.strip_suffix('/').unwrap_or(rest));
        let valid = address
            .and_then(|address| address.rsplit_once(':'))
            .is_some_and(|(host, port)| {
                !host.is_empty()
                    && !host.contains(['/', '@', '?', '#', ' '])
                    && (!host.contains(':') || host.starts_with('[') && host.ends_with(']'))
                    && port.parse::<u16>().is_ok()
            });
        if valid {
            Ok(Self(value))
        } else {
            Err(InvalidEndpoint)
        }
    }
}

impl EngineEndpoint {
    /// The engine's `host:port`, to connect to.
    #[must_use]
    pub fn address(&self) -> &str {
        let address = self.0.strip_prefix("tcp://").unwrap_or(&self.0);
        address.strip_suffix('/').unwrap_or(address)
    }
}

impl std::fmt::Display for EngineEndpoint {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

crate::names::string_enum! {
    #[serde]
    /// Whether placement may choose a machine.
    #[derive(Default)]
    pub enum MachineState {
        /// Placement may choose it.
        #[default]
        Active => "active",
        /// Placement chooses it for nothing new; what runs there stays.
        Draining => "draining",
        /// Placement chooses it for nothing new, and its alerts stop.
        Disabled => "disabled",
    }
}

/// How much of a machine previews may reserve: the CPU and memory limits of
/// their services times their replicas, and how many previews. Each limit
/// left out is unlimited.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewCapacity {
    /// Millicores of CPU previews may reserve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_millis: Option<u32>,
    /// Bytes of memory previews may reserve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// How many previews may run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previews: Option<u32>,
}

/// A machine's settings, as `PUT /api/v1/system/machines/{name}` and a
/// `[machines.<name>]` table of the configuration file set them. Each
/// setting left out takes its default: no previews role, priority 0, active,
/// and alerting.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MachineSettings {
    /// Its Docker Engine, as `tcp://host:port`; absent for the host, whose
    /// engine the daemon already uses. The connection is neither
    /// authenticated nor encrypted, and controls the machine's engine, so
    /// only the host should reach that port, over a network that encrypts
    /// its traffic, such as a tailnet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker: Option<EngineEndpoint>,
    /// The previews role: how much previews may reserve on it. Absent, it
    /// runs no previews.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previews: Option<PreviewCapacity>,
    /// Placement prefers the machine with the highest priority.
    #[serde(default)]
    pub priority: u16,
    /// Whether placement may choose it.
    #[serde(default)]
    pub state: MachineState,
    /// Whether it being unreachable for a while records `machine_unavailable`.
    /// Off for a machine that is often off, such as a workstation.
    #[serde(default = "MachineSettings::alerts_by_default")]
    pub alert: bool,
}

impl MachineSettings {
    /// A new machine alerts unless told otherwise.
    const fn alerts_by_default() -> bool {
        true
    }

    /// The host's settings until they are changed: it runs previews without
    /// limits, at priority 0, and never alerts, since the daemon runs on it.
    #[must_use]
    pub fn host() -> Self {
        Self {
            docker: None,
            previews: Some(PreviewCapacity::default()),
            priority: 0,
            state: MachineState::Active,
            alert: false,
        }
    }

    /// Checks that machine `name` has an engine endpoint exactly when it
    /// isn't the host.
    ///
    /// # Errors
    /// [`MachineError::HostEndpoint`] or [`MachineError::MissingEndpoint`].
    pub fn check(&self, name: &MachineName) -> Result<(), MachineError> {
        match (name.is_host(), &self.docker) {
            (true, Some(_)) => Err(MachineError::HostEndpoint),
            (false, None) => Err(MachineError::MissingEndpoint),
            _ => Ok(()),
        }
    }
}

/// A machine: its name and settings, as the database or a `[[machines]]`
/// entry of the configuration file holds it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct Machine {
    /// Its name.
    #[schema(value_type = String)]
    pub name: MachineName,
    /// Its settings.
    #[serde(flatten)]
    pub settings: MachineSettings,
}

/// Why a machine change was refused.
#[derive(Debug, thiserror::Error)]
pub enum MachineError {
    /// The host was given an engine endpoint.
    #[error("the host's Docker Engine is the one the daemon runs on: leave docker out")]
    HostEndpoint,
    /// Another machine has no engine endpoint.
    #[error("a machine other than the host needs docker, its Docker Engine as tcp://host:port")]
    MissingEndpoint,
}

#[cfg(test)]
mod tests;
