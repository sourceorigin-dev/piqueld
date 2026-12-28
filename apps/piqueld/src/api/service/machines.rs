//! Machines: the configuration file's, read-only, then those saved through
//! the API, each with what Swarm and its engine report, and handing them to
//! the Docker boundary, which applies them at once.
use super::{ApplicationError, ApplicationService, Author};
use piqueld_core::api::{MachineView, Machines, SettingSource, SwarmAddress};
use piqueld_core::machines::{Machine, MachineName, MachineSettings};
use piqueld_store::StoreError;
use std::collections::BTreeMap;

/// What the configuration file pins, as a refused change names it.
const PINNED: &str = "machines of this name";

impl ApplicationService {
    /// The machines the configuration file declares, by name.
    fn file_machines(&self) -> Option<&BTreeMap<MachineName, MachineSettings>> {
        Some(&self.configuration.as_ref()?.daemon.machines)
    }

    /// Whether the configuration file declares the machine `name`.
    fn pins_machine(&self, name: &MachineName) -> bool {
        self.file_machines()
            .is_some_and(|machines| machines.contains_key(name))
    }

    /// Every machine in use, by name, with where its settings come from and
    /// whether the file's takes the place of a saved one: the file's, the
    /// saved ones it doesn't pin, and the host with its defaults when
    /// neither sets it.
    async fn machines_in_use(
        &self,
    ) -> Result<BTreeMap<MachineName, (MachineSettings, SettingSource, bool)>, StoreError> {
        let mut machines = BTreeMap::from([(
            MachineName::host(),
            (MachineSettings::host(), SettingSource::Default, false),
        )]);
        for stored in self.store.machines().await? {
            machines.insert(
                stored.name,
                (stored.settings, SettingSource::Changed, false),
            );
        }
        for (name, settings) in self.file_machines().into_iter().flatten() {
            let overrides = machines
                .get(name)
                .is_some_and(|(_, source, _)| *source == SettingSource::Changed);
            machines.insert(
                name.clone(),
                (settings.clone(), SettingSource::Configured, overrides),
            );
        }
        Ok(machines)
    }

    /// Every machine, the host included, with what Swarm and its engine
    /// report, and the address the Swarm advertises to them.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn machines(&self) -> Result<Machines, ApplicationError> {
        let (address, mut health) = match &self.docker {
            Some(docker) => docker.machine_health().await,
            None => (
                SwarmAddress {
                    advertised: None,
                    configured: None,
                },
                BTreeMap::new(),
            ),
        };
        Ok(Machines {
            machines: (self.machines_in_use().await?.into_iter())
                .map(|(name, (settings, source, overrides_stored))| MachineView {
                    health: health.remove(&name).unwrap_or_default(),
                    machine: Machine { name, settings },
                    source,
                    overrides_stored,
                })
                .collect(),
            address,
        })
    }

    /// Adds `machine`, or replaces its settings, and applies it at once.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while the configuration file
    /// declares it, or the store's refusal, such as settings that don't fit
    /// the machine.
    pub async fn put_machine(
        &self,
        author: impl Into<Author<'_>>,
        machine: &Machine,
    ) -> Result<(), ApplicationError> {
        if self.pins_machine(&machine.name) {
            return Err(ApplicationError::IntegrationPinned(PINNED));
        }
        self.store.put_machine(author, machine).await?;
        self.apply_machines().await;
        Ok(())
    }

    /// Removes the saved machine `name`, or resets the host's saved settings
    /// to its defaults. Works while the configuration file declares it, to
    /// delete the one saved before.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] when only the file declares
    /// it, or the store's refusal or absence.
    pub async fn delete_machine(
        &self,
        author: impl Into<Author<'_>>,
        name: &MachineName,
    ) -> Result<(), ApplicationError> {
        match self.store.delete_machine(author, name).await {
            Err(StoreError::NotFound) if self.pins_machine(name) => {
                Err(ApplicationError::IntegrationPinned(PINNED))
            }
            deleted => {
                deleted?;
                self.apply_machines().await;
                Ok(())
            }
        }
    }

    /// Hands the machines in use to the Docker boundary, each other machine
    /// with its engine. A read failure keeps the machines in use.
    pub(crate) async fn apply_machines(&self) {
        let Some(docker) = &self.docker else {
            return;
        };
        (self.machines)
            .apply(self.machines_in_use(), async |machines| {
                docker.nodes().set_machines(
                    (machines.into_iter())
                        .filter_map(|(name, (settings, ..))| Some((name, settings.docker?))),
                );
            })
            .await;
    }
}
