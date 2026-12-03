//! Machines: the host, the only manager of its Swarm, and the other machines
//! that join it, each reached through its Docker Engine at a [`TcpEndpoint`].
//! A machine with the previews role runs previews within its
//! [`PreviewCapacity`]; placement prefers the active machine with the highest
//! priority.
//!
//! A machine joins the Swarm by hand. The daemon then finds which machine a
//! new node is by asking each machine's engine for its node ID, and labels
//! the node with [`NODE_LABEL`], so it knows it by name even while it is off.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// The Swarm node label, and the resource label, naming the machine a node
/// is or a resource lives on, such as `io.piqueld.node=nixosbtw`.
pub const NODE_LABEL: &str = "io.piqueld.node";

crate::names::logical_name!(
    /// The name of a machine, such as `nixosbtw`. `host` names the host.
    MachineName,
    MachineNameError,
    "machine names"
);

impl MachineName {
    /// The name of the host, which is always a machine.
    const HOST: &str = "host";

    /// The host's name.
    #[must_use]
    pub fn host() -> Self {
        Self(Self::HOST.to_owned())
    }

    /// Whether this names the host.
    #[must_use]
    pub fn is_host(&self) -> bool {
        self.0 == Self::HOST
    }

    /// The machine `labels` place a resource or a Swarm node on, by their
    /// [`NODE_LABEL`]; `None` on the host.
    #[must_use]
    pub fn labelled(labels: &BTreeMap<String, String>) -> Option<Self> {
        Self::parse(labels.get(NODE_LABEL)?).ok()
    }
}

/// A daemon on another machine, reached at `tcp://host:port`, without
/// credentials or a path: a machine's Docker Engine, or a build machine's
/// `BuildKit` daemon. Displays as configured.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(try_from = "String")]
pub struct TcpEndpoint(String);

/// An endpoint that is not `tcp://host:port`.
#[derive(Debug, thiserror::Error)]
#[error("must be tcp://host:port")]
pub struct InvalidEndpoint;

impl TryFrom<String> for TcpEndpoint {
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

impl TcpEndpoint {
    /// The daemon's `host:port`, to connect to.
    #[must_use]
    pub fn address(&self) -> &str {
        let address = self.0.strip_prefix("tcp://").unwrap_or(&self.0);
        address.strip_suffix('/').unwrap_or(address)
    }
}

impl std::fmt::Display for TcpEndpoint {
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

/// What `machines:manage` sets on a machine.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MachineSettings {
    /// Its Docker Engine, as `tcp://host:port`; absent for the host, whose
    /// engine the daemon already uses. The connection is neither
    /// authenticated nor encrypted, and controls the machine's engine, so
    /// only the host should reach that port, over a network that encrypts
    /// its traffic, such as a tailnet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker: Option<TcpEndpoint>,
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

/// A machine as the API reports it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct Machine {
    /// Its name.
    pub name: MachineName,
    /// What `machines:manage` set.
    #[serde(flatten)]
    pub settings: MachineSettings,
    /// When it was added, in Unix milliseconds; the host's is when the
    /// database was created.
    pub created_at_ms: i64,
    /// When its settings last changed, in Unix milliseconds.
    pub updated_at_ms: i64,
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
    /// The host can't be removed.
    #[error("the host is always a machine: it can't be removed")]
    RemoveHost,
}

#[cfg(test)]
mod tests;
