//! Machines set through the API, kept in `machines`: the other machines of
//! the host's Swarm, and the host's own settings once changed (see
//! `piqueld_core::machines`).
use crate::{Author, SecurityEvent, Store, StoreError};
use piqueld_core::machines::{
    EngineEndpoint, Machine, MachineName, MachineSettings, MachineState, PreviewCapacity,
};

/// A `machines` row.
struct MachineRow {
    /// The machine's name.
    name: String,
    /// Its Docker Engine, `tcp://host:port`; `NULL` for the host.
    docker: Option<String>,
    /// 1 when it runs previews.
    previews: i64,
    /// Millicores previews may reserve; `NULL` for no limit.
    preview_cpu_millis: Option<i64>,
    /// Bytes of memory previews may reserve; `NULL` for no limit.
    preview_memory_bytes: Option<i64>,
    /// How many previews may run; `NULL` for no limit.
    preview_count: Option<i64>,
    /// Placement prefers the highest.
    priority: i64,
    /// `active`, `draining` or `disabled`.
    state: String,
    /// 1 when it alerts while unavailable.
    alert: i64,
}

impl MachineRow {
    /// The machine this row records.
    fn decode(self) -> Result<Machine, StoreError> {
        let previews = (self.previews != 0)
            .then(|| {
                Ok::<_, StoreError>(PreviewCapacity {
                    cpu_millis: self
                        .preview_cpu_millis
                        .map(u32::try_from)
                        .transpose()
                        .map_err(StoreError::corrupt)?,
                    memory_bytes: self
                        .preview_memory_bytes
                        .map(u64::try_from)
                        .transpose()
                        .map_err(StoreError::corrupt)?,
                    previews: self
                        .preview_count
                        .map(u32::try_from)
                        .transpose()
                        .map_err(StoreError::corrupt)?,
                })
            })
            .transpose()?;
        Ok(Machine {
            name: MachineName::parse(self.name).map_err(StoreError::corrupt)?,
            settings: MachineSettings {
                docker: self
                    .docker
                    .map(EngineEndpoint::try_from)
                    .transpose()
                    .map_err(StoreError::corrupt)?,
                previews,
                priority: u16::try_from(self.priority).map_err(StoreError::corrupt)?,
                state: MachineState::parse(&self.state).ok_or(StoreError::Corrupt)?,
                alert: self.alert != 0,
            },
        })
    }
}

impl Store {
    /// Every machine set through the API, by name.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn machines(&self) -> Result<Vec<Machine>, StoreError> {
        sqlx::query_as!(
            MachineRow,
            "SELECT name AS \"name!\",docker,previews,preview_cpu_millis,preview_memory_bytes,preview_count,priority,state,alert FROM machines ORDER BY name"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(MachineRow::decode)
        .collect()
    }

    /// Adds `machine`, or replaces its settings, which the author's actor
    /// needs `settings:manage` for. Records a `machine_changed` security
    /// event and audit entry.
    ///
    /// # Errors
    /// Refusal, [`piqueld_core::machines::MachineError`], or storage errors.
    pub async fn put_machine(
        &self,
        author: impl Into<Author<'_>>,
        machine: &Machine,
    ) -> Result<(), StoreError> {
        let Machine { name, settings } = machine;
        settings.check(name)?;
        let mut change = self.begin_integration_change(author).await?;
        let (key, docker, priority, state) = (
            name.as_str(),
            settings.docker.as_ref().map(ToString::to_string),
            i64::from(settings.priority),
            settings.state.as_str(),
        );
        let capacity = settings.previews.as_ref();
        let (cpu, memory, count, previews, alert) = (
            capacity
                .and_then(|capacity| capacity.cpu_millis)
                .map(i64::from),
            capacity
                .and_then(|capacity| capacity.memory_bytes)
                .map(i64::try_from)
                .transpose()
                .map_err(StoreError::corrupt)?,
            capacity
                .and_then(|capacity| capacity.previews)
                .map(i64::from),
            i64::from(capacity.is_some()),
            i64::from(settings.alert),
        );
        let existed = sqlx::query_scalar!(
            "SELECT 1 AS \"found!: i64\" FROM machines WHERE name=?1",
            key
        )
        .fetch_optional(&mut *change.tx)
        .await
        .map_err(StoreError::database)?
        .is_some();
        sqlx::query!(
            "INSERT INTO machines(name,docker,previews,preview_cpu_millis,preview_memory_bytes,preview_count,priority,state,alert)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
            ON CONFLICT(name) DO UPDATE SET docker=excluded.docker,previews=excluded.previews,preview_cpu_millis=excluded.preview_cpu_millis,preview_memory_bytes=excluded.preview_memory_bytes,preview_count=excluded.preview_count,priority=excluded.priority,state=excluded.state,alert=excluded.alert",
            key, docker, previews, cpu, memory, count, priority, state, alert
        )
        .execute(&mut *change.tx)
        .await
        .map_err(StoreError::database)?;
        let verb = if existed { "changed" } else { "added" };
        let message = format!("The machine {key} was {verb}");
        let audit = format!(
            "machine {key} {verb}: {}",
            serde_json::to_string(settings).map_err(StoreError::corrupt)?
        );
        change
            .commit(SecurityEvent::MachineChanged, &message, &audit)
            .await
    }

    /// Removes the machine `name`, which the author's actor needs
    /// `settings:manage` for. Removing the host's row resets it to its
    /// defaults. Records a `machine_changed` security event and audit entry.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when no row names it, or refusal or
    /// storage errors.
    pub async fn delete_machine(
        &self,
        author: impl Into<Author<'_>>,
        name: &MachineName,
    ) -> Result<(), StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let key = name.as_str();
        let removed = sqlx::query!("DELETE FROM machines WHERE name=?1", key)
            .execute(&mut *change.tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        if removed == 0 {
            return Err(StoreError::NotFound);
        }
        let message = format!("The machine {key} was removed");
        let audit = format!("machine {key} removed");
        change
            .commit(SecurityEvent::MachineChanged, &message, &audit)
            .await
    }
}

#[cfg(test)]
mod tests;
