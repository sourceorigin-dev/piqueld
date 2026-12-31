//! Runtime status writes are guarded by the operation that observed them.

use super::{
    ApplicationState, EnvironmentId, EnvironmentStatus, Store, StoreError, decode_name, now_ms,
};
use piqueld_core::{EventKind, RuntimeHealth};
use sqlx::SqliteConnection;

impl Store {
    /// Reads the environment's last observed status.
    ///
    /// # Errors
    /// Returns a storage error or `NotFound`.
    pub async fn status(&self, id: &EnvironmentId) -> Result<EnvironmentStatus, StoreError> {
        Self::status_on(&mut *self.connection().await?, id).await
    }

    /// Reads status on an existing connection or transaction.
    pub(super) async fn status_on(
        connection: &mut SqliteConnection,
        id: &EnvironmentId,
    ) -> Result<EnvironmentStatus, StoreError> {
        let app_id = id.as_str();
        let row = sqlx::query!(
            "SELECT state,message,runtime_health,health_observed_at_ms,updated_at_ms FROM environment_status WHERE environment_id=?1",
            app_id
        )
        .fetch_optional(connection)
        .await
        .map_err(StoreError::database)?
        .ok_or(StoreError::NotFound)?;
        Ok(EnvironmentStatus {
            environment_id: id.clone(),
            state: decode_name(&row.state)?,
            runtime_health: row.runtime_health,
            health_observed_at_ms: row.health_observed_at_ms,
            message: row.message,
            updated_at_ms: row.updated_at_ms,
        })
    }

    /// Updates status only for the environment's latest operation.
    /// Records `status_changed` only when the state or message actually changes.
    /// Returns whether `operation_id` is still the latest operation, so callers
    /// can stop superseded work.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn set_status_for_operation(
        &self,
        operation_id: &str,
        state: ApplicationState,
        message: Option<&str>,
    ) -> Result<bool, StoreError> {
        let mut tx = self.begin_immediate().await?;
        Self::set_status_for_operation_on(&mut tx, operation_id, state, message).await?;
        let current=sqlx::query_scalar!("SELECT id FROM operations WHERE environment_id=(SELECT environment_id FROM operations WHERE id=?1) ORDER BY created_at_ms DESC,id DESC LIMIT 1",operation_id).fetch_optional(&mut *tx).await.map_err(StoreError::database)?.flatten();
        tx.commit().await.map_err(StoreError::database)?;
        Ok(current.as_deref() == Some(operation_id))
    }

    /// Updates status in `tx` if `operation_id` is still the latest operation.
    pub(super) async fn set_status_for_operation_on(
        tx: &mut SqliteConnection,
        operation_id: &str,
        state: ApplicationState,
        message: Option<&str>,
    ) -> Result<(), StoreError> {
        let now = now_ms();
        let state = state.as_str();
        let changed = sqlx::query!("UPDATE environment_status SET state=?1,message=?2,updated_at_ms=?3 WHERE (state!=?1 OR message IS NOT ?2) AND environment_id=(SELECT environment_id FROM operations WHERE id=?4) AND ?4=(SELECT latest.id FROM operations latest WHERE latest.environment_id=environment_status.environment_id ORDER BY latest.created_at_ms DESC,latest.id DESC LIMIT 1)",state,message,now,operation_id)
            .execute(&mut *tx).await.map_err(StoreError::database)?.rows_affected();
        if changed == 1 {
            Self::operation_event(tx, operation_id, EventKind::StatusChanged, Some(state), now)
                .await?;
        }
        Ok(())
    }

    /// Unconditionally upserts an environment's status within `tx`, clearing
    /// its message; callers are responsible for operation guards.
    pub(super) async fn write_status(
        tx: &mut SqliteConnection,
        id: &str,
        state: ApplicationState,
        now: i64,
    ) -> Result<(), StoreError> {
        let state = state.as_str();
        sqlx::query!("INSERT INTO environment_status(environment_id,state,message,updated_at_ms) VALUES(?1,?2,NULL,?3) ON CONFLICT(environment_id) DO UPDATE SET state=excluded.state,message=excluded.message,updated_at_ms=excluded.updated_at_ms",id,state,now)
            .execute(&mut *tx).await.map_err(StoreError::database)?;
        Ok(())
    }

    /// Records a meaningful observed health transition without overwriting intent
    /// progress. A stopped environment is `stopped` when no owned replica or
    /// task runs, else `degraded`. Otherwise health is `absent` with no services,
    /// `ready` when every expected service is observed and converged, else
    /// `degraded`. Expected are the services of the
    /// operation's target while in progress, else of the active target, none once
    /// deleted. Records `health_changed` when the value changes; the observation
    /// time refreshes then, or once a scan interval old.
    /// # Errors
    /// Returns a store error. Superseded observations are ignored.
    pub async fn record_health(
        &self,
        operation_id: &str,
        observed: &piqueld_core::ObservedApplication,
    ) -> Result<(), StoreError> {
        let mut tx = self.snapshot().await?;
        let expected = sqlx::query!(
            r#"SELECT json_extract(service.value,'$.name') AS "name!: String",
            json_extract(service.value,'$.replicas') AS "replicas!: i64"
            FROM operations o JOIN environments e ON e.id=o.environment_id,
            json_each(CASE WHEN o.kind='delete' THEN NULL
            WHEN o.state IN ('requested','running') AND o.target_json IS NOT NULL THEN o.target_json
            ELSE e.resolved_json END,'$.services') service
            WHERE o.id=?1"#,
            operation_id
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let stopped = sqlx::query_scalar!(
            r#"SELECT e.id AS "id!" FROM operations o JOIN environments e ON e.id=o.environment_id WHERE o.id=?1 AND e.stopped=1 AND o.kind!='delete'"#,
            operation_id
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .as_deref()
        .map(decode_name::<EnvironmentId>)
        .transpose()?;
        let recorded = sqlx::query!(
            "SELECT s.runtime_health,s.health_observed_at_ms,s.healthy_replicas,s.desired_replicas FROM environment_status s JOIN operations o ON o.environment_id=s.environment_id WHERE o.id=?1",
            operation_id
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)?;
        let desired = if stopped.is_some() {
            0
        } else {
            expected.iter().map(|service| service.replicas).sum::<i64>()
        };
        let services = || {
            observed.services.iter().filter(|service| {
                stopped
                    .as_ref()
                    .is_none_or(|id| service.is_owned_by(self.instance_id(), id))
            })
        };
        let matching = |name: &str| services().find(|service| service.name == name);
        let healthy = expected
            .iter()
            .filter_map(|service| matching(&service.name))
            .map(|service| i64::from(service.healthy_replicas()))
            .sum::<i64>();
        let health = if stopped.is_some() {
            if services().all(|service| {
                service.replicas == 0 && service.tasks.iter().all(|task| !task.state.is_live())
            }) {
                RuntimeHealth::Stopped
            } else {
                RuntimeHealth::Degraded
            }
        } else if observed.services.is_empty() {
            RuntimeHealth::Absent
        } else if expected
            .iter()
            .all(|service| matching(&service.name).is_some())
            && services().all(|service| service.convergence == piqueld_core::Convergence::Converged)
        {
            RuntimeHealth::Ready
        } else {
            RuntimeHealth::Degraded
        };
        let now = now_ms();
        let refresh_ms = crate::seconds_ms(self.settings().reconciliation.scan_interval_seconds);
        if recorded.is_some_and(|recorded| {
            recorded.runtime_health.as_deref() == Some(health.as_str())
                && recorded.healthy_replicas == Some(healthy)
                && recorded.desired_replicas == Some(desired)
                && recorded
                    .health_observed_at_ms
                    .is_some_and(|at| now.saturating_sub(at) < refresh_ms)
        }) {
            return Ok(());
        }
        let mut tx = self.begin_immediate().await?;
        let stored = health.as_str();
        let changed=sqlx::query!("UPDATE environment_status SET runtime_health=?1 WHERE runtime_health IS NOT ?1 AND environment_id=(SELECT environment_id FROM operations WHERE id=?2) AND ?2=(SELECT latest.id FROM operations latest WHERE latest.environment_id=environment_status.environment_id ORDER BY latest.created_at_ms DESC,latest.id DESC LIMIT 1)",stored,operation_id).execute(&mut *tx).await.map_err(StoreError::database)?.rows_affected();
        sqlx::query!("UPDATE environment_status SET health_observed_at_ms=?1,healthy_replicas=?3,desired_replicas=?4 WHERE environment_id=(SELECT environment_id FROM operations WHERE id=?2) AND ?2=(SELECT id FROM operations WHERE environment_id=environment_status.environment_id ORDER BY created_at_ms DESC,id DESC LIMIT 1)",now,operation_id,healthy,desired).execute(&mut *tx).await.map_err(StoreError::database)?;
        if changed == 1 {
            let event_kind = EventKind::HealthChanged.as_str();
            sqlx::query!("INSERT INTO events(application_id,environment_id,operation_id,generation,kind,message,created_at_ms) SELECT (SELECT application_id FROM environments WHERE id=operations.environment_id),environment_id,id,generation,?4,?1,?2 FROM operations WHERE id=?3",stored,now,operation_id,event_kind).execute(&mut *tx).await.map_err(StoreError::database)?;
        }
        tx.commit().await.map_err(StoreError::database)
    }
}

impl From<EnvironmentStatus> for piqueld_core::api::EnvironmentStatusView {
    /// Projects persisted environment status into its API view.
    fn from(status: EnvironmentStatus) -> Self {
        Self {
            environment_id: status.environment_id,
            state: status.state,
            runtime_health: status.runtime_health,
            health_observed_at_ms: status.health_observed_at_ms,
            message: status.message,
            updated_at_ms: status.updated_at_ms,
        }
    }
}
