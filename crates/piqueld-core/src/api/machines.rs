//! Machines as the API reports them: each one's settings with what its Swarm
//! node and Docker Engine say, and the address the Swarm advertises.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::machines::Machine;
use crate::names::string_enum;

/// A machine, where its settings come from, and what Swarm and its Docker
/// Engine report about it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct MachineView {
    /// The machine and its settings.
    #[serde(flatten)]
    pub machine: Machine,
    /// `configured` while a `[machines.<name>]` table of the configuration
    /// file sets it, which the API can't change, `changed` once saved
    /// through the API, and `default` for the host's settings until then.
    pub source: super::SettingSource,
    /// Whether the configuration file's machine takes the place of one saved
    /// through the API, which only deleting it removes.
    #[serde(default)]
    pub overrides_stored: bool,
    /// What Swarm and its engine report.
    pub health: MachineHealth,
}

/// What Swarm and a machine's Docker Engine report about it.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct MachineHealth {
    /// What Swarm reports about its node.
    pub swarm: NodeState,
    /// Its Swarm node ID, once it joined and the daemon matched it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// Whether its Docker Engine answered just now; absent for the host, and
    /// while Swarm reports the node down, when the daemon doesn't try.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_reachable: Option<bool>,
    /// Why its Docker Engine didn't answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

string_enum! {
    #[serde]
    /// What Swarm reports about a machine's node.
    #[derive(Default)]
    pub enum NodeState {
        /// It is in the Swarm and answering.
        Ready => "ready",
        /// It is in the Swarm, but Swarm doesn't hear from it, such as while
        /// it is off.
        Down => "down",
        /// No node of the Swarm is this machine yet: it hasn't joined, or the
        /// daemon couldn't reach its Docker Engine to match it.
        NotJoined => "not_joined",
        /// The Swarm couldn't be read.
        #[default]
        Unknown => "unknown",
    }
}

/// The address the Swarm's manager, this host, listens on for the other
/// machines.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct SwarmAddress {
    /// The address it advertises, where machines reconnect after a restart;
    /// absent when Docker couldn't be read.
    pub advertised: Option<String>,
    /// `docker.swarm_address`; when it differs from `advertised`, machines
    /// can't stay joined until `piqueld swarm recreate` re-creates the Swarm.
    pub configured: Option<String>,
}

impl SwarmAddress {
    /// Whether the Swarm must be re-created on `configured` before other
    /// machines can stay joined.
    #[must_use]
    pub fn needs_recreate(&self) -> bool {
        self.configured.is_some() && self.advertised.is_some() && self.advertised != self.configured
    }
}

/// Every machine, and the address the Swarm advertises to them, as
/// `GET /api/v1/system/machines` lists them.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct Machines {
    /// Every machine by name, the host included.
    pub machines: Vec<MachineView>,
    /// The Swarm's address.
    pub address: SwarmAddress,
}
