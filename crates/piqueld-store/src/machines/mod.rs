//! Machines: the host and the other machines of its Swarm, kept in
//! `machines`, and the list every part of the daemon reads while it runs
//! (see `piqueld_core::machines`).
use crate::{Author, Store, StoreError};
use piqueld_core::access::{GlobalPermission, Permission};
use piqueld_core::machines::{
    Machine, MachineError, MachineName, MachineSettings, MachineState, PreviewCapacity, TcpEndpoint,
};

/// The permission every machine change needs.
const MANAGE: Permission = Permission::Global(GlobalPermission::MachinesManage);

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
    /// When it was added, in Unix milliseconds.
    created_at_ms: i64,
    /// When it last changed, in Unix milliseconds.
    updated_at_ms: i64,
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
                    .map(TcpEndpoint::try_from)
                    .transpose()
                    .map_err(StoreError::corrupt)?,
                previews,
                priority: u16::try_from(self.priority).map_err(StoreError::corrupt)?,
                state: MachineState::parse(&self.state).ok_or(StoreError::Corrupt)?,
                alert: self.alert != 0,
            },
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
        })
    }
}

impl Store {
    /// Reads every machine, by name.
    pub(crate) async fn stored_machines(
        pool: &sqlx::SqlitePool,
    ) -> Result<Vec<Machine>, StoreError> {
        sqlx::query_as!(
            MachineRow,
            "SELECT name AS \"name!\",docker,previews,preview_cpu_millis,preview_memory_bytes,preview_count,priority,state,alert,created_at_ms,updated_at_ms FROM machines ORDER BY name"
        )
        .fetch_all(pool)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(MachineRow::decode)
        .collect()
    }

    /// Every machine now, by name, the host included. Read them where they
    /// apply, rather than once, so a change applies without a restart.
    #[must_use]
    pub fn machines(&self) -> Vec<Machine> {
        self.machines.borrow().clone()
    }

    /// Notifies after every machine change, for what follows them, such as
    /// the Docker boundary's engines.
    #[must_use]
    pub fn machine_changes(&self) -> tokio::sync::watch::Receiver<Vec<Machine>> {
        self.machines.subscribe()
    }

    /// Adds the machine `name`, or replaces its settings, which the author's
    /// actor needs `machines:manage` for, checked in the same transaction,
    /// which also records the change in the audit trail. It applies once
    /// committed, while the writer is still held.
    ///
    /// # Errors
    /// Refusal, [`MachineError`], or storage errors.
    pub async fn put_machine(
        &self,
        author: impl Into<Author<'_>>,
        name: &MachineName,
        settings: MachineSettings,
    ) -> Result<Machine, StoreError> {
        settings.check(name)?;
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        author.actor.require_on(&mut tx, MANAGE, None).await?;
        let now = crate::now_ms();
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
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .is_some();
        sqlx::query!(
            "INSERT INTO machines(name,docker,previews,preview_cpu_millis,preview_memory_bytes,preview_count,priority,state,alert,created_at_ms,updated_at_ms)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10)
            ON CONFLICT(name) DO UPDATE SET docker=excluded.docker,previews=excluded.previews,preview_cpu_millis=excluded.preview_cpu_millis,preview_memory_bytes=excluded.preview_memory_bytes,preview_count=excluded.preview_count,priority=excluded.priority,state=excluded.state,alert=excluded.alert,updated_at_ms=excluded.updated_at_ms",
            key, docker, previews, cpu, memory, count, priority, state, alert, now
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let change = format!(
            "machine {key} {}: {}",
            if existed { "changed" } else { "added" },
            serde_json::to_string(&settings).map_err(StoreError::corrupt)?
        );
        self.commit_machines(author, tx, &change).await?;
        self.machines()
            .into_iter()
            .find(|machine| machine.name == *name)
            .ok_or(StoreError::NotFound)
    }

    /// Removes the machine `name`, which the author's actor needs
    /// `machines:manage` for. The host can't be removed.
    ///
    /// # Errors
    /// Refusal, [`MachineError::RemoveHost`], absence, or storage errors.
    pub async fn remove_machine(
        &self,
        author: impl Into<Author<'_>>,
        name: &MachineName,
    ) -> Result<(), StoreError> {
        if name.is_host() {
            return Err(MachineError::RemoveHost.into());
        }
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        author.actor.require_on(&mut tx, MANAGE, None).await?;
        let key = name.as_str();
        let removed = sqlx::query!("DELETE FROM machines WHERE name=?1", key)
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        if removed == 0 {
            return Err(StoreError::NotFound);
        }
        self.commit_machines(author, tx, &format!("machine {key} removed"))
            .await
    }

    /// Records `change` in the audit trail, commits `tx`, and reloads the
    /// machines while the writer is still held, so changes apply in the
    /// order they commit.
    async fn commit_machines(
        &self,
        author: Author<'_>,
        mut tx: crate::WriteTransaction<'_>,
        change: &str,
    ) -> Result<(), StoreError> {
        let appended = author
            .record_on(&mut tx, 200, Some(change), (None, None))
            .await?;
        let _writer = tx.commit_holding().await.map_err(StoreError::database)?;
        appended.committed();
        let machines = Self::stored_machines(&self.pool).await?;
        self.machines.send_replace(machines);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
