//! Machines: every one with what Swarm and its engine report, and changes to
//! them, which apply at once (see `Store::put_machine`).

use super::{ApplicationError, ApplicationService};
use piqueld_core::api::{MachineView, Machines, SwarmAddress};
use piqueld_core::machines::{Machine, MachineName, MachineSettings};

impl ApplicationService {
    /// Every machine, the host included, with what Swarm and its engine
    /// report, and the address the Swarm advertises to them.
    pub async fn machines(&self) -> Machines {
        let (address, mut health) = match &self.docker {
            Some(docker) => docker.machine_health().await,
            None => (
                SwarmAddress {
                    advertised: None,
                    configured: None,
                },
                std::collections::BTreeMap::new(),
            ),
        };
        Machines {
            machines: self
                .store
                .machines()
                .into_iter()
                .map(|machine| MachineView {
                    health: health.remove(&machine.name).unwrap_or_default(),
                    machine,
                })
                .collect(),
            address,
        }
    }

    /// Adds the machine `name`, or replaces its settings.
    /// # Errors
    /// Refusal, settings that don't fit the machine, or storage errors.
    pub async fn put_machine(
        &self,
        author: impl Into<piqueld_store::Author<'_>>,
        name: &MachineName,
        settings: MachineSettings,
    ) -> Result<Machine, ApplicationError> {
        Ok(self.store.put_machine(author, name, settings).await?)
    }

    /// Removes the machine `name`; the host can't be removed.
    /// # Errors
    /// Refusal, the host, absence, or storage errors.
    pub async fn remove_machine(
        &self,
        author: impl Into<piqueld_store::Author<'_>>,
        name: &MachineName,
    ) -> Result<(), ApplicationError> {
        Ok(self.store.remove_machine(author, name).await?)
    }
}
