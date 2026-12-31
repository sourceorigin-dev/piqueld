//! Durable operation records; execution policy belongs to the controller.

use super::{
    ApplicationState, EnvironmentId, Operation, OperationKind, OperationState, Store, StoreError,
    decode_name, new_id, now_ms,
};
use piqueld_core::observability::{DeploymentFailure, DiagnosticCode};
use piqueld_core::{EventKind, api::DeploymentOrigin};
use sqlx::SqliteConnection;

/// Raw `operations` columns as stored; `decode` validates them into an `Operation`.
struct OperationRow {
    /// Operation ID.
    id: String,
    /// ID of the owning environment.
    environment_id: String,
    /// Operation kind, as stored text.
    kind: String,
    /// Operation state, as stored text.
    state: String,
    /// Application generation it ran against.
    generation: i64,
    /// Current attempt.
    attempt: i64,
    /// Failed attempts in a row.
    consecutive_failures: i64,
    /// Current phase, as stored text.
    phase: Option<String>,
    /// Resource being worked on.
    resource: Option<String>,
    /// Diagnostic code of the last failure.
    error_code: Option<String>,
    /// Message of the last failure.
    error_message: Option<String>,
    /// When it was created, in Unix milliseconds.
    created_at_ms: i64,
    /// When it last changed, in Unix milliseconds.
    updated_at_ms: i64,
    /// When it started, in Unix milliseconds; `NULL` until it does.
    started_at_ms: Option<i64>,
    /// When it finished, in Unix milliseconds; `NULL` while unfinished.
    finished_at_ms: Option<i64>,
}
impl OperationRow {
    /// Parses enum text and converts counters, treating any mismatch as corruption.
    fn decode(self) -> Result<Operation, StoreError> {
        Ok(Operation {
            id: self.id,
            environment_id: EnvironmentId::parse(self.environment_id)
                .map_err(StoreError::corrupt)?,
            kind: decode_name(&self.kind)?,
            state: decode_name(&self.state)?,
            generation: u64::try_from(self.generation).map_err(StoreError::corrupt)?,
            attempt: u64::try_from(self.attempt).map_err(StoreError::corrupt)?,
            consecutive_failures: u64::try_from(self.consecutive_failures)
                .map_err(StoreError::corrupt)?,
            phase: self.phase.as_deref().map(decode_name).transpose()?,
            resource: self.resource,
            error_code: self.error_code,
            error_message: self.error_message,
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
            started_at_ms: self.started_at_ms,
            finished_at_ms: self.finished_at_ms,
        })
    }
}

impl Store {
    /// Fetches an operation, including cancelled history.
    ///
    /// # Errors
    /// Returns a storage error or `NotFound`.
    pub async fn operation(&self, id: &str) -> Result<Operation, StoreError> {
        Self::operation_on(&mut *self.connection().await?, id).await
    }

    /// Fetches an operation on an existing connection or transaction.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn operation_on(
        connection: &mut SqliteConnection,
        id: &str,
    ) -> Result<Operation, StoreError> {
        sqlx::query_as!(OperationRow,
            r#"SELECT o.id AS "id!",o.environment_id,o.kind,o.state,o.generation,o.attempt,o.consecutive_failures,p.phase AS "phase?: String",p.resource AS "resource?: String",o.error_code,o.error_message,o.created_at_ms,o.updated_at_ms,o.started_at_ms,o.finished_at_ms FROM operations o JOIN operation_progress p ON p.operation_id=o.id WHERE o.id=?1"#, id)
            .fetch_optional(connection).await.map_err(StoreError::database)?
            .ok_or(StoreError::NotFound)?.decode()
    }

    /// Fetches the newest operation for an environment.
    ///
    /// # Errors
    /// Returns a storage or decoding error.
    pub async fn latest_operation_for_environment(
        &self,
        id: &EnvironmentId,
    ) -> Result<Option<Operation>, StoreError> {
        let id = id.as_str();
        sqlx::query_as!(OperationRow,
            r#"SELECT o.id AS "id!",o.environment_id,o.kind,o.state,o.generation,o.attempt,o.consecutive_failures,p.phase AS "phase?: String",p.resource AS "resource?: String",o.error_code,o.error_message,o.created_at_ms,o.updated_at_ms,o.started_at_ms,o.finished_at_ms FROM operations o JOIN operation_progress p ON p.operation_id=o.id WHERE o.environment_id=?1 ORDER BY o.created_at_ms DESC,o.id DESC LIMIT 1"#, id)
            .fetch_optional(&self.pool).await.map_err(StoreError::database)?
            .map(OperationRow::decode).transpose()
    }

    /// Fetches the newest operation of every environment that has one, by
    /// environment, in one query.
    ///
    /// # Errors
    /// Returns a storage or decoding error.
    pub async fn latest_operations(
        &self,
    ) -> Result<std::collections::HashMap<EnvironmentId, Operation>, StoreError> {
        sqlx::query_as!(OperationRow,
            r#"SELECT o.id AS "id!",o.environment_id,o.kind,o.state,o.generation,o.attempt,o.consecutive_failures,p.phase AS "phase?: String",p.resource AS "resource?: String",o.error_code,o.error_message,o.created_at_ms,o.updated_at_ms,o.started_at_ms,o.finished_at_ms FROM environments e JOIN operations o ON o.id=(SELECT latest.id FROM operations latest WHERE latest.environment_id=e.id ORDER BY latest.created_at_ms DESC,latest.id DESC LIMIT 1) JOIN operation_progress p ON p.operation_id=o.id"#)
            .fetch_all(&self.pool).await.map_err(StoreError::database)?
            .into_iter()
            .map(|row| {
                let operation = row.decode()?;
                Ok((operation.environment_id.clone(), operation))
            })
            .collect()
    }

    /// Records a transition only if this is still the latest operation.
    /// `failure` must be present exactly when moving to `Failed`. Entering
    /// `Running` counts a new attempt; failures and successes update
    /// `consecutive_failures`. Terminal states snapshot the deployment attempt,
    /// and every real state change appends its matching operation event.
    ///
    /// # Errors
    /// Returns a storage error or `IllegalTransition` when superseded.
    pub async fn transition_operation(
        &self,
        id: &str,
        from: OperationState,
        to: OperationState,
        failure: Option<&OperationFailure>,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        Self::transition_operation_on(&mut tx, id, from, to, failure).await?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// [`Self::transition_operation`] in `tx`.
    pub(super) async fn transition_operation_on(
        tx: &mut SqliteConnection,
        id: &str,
        from: OperationState,
        to: OperationState,
        failure: Option<&OperationFailure>,
    ) -> Result<(), StoreError> {
        if !from.can_transition_to(to) || failure.is_some() != (to == OperationState::Failed) {
            return Err(StoreError::IllegalTransition);
        }
        let now = now_ms();
        let finished = to.terminal().then_some(now);
        let (code, message) = failure
            .map(|failure| (failure.code.as_str(), failure.message.as_str()))
            .unzip();
        let (from_state, to_state) = (from.as_str(), to.as_str());
        let changed = sqlx::query!(
            "UPDATE operations SET consecutive_failures=CASE WHEN ?1='failed' THEN consecutive_failures+1 WHEN ?1='succeeded' THEN 0 ELSE consecutive_failures END,attempt=attempt+CASE WHEN ?1='running' AND state!='running' THEN 1 ELSE 0 END,state=?1,error_code=?2,error_message=?3,updated_at_ms=?4,started_at_ms=CASE WHEN ?1='requested' THEN NULL WHEN ?1='running' THEN COALESCE(started_at_ms,?4) ELSE started_at_ms END,finished_at_ms=?5 WHERE id=?6 AND state=?7 AND id=(SELECT latest.id FROM operations latest WHERE latest.environment_id=operations.environment_id ORDER BY latest.created_at_ms DESC,latest.id DESC LIMIT 1)",
            to_state,code,message,now,finished,id,from_state)
            .execute(&mut *tx).await.map_err(StoreError::database)?.rows_affected();
        if changed != 1 {
            return Err(StoreError::IllegalTransition);
        }
        if failure.and_then(|failure| failure.code.deployment_failure())
            == Some(DeploymentFailure::Job)
        {
            Self::request_job_cleanup_on(tx, id).await?;
        }
        if to.terminal() {
            Self::record_deployment_attempt(tx, id).await?;
        }
        if from != to {
            let kind = match to {
                OperationState::Requested => EventKind::ReconciliationRequested,
                OperationState::Running => EventKind::OperationStarted,
                OperationState::Succeeded => EventKind::OperationSucceeded,
                OperationState::Failed => EventKind::OperationFailed,
                OperationState::Cancelled => EventKind::OperationCancelled,
                OperationState::Superseded => EventKind::OperationSuperseded,
            };
            Self::operation_event(tx, id, kind, message, now).await?;
        }
        Ok(())
    }

    /// Stores the latest error while a deletion remains running.
    /// The operation stays `running` so the controller keeps retrying; the
    /// environment status shows the error and an `operation_failed` event is recorded.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn record_operation_error(
        &self,
        operation: &Operation,
        failure: &OperationFailure,
    ) -> Result<(), StoreError> {
        let now = now_ms();
        let (code, message) = (failure.code.as_str(), failure.message.as_str());
        let mut tx = self.begin_immediate().await?;
        let changed=sqlx::query!("UPDATE operations SET consecutive_failures=consecutive_failures+1,error_code=?1,error_message=?2,updated_at_ms=?3 WHERE id=?4 AND state='running'",code,message,now,operation.id)
            .execute(&mut *tx).await.map_err(StoreError::database)?.rows_affected();
        if changed != 1 {
            return Err(StoreError::IllegalTransition);
        }
        sqlx::query!("UPDATE environment_status SET state='deleting',message=?1,updated_at_ms=?2 WHERE environment_id=(SELECT environment_id FROM operations WHERE id=?3 AND kind='delete' AND state='running')",message,now,operation.id)
            .execute(&mut *tx).await.map_err(StoreError::database)?;
        Self::operation_event(
            &mut tx,
            &operation.id,
            EventKind::OperationFailed,
            Some(message),
            now,
        )
        .await?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// Atomically completes deletion after the controller verifies resource absence.
    /// Marks the operation succeeded with an `operation_succeeded` event, then removes the environment's
    /// notification state, open actions, replay receipts, and finally the
    /// environment row itself. Its events stay in the application's history.
    /// Deleting an application's last environment also removes the application
    /// and its history when its deletion was requested.
    ///
    /// # Errors
    /// Returns a storage error or `IllegalTransition` for stale work.
    pub async fn finish_delete_operation(&self, operation: &Operation) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        let now = now_ms();
        let changed = sqlx::query!("UPDATE operations SET state='succeeded',consecutive_failures=0,error_code=NULL,error_message=NULL,updated_at_ms=?1,finished_at_ms=?1 WHERE id=?2 AND kind='delete' AND state='running'",now,operation.id)
            .execute(&mut *tx).await.map_err(StoreError::database)?.rows_affected();
        if changed != 1 {
            return Err(StoreError::IllegalTransition);
        }
        Self::operation_event(
            &mut tx,
            &operation.id,
            EventKind::OperationSucceeded,
            None,
            now,
        )
        .await?;
        let id = operation.environment_id.as_str();
        sqlx::query!(
            "DELETE FROM notification_conditions WHERE environment_id=?1",
            id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!("DELETE FROM dependency_observations WHERE key=?1", id)
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        sqlx::query!("DELETE FROM active_actions WHERE environment_id=?1", id)
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        sqlx::query!("DELETE FROM request_receipts WHERE json_extract(response_json,'$.Operation.environment_id')=?1 OR json_extract(response_json,'$.Environment.id')=?1 OR json_extract(response_json,'$.Promotion.environment_id')=?1 OR json_extract(response_json,'$.Preview.preview.id')=?1",id).execute(&mut *tx).await.map_err(StoreError::database)?;
        let application = sqlx::query_scalar!(
            r#"SELECT application_id AS "application_id!" FROM environments WHERE id=?1 AND delete_intent=1"#,
            id
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        Self::detach_volumes_on(&mut tx, id).await?;
        sqlx::query!(
            "DELETE FROM environments WHERE id=?1 AND delete_intent=1",
            id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if let Some(application) = application {
            Self::finish_application_delete_on(&mut tx, &application).await?;
        }
        tx.commit().await.map_err(StoreError::database)
    }

    /// Removes an application being deleted once none of its environments
    /// remain, together with its application-owned events and replay receipts.
    /// Its grants cascade with it; scoped credentials that held grants only
    /// there would be left with no access, so they expire a minute later:
    /// meanwhile, a caller waiting on the deletion with one sees it finish
    /// (404) rather than being signed out (401).
    pub(super) async fn finish_application_delete_on(
        tx: &mut SqliteConnection,
        id: &str,
    ) -> Result<(), StoreError> {
        let removable = sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM applications WHERE id=?1 AND delete_intent=1 AND NOT EXISTS(SELECT 1 FROM environments WHERE application_id=?1)) AS "removable!: bool""#,
            id
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if !removable {
            return Ok(());
        }
        let expires_at = super::now_secs() + 60;
        sqlx::query!(
            "UPDATE auth_credentials SET expires_at=MIN(COALESCE(expires_at,?2),?2) WHERE scoped=1
             AND id IN (SELECT credential_id FROM auth_grants WHERE application_id=?1)
             AND NOT EXISTS (SELECT 1 FROM auth_grants g WHERE g.credential_id=auth_credentials.id
                 AND (g.application_id IS NULL OR g.application_id<>?1))",
            id,
            expires_at
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!("DELETE FROM applications WHERE id=?1", id)
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        sqlx::query!(
            "DELETE FROM events WHERE application_id=?1 AND scope='application'",
            id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!("DELETE FROM request_receipts WHERE json_extract(response_json,'$.Saved.application_id')=?1 OR json_extract(response_json,'$.Deleted.application_id')=?1",id).execute(&mut *tx).await.map_err(StoreError::database)?;
        Ok(())
    }

    /// Requests another attempt of the latest terminal operation or failed deletion.
    ///
    /// # Errors
    /// Returns a storage error or `IllegalTransition` if superseded.
    #[cfg(test)]
    pub(crate) async fn retry_operation(
        &self,
        operation: &Operation,
    ) -> Result<Operation, StoreError> {
        let mut tx = self.begin_immediate().await?;
        let (result, _) = Self::retry_operation_on(&mut tx, operation).await?;
        tx.commit().await.map_err(StoreError::database)?;
        Ok(result)
    }

    /// Resets the latest terminal operation (or a running deletion with a recorded
    /// error) back to `requested` inside `tx`, updating environment status and
    /// recording `reconciliation_requested`, and returns it with whether it
    /// was reset. Idempotent: if the operation is already requested or
    /// running it is returned unchanged.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn retry_operation_on(
        tx: &mut SqliteConnection,
        operation: &Operation,
    ) -> Result<(Operation, bool), StoreError> {
        let now = now_ms();
        let changed = sqlx::query!("UPDATE operations SET state='requested',error_code=NULL,error_message=NULL,started_at_ms=NULL,finished_at_ms=NULL,updated_at_ms=?1 WHERE id=?2 AND (state IN ('succeeded','failed','cancelled') OR (state='running' AND error_code IS NOT NULL)) AND id=(SELECT latest.id FROM operations latest WHERE latest.environment_id=operations.environment_id ORDER BY latest.created_at_ms DESC,latest.id DESC LIMIT 1)",now,operation.id)
            .execute(&mut *tx).await.map_err(StoreError::database)?.rows_affected();
        if changed != 1 {
            let current = Self::operation_on(tx, &operation.id).await?;
            if matches!(
                current.state,
                OperationState::Requested | OperationState::Running
            ) {
                return Ok((current, false));
            }
            return Err(StoreError::IllegalTransition);
        }
        let state = if operation.kind == OperationKind::Delete {
            ApplicationState::Deleting
        } else {
            ApplicationState::Pending
        };
        Self::write_status(tx, operation.environment_id.as_str(), state, now).await?;
        Self::operation_event(
            tx,
            &operation.id,
            EventKind::ReconciliationRequested,
            None,
            now,
        )
        .await?;
        let operation = Self::operation_on(tx, &operation.id).await?;
        Ok((operation, true))
    }

    /// Records a `resource_mutated` event after an action changed runtime state.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn mutation_event(&self, id: &str) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        Self::operation_event(&mut tx, id, EventKind::ResourceMutated, None, now_ms()).await?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// Whether the operation's target has been published as the environment's
    /// resolved state (see `publish_prepared`).
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn is_promoted(&self, id: &str) -> Result<bool, StoreError> {
        Ok(
            sqlx::query_scalar!("SELECT promoted FROM operations WHERE id=?1", id)
                .fetch_optional(&self.pool)
                .await
                .map_err(StoreError::database)?
                .ok_or(StoreError::NotFound)?
                != 0,
        )
    }

    /// Returns interrupted operations to the requested state on process startup.
    /// Each gets an `operation_interrupted` event and a cancelled deployment
    /// attempt snapshot before being reset. Returns the number reset.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn recover_interrupted(&self) -> Result<u64, StoreError> {
        let now = now_ms();
        let mut tx = self.begin_immediate().await?;
        let event_kind = EventKind::OperationInterrupted.as_str();
        sqlx::query!("INSERT INTO events(application_id,environment_id,operation_id,generation,attempt,kind,message,error_code,phase,resource,created_at_ms) SELECT (SELECT application_id FROM environments WHERE id=o.environment_id),o.environment_id,o.id,o.generation,o.attempt,?2,'daemon restarted during execution',o.error_code,p.phase,p.resource,?1 FROM operations o JOIN operation_progress p ON p.operation_id=o.id WHERE o.state='running'",now,event_kind).execute(&mut *tx).await.map_err(StoreError::database)?;
        let interrupted =
            sqlx::query_scalar!(r#"SELECT id AS "id!" FROM operations WHERE state='running'"#)
                .fetch_all(&mut *tx)
                .await
                .map_err(StoreError::database)?;
        for id in interrupted {
            let mut attempt = Self::operation_on(&mut tx, &id).await?;
            attempt.state = OperationState::Cancelled;
            attempt.updated_at_ms = now;
            attempt.finished_at_ms = Some(now);
            Self::save_deployment_attempt(&mut tx, &attempt).await?;
        }
        let count=sqlx::query!("UPDATE operations SET state='requested',updated_at_ms=?1,started_at_ms=NULL,error_code=NULL,error_message=NULL WHERE state='running'",now)
            .execute(&mut *tx).await.map_err(StoreError::database)?.rows_affected();
        tx.commit().await.map_err(StoreError::database)?;
        Ok(count)
    }

    /// Where the journal is now, read consistently: the newest event's ID,
    /// and the operation ID, attempt and start time of every attempt running.
    ///
    /// # Errors
    /// Returns a storage or decoding error.
    pub async fn journal_position(&self) -> Result<JournalPosition, StoreError> {
        let mut tx = self.snapshot().await?;
        let event = sqlx::query_scalar!(r#"SELECT COALESCE(MAX(id),0) AS "id!: i64" FROM events"#)
            .fetch_one(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        let running = sqlx::query!(
            r#"SELECT id AS "id!",attempt,started_at_ms AS "started_at_ms!" FROM operations WHERE state='running' AND started_at_ms IS NOT NULL"#
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(|row| {
            Ok((
                row.id,
                u64::try_from(row.attempt).map_err(StoreError::corrupt)?,
                row.started_at_ms,
            ))
        })
        .collect::<Result<_, StoreError>>()?;
        Ok(JournalPosition { event, running })
    }

    /// Prunes old terminal history, always retaining the latest operation per environment.
    /// Operations backing a deployment record or pending job cleanup are kept as well.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn prune_finished_operations(&self, cutoff_ms: i64) -> Result<u64, StoreError> {
        Ok(self.write(sqlx::query!("DELETE FROM operations WHERE NOT EXISTS(SELECT 1 FROM deployments WHERE deployments.id=operations.id) AND NOT EXISTS(SELECT 1 FROM job_cleanup WHERE job_cleanup.operation_id=operations.id) AND finished_at_ms < ?1 AND id != (SELECT latest.id FROM operations latest WHERE latest.environment_id=operations.environment_id ORDER BY latest.created_at_ms DESC,latest.id DESC LIMIT 1)",cutoff_ms))
            .await.map_err(StoreError::database)?.rows_affected())
    }

    /// Starts an operation of `kind` for `environment` in `tx` at `now`.
    /// Unless deleting, starts the environment and records the deployment
    /// in history (see `capture_deployment`).
    pub(super) async fn insert_operation(
        tx: &mut SqliteConnection,
        environment: &EnvironmentId,
        kind: OperationKind,
        now: i64,
    ) -> Result<Operation, StoreError> {
        let operation = Self::start_operation(tx, environment, kind, now).await?;
        if kind != OperationKind::Delete {
            Self::mark_stopped_on(tx, environment.as_str(), false, now).await?;
            Self::capture_deployment(tx, &operation.id, environment).await?;
        }
        Ok(operation)
    }

    /// Starts a refresh in `tx` at `now` and marks `environment` pending.
    /// Starts the environment unless `origin` is an automatic rollback.
    pub(super) async fn start_refresh_on(
        tx: &mut SqliteConnection,
        environment: &EnvironmentId,
        origin: &DeploymentOrigin,
        now: i64,
    ) -> Result<Operation, StoreError> {
        let operation = Self::start_operation(tx, environment, OperationKind::Refresh, now).await?;
        if !matches!(
            origin,
            DeploymentOrigin::Restore {
                rolled_back: Some(_),
                ..
            }
        ) {
            Self::mark_stopped_on(tx, environment.as_str(), false, now).await?;
        }
        Self::write_status(tx, environment.as_str(), ApplicationState::Pending, now).await?;
        Ok(operation)
    }

    /// Starts a new operation for `environment` within `tx`:
    /// 1. supersedes any requested or running operation, recording events and attempt snapshots;
    /// 2. inserts a `requested` operation at its application's current generation;
    /// 3. records the kind's request event.
    ///
    /// Its creation time is `now`, or just after the environment's newest
    /// operation's if the clock went back since: every query takes the
    /// newest creation time as the latest operation. Callers capture its
    /// deployment.
    pub(super) async fn start_operation(
        tx: &mut SqliteConnection,
        environment: &EnvironmentId,
        kind: OperationKind,
        now: i64,
    ) -> Result<Operation, StoreError> {
        let environment_id = environment.as_str();
        let event_kind = EventKind::OperationSuperseded.as_str();
        sqlx::query!("INSERT INTO events(application_id,environment_id,operation_id,generation,attempt,kind,message,error_code,phase,resource,created_at_ms) SELECT (SELECT application_id FROM environments WHERE id=?2),o.environment_id,o.id,o.generation,o.attempt,?3,'superseded by newer intent',o.error_code,p.phase,p.resource,?1 FROM operations o JOIN operation_progress p ON p.operation_id=o.id WHERE o.environment_id=?2 AND o.state IN ('requested','running')",now,environment_id,event_kind).execute(&mut *tx).await.map_err(StoreError::database)?;
        sqlx::query!(
            "INSERT INTO job_cleanup(operation_id)
             SELECT operation_id FROM builds WHERE id=(
                SELECT id FROM builds WHERE job IS NOT NULL AND operation_id=(
                    SELECT id FROM operations WHERE environment_id=?1 ORDER BY created_at_ms DESC,id DESC LIMIT 1
                ) ORDER BY id DESC LIMIT 1
             ) AND state IN ('running','interrupted') ON CONFLICT DO NOTHING",
            environment_id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let superseded=sqlx::query_scalar!(r#"UPDATE operations SET state='superseded',error_code=NULL,error_message=NULL,finished_at_ms=?1,updated_at_ms=?1 WHERE environment_id=?2 AND state IN ('requested','running') RETURNING id AS "id!""#,now,environment_id)
            .fetch_all(&mut *tx).await.map_err(StoreError::database)?;
        for previous in superseded {
            Self::record_deployment_attempt(tx, &previous).await?;
        }
        let id = new_id("operation");
        let name = kind.as_str();
        sqlx::query!("INSERT INTO operations(id,environment_id,generation,kind,state,created_at_ms,updated_at_ms) SELECT ?1,e.id,a.generation,?3,'requested',MAX(?4,(SELECT COALESCE(MAX(o.created_at_ms)+1,?4) FROM operations o WHERE o.environment_id=e.id)),?4 FROM environments e JOIN applications a ON a.id=e.application_id WHERE e.id=?2",id,environment_id,name,now)
            .execute(&mut *tx).await.map_err(StoreError::database)?;
        let event = match kind {
            OperationKind::Apply => EventKind::ApplicationApplied,
            OperationKind::Refresh => EventKind::RefreshRequested,
            OperationKind::Delete => EventKind::DeletionRequested,
        };
        Self::operation_event(tx, &id, event, None, now).await?;
        Self::operation_on(tx, &id).await
    }
}

/// Why an operation failed, as stored on it: `code` as its `error_code` and
/// `message` as its `error_message`.
#[derive(Debug)]
pub struct OperationFailure {
    /// The failure's class, which also decides its follow-up, such as job
    /// cleanup.
    pub code: DiagnosticCode,
    /// What went wrong, shown with the operation and on its event.
    pub message: String,
}

impl OperationFailure {
    /// A failure of class `code` that says `message`.
    #[must_use]
    pub fn new(code: DiagnosticCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Where the journal stood at one moment, see [`Store::journal_position`].
#[derive(Debug, Default)]
pub struct JournalPosition {
    /// The newest event's ID, or 0 without any.
    pub event: i64,
    /// Operation ID, attempt and start time of every attempt running.
    pub running: Vec<(String, u64, i64)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mutation;
    use crate::testing::template;

    /// Saves and deploys the empty application `name`, returning its operation.
    async fn deployed(store: &Store, name: &str) -> Operation {
        let saved = store.save_template(template(name, "[spec]"), true).await;
        store
            .operation(&saved.operation_id.expect("operation id is present"))
            .await
            .expect("operation succeeds")
    }

    #[tokio::test]
    async fn latest_operations_hold_the_newest_operation_of_every_environment() {
        let (_directory, store) = Store::temporary().await;
        let alpha = deployed(&store, "alpha").await;
        let beta = deployed(&store, "beta").await;
        store
            .force(Mutation::deploy(alpha.environment_id.clone()))
            .await
            .expect("force succeeds");
        let latest = store
            .latest_operations()
            .await
            .expect("latest operations succeeds");
        assert_eq!(latest.len(), 2);
        for id in [&alpha.environment_id, &beta.environment_id] {
            let expected = store
                .latest_operation_for_environment(id)
                .await
                .expect("latest operation for environment succeeds");
            assert_eq!(
                Some(&latest[id].id),
                expected.map(|operation| operation.id).as_ref()
            );
        }
        assert_ne!(latest[&alpha.environment_id].id, alpha.id);
    }

    /// An operation requested after the clock went back is still the latest,
    /// so it runs instead of the one it superseded.
    #[tokio::test]
    async fn operations_stay_ordered_when_the_clock_goes_back() {
        let (_directory, store) = Store::temporary().await;
        let first = deployed(&store, "alpha").await;
        let mut tx = store
            .begin_immediate()
            .await
            .expect("begin immediate succeeds");
        let second = Store::start_operation(
            &mut tx,
            &first.environment_id,
            OperationKind::Apply,
            first.created_at_ms - 60_000,
        )
        .await
        .expect("start operation succeeds");
        tx.commit().await.expect("commit succeeds");
        assert!(second.created_at_ms > first.created_at_ms);
        let latest = store
            .latest_operation_for_environment(&first.environment_id)
            .await
            .expect("latest operation for environment returns a value")
            .expect("the value is present");
        assert_eq!(latest.id, second.id);
        assert_eq!(
            store
                .operation(&first.id)
                .await
                .expect("operation succeeds")
                .state,
            OperationState::Superseded
        );
    }
}
