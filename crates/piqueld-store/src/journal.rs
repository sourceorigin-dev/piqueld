//! Persist intent before a runtime request and record its observed outcome afterward.
use super::{Attribution, EnvironmentId, Store, StoreError, new_id, now_ms};
use piqueld_core::observability::{Diagnostic, DiagnosticCode, EventScope};
use piqueld_core::{ErrorChain as _, EventDetail, EventKind, Phase};
use sqlx::SqliteConnection;

/// Handle to one journaled runtime request, recorded in `active_actions` until
/// finished. Lifecycle: `begin_action` (or `begin_daemon_action` or
/// `begin_application_action`), then `action_request` before each attempt,
/// `action_retry` after a retryable failure, `action_progress` with what it
/// observes while it runs, and finally `finish_action`. Actions left open by a
/// crash are closed by `interrupt_actions` as `action_outcome_unknown`.
#[derive(Clone, Debug)]
pub struct JournalAction {
    /// Stable action ID.
    pub id: String,
    /// Operation it ran under, if any.
    operation_id: Option<String>,
    /// Environment it acted on, if any.
    environment_id: Option<String>,
    /// Application generation it ran against.
    generation: Option<i64>,
    /// Phase it belongs to.
    phase: Phase,
    /// Resource it acted on.
    resource: Option<String>,
    /// Operation attempt it ran in.
    attempt: Option<i64>,
    /// When it started, in Unix milliseconds.
    started_at_ms: i64,
    /// Who requested the action: its operation's actor when it started (a
    /// later restart by someone else does not change it), or the caller of a
    /// request outside any operation.
    actor_user_id: Option<String>,
    /// Credential that requested it.
    actor_credential_id: Option<String>,
    /// Host operator UID that requested it.
    actor_operator_uid: Option<i64>,
    /// Daemon component that requested it.
    actor_system: Option<String>,
}
impl JournalAction {
    /// A daemon-scoped action outside any operation, starting now.
    fn daemon(phase: Phase, resource: Option<&str>) -> Self {
        Self {
            id: new_id("action"),
            operation_id: None,
            environment_id: None,
            generation: None,
            phase,
            resource: resource.map(str::to_owned),
            attempt: None,
            started_at_ms: now_ms(),
            actor_user_id: None,
            actor_credential_id: None,
            actor_operator_uid: None,
            actor_system: None,
        }
    }
}
/// A step of a [`JournalAction`]'s lifecycle, recorded as one event.
enum Step<'a> {
    /// `action_started`: the action was journaled.
    Started,
    /// `action_requested`: attempt `retry` is about to be sent.
    Requested {
        /// Attempt number.
        retry: i64,
    },
    /// `action_retry`: attempt `retry` failed with `diagnostic` and will be
    /// retried after `delay`, as `message` says.
    Retry {
        /// Attempt number.
        retry: i64,
        /// How long until the retry.
        delay: std::time::Duration,
        /// Why the attempt failed.
        diagnostic: &'a Diagnostic,
        /// Description of the retry.
        message: &'a str,
    },
    /// `action_progressed`: what the running action observed.
    Progressed(&'a EventDetail),
    /// `action_succeeded`, or `action_failed` with a diagnostic.
    Finished(Option<&'a Diagnostic>),
}
impl Step<'_> {
    /// The event's kind.
    fn kind(&self) -> EventKind {
        match self {
            Self::Started => EventKind::ActionStarted,
            Self::Requested { .. } => EventKind::ActionRequested,
            Self::Retry { .. } => EventKind::ActionRetry,
            Self::Progressed(_) => EventKind::ActionProgressed,
            Self::Finished(None) => EventKind::ActionSucceeded,
            Self::Finished(Some(_)) => EventKind::ActionFailed,
        }
    }
}
impl Store {
    /// Journals a runtime request before it is made, optionally under an
    /// operation whose environment, generation, attempt, and actor are copied
    /// onto the action. Without an operation the action is daemon-scoped.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn begin_action(
        &self,
        operation: Option<&str>,
        phase: Phase,
        resource: Option<&str>,
    ) -> Result<JournalAction, StoreError> {
        let mut tx = self.begin_immediate().await?;
        let mut action = JournalAction {
            operation_id: operation.map(str::to_owned),
            ..JournalAction::daemon(phase, resource)
        };
        if let Some(id) = operation {
            let op = Self::operation_on(&mut tx, id).await?;
            action.environment_id = Some(op.environment_id.to_string());
            action.generation = Some(i64::try_from(op.generation).map_err(StoreError::corrupt)?);
            action.attempt = Some(i64::try_from(op.attempt).map_err(StoreError::corrupt)?);
        }
        Self::attribute_action_on(&mut tx, &mut action, operation).await?;
        Self::start_action_on(&mut tx, &action).await?;
        tx.commit().await.map_err(StoreError::database)?;
        Ok(action)
    }
    /// Journals a daemon-scoped runtime request made on behalf of
    /// `requested_by`'s operation, e.g. shared gateway changes a deployment
    /// needs: it records the operation's actor but belongs to no environment.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn begin_daemon_action(
        &self,
        requested_by: Option<&str>,
        phase: Phase,
        resource: Option<&str>,
    ) -> Result<JournalAction, StoreError> {
        let mut tx = self.begin_immediate().await?;
        let mut action = JournalAction::daemon(phase, resource);
        Self::attribute_action_on(&mut tx, &mut action, requested_by).await?;
        Self::start_action_on(&mut tx, &action).await?;
        tx.commit().await.map_err(StoreError::database)?;
        Ok(action)
    }
    /// Journals an environment-owned runtime request made outside any
    /// operation on behalf of `actor`.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn begin_application_action(
        &self,
        actor: Attribution<'_>,
        environment: &EnvironmentId,
        phase: Phase,
        resource: Option<&str>,
    ) -> Result<JournalAction, StoreError> {
        let mut tx = self.begin_immediate().await?;
        let action = JournalAction {
            environment_id: Some(environment.to_string()),
            actor_user_id: actor.user_id.map(str::to_owned),
            actor_credential_id: actor.credential_id.map(str::to_owned),
            actor_operator_uid: actor.operator_uid().map(i64::from),
            actor_system: actor.system.map(|system| system.as_str().to_owned()),
            ..JournalAction::daemon(phase, resource)
        };
        Self::start_action_on(&mut tx, &action).await?;
        tx.commit().await.map_err(StoreError::database)?;
        Ok(action)
    }
    /// Snapshots `operation`'s current actor onto `action`, so restarting the
    /// operation later does not reattribute it.
    async fn attribute_action_on(
        tx: &mut SqliteConnection,
        action: &mut JournalAction,
        operation: Option<&str>,
    ) -> Result<(), StoreError> {
        let actor = sqlx::query!(
            "SELECT actor_user_id,actor_credential_id,actor_operator_uid,actor_system FROM operations WHERE id=?1",
            operation,
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if let Some(actor) = actor {
            action.actor_user_id = actor.actor_user_id;
            action.actor_credential_id = actor.actor_credential_id;
            action.actor_operator_uid = actor.actor_operator_uid;
            action.actor_system = actor.actor_system;
        }
        Ok(())
    }
    /// Inserts the `active_actions` row and its `action_started` event.
    async fn start_action_on(
        tx: &mut SqliteConnection,
        action: &JournalAction,
    ) -> Result<(), StoreError> {
        let phase = action.phase.as_str();
        sqlx::query!(
            "INSERT INTO active_actions(id,operation_id,environment_id,generation,phase,resource,attempt,started_at_ms,
            actor_user_id,actor_credential_id,actor_operator_uid,actor_system)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            action.id,
            action.operation_id,
            action.environment_id,
            action.generation,
            phase,
            action.resource,
            action.attempt,
            action.started_at_ms,
            action.actor_user_id,
            action.actor_credential_id,
            action.actor_operator_uid,
            action.actor_system,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        Self::action_event_on(tx, action, Step::Started).await
    }
    /// Records that attempt `retry` is about to be sent to the runtime.
    /// Fails with `StoreError::IllegalTransition` if the action is no longer active.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn action_request(
        &self,
        action: &JournalAction,
        retry: u32,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        let retry = i64::from(retry);
        let changed = sqlx::query!(
            "UPDATE active_actions SET retry=?1 WHERE id=?2",
            retry,
            action.id,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .rows_affected();
        if changed != 1 {
            return Err(StoreError::IllegalTransition);
        }
        Self::action_event_on(&mut tx, action, Step::Requested { retry }).await?;
        tx.commit().await.map_err(StoreError::database)
    }
    /// Records a retryable failure and the backoff before the next attempt.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn action_retry(
        &self,
        action: &JournalAction,
        retry: u32,
        delay: std::time::Duration,
        diagnostic: &Diagnostic,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        let message = format!(
            "{}; retry scheduled in {} ms",
            diagnostic.summary,
            delay.as_millis()
        );
        let step = Step::Retry {
            retry: i64::from(retry),
            delay,
            diagnostic,
            message: &message,
        };
        Self::action_event_on(&mut tx, action, step).await?;
        tx.commit().await.map_err(StoreError::database)
    }
    /// Records what an action waits for and any new timeout deadline.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn action_wait(
        &self,
        action: &JournalAction,
        reason: piqueld_core::timeline::WaitReason,
        deadline: Option<std::time::SystemTime>,
    ) -> Result<(), StoreError> {
        let deadline_at_ms = deadline.and_then(|time| {
            let since_epoch = time.duration_since(std::time::UNIX_EPOCH).ok()?;
            i64::try_from(since_epoch.as_millis()).ok()
        });
        self.action_progress(
            action,
            &EventDetail::Waiting {
                reason,
                deadline_at_ms,
            },
        )
        .await
    }

    /// Records what an open action observed while it runs
    /// (`action_progressed`), e.g. a service's tasks while it waits for a
    /// rollout.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn action_progress(
        &self,
        action: &JournalAction,
        detail: &EventDetail,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        Self::action_progress_on(&mut tx, action, detail).await?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// Records an observation in the transaction that produced it.
    pub(super) async fn action_progress_on(
        tx: &mut SqliteConnection,
        action: &JournalAction,
        detail: &EventDetail,
    ) -> Result<(), StoreError> {
        Self::action_event_on(tx, action, Step::Progressed(detail)).await
    }
    /// Records the action's final outcome (`action_succeeded`, or
    /// `action_failed` with a diagnostic) and removes it from `active_actions`.
    /// Cancelled or superseded failures are logged at info rather than error.
    /// A failure that can't be recorded is logged at ERROR with the storage
    /// error, so the caller keeps the action's own error.
    ///
    /// # Errors
    /// Returns the storage error recording a success, such as
    /// `StoreError::IllegalTransition` if the action was already closed.
    pub async fn finish_action(
        &self,
        action: &JournalAction,
        diagnostic: Option<Diagnostic>,
    ) -> Result<(), StoreError> {
        match (
            self.close_action(action, diagnostic.as_ref()).await,
            diagnostic,
        ) {
            (Err(error), Some(diagnostic)) => {
                tracing::error!(
                    error = %error.chain_line(),
                    action_id = %action.id,
                    operation_id = ?action.operation_id,
                    diagnostic_id = %diagnostic.id,
                    code = %diagnostic.code,
                    summary = %diagnostic.summary,
                    "a failed action's outcome could not be recorded"
                );
                Ok(())
            }
            (closed, _) => closed,
        }
    }

    /// Records `action`'s outcome and removes it from `active_actions`, as
    /// [`Self::finish_action`] does.
    ///
    /// # Errors
    /// Returns the storage error, `StoreError::IllegalTransition` if the
    /// action was already closed.
    async fn close_action(
        &self,
        action: &JournalAction,
        diagnostic: Option<&Diagnostic>,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        let active =
            sqlx::query_scalar!("SELECT COUNT(*) FROM active_actions WHERE id=?1", action.id,)
                .fetch_one(&mut *tx)
                .await
                .map_err(StoreError::database)?;
        if active == 0 {
            return Err(StoreError::IllegalTransition);
        }
        match diagnostic {
            Some(diagnostic)
                if matches!(
                    DiagnosticCode::parse(&diagnostic.code),
                    Some(DiagnosticCode::Cancelled | DiagnosticCode::Superseded)
                ) =>
            {
                tracing::info!(diagnostic_id=%diagnostic.id,action_id=%action.id,operation_id=?action.operation_id,code=%diagnostic.code,"action stopped");
            }
            Some(diagnostic) => {
                tracing::error!(diagnostic_id=%diagnostic.id,action_id=%action.id,operation_id=?action.operation_id,code=%diagnostic.code,"action failed");
            }
            None => {}
        }
        Self::action_event_on(&mut tx, action, Step::Finished(diagnostic)).await?;
        sqlx::query!("DELETE FROM active_actions WHERE id=?1", action.id,)
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// Closes `action` with `result`'s outcome, with `diagnose`'s diagnostic
    /// of its error, and returns `result`.
    ///
    /// # Errors
    /// Returns `result`'s error, or the storage error recording its success.
    pub async fn end_action<T, E: From<StoreError>>(
        &self,
        action: &JournalAction,
        result: Result<T, E>,
        diagnose: impl FnOnce(&E) -> Diagnostic,
    ) -> Result<T, E> {
        self.finish_action(action, result.as_ref().err().map(diagnose))
            .await?;
        result
    }

    /// Appends the event of `action`'s `step` to `events`. Daemon-scoped
    /// actions force their diagnostic scope to `Daemon`; finished actions
    /// also record their duration. A retry's message overrides its
    /// diagnostic's summary.
    async fn action_event_on(
        tx: &mut SqliteConnection,
        action: &JournalAction,
        step: Step<'_>,
    ) -> Result<(), StoreError> {
        let (kind, finished) = (step.kind().as_str(), matches!(step, Step::Finished(_)));
        let (retry, delay_ms, diagnostic, message, detail) = match step {
            Step::Started => (None, None, None, None, None),
            Step::Requested { retry } => (Some(retry), None, None, None, None),
            Step::Retry {
                retry,
                delay,
                diagnostic,
                message,
            } => (
                Some(retry),
                Some(i64::try_from(delay.as_millis()).unwrap_or(i64::MAX)),
                Some(diagnostic),
                Some(message),
                None,
            ),
            Step::Progressed(detail) => (None, None, None, None, Some(detail)),
            Step::Finished(diagnostic) => (None, None, diagnostic, None, None),
        };
        let diagnostic = diagnostic.cloned().map(|mut d| {
            if action.environment_id.is_none() {
                d.scope = EventScope::Daemon;
            }
            d
        });
        let diagnostic = diagnostic.as_ref();
        let now = now_ms();
        let duration = finished.then_some(now.saturating_sub(action.started_at_ms));
        let scope = diagnostic
            .map_or(
                if action.environment_id.is_some() {
                    EventScope::Application
                } else {
                    EventScope::Daemon
                },
                |d| d.scope,
            )
            .as_str();
        let code = diagnostic.map(|d| d.code.as_str());
        let id = diagnostic.map(|d| d.id.as_str());
        let build = if let Some(EventDetail::Build { build_id }) = detail {
            let step = piqueld_core::timeline::StepKey {
                phase: action.phase,
                resource: action.resource.clone(),
            };
            Some(format!("{step} · build #{build_id}"))
        } else {
            None
        };
        let message = message
            .or(build.as_deref())
            .or_else(|| diagnostic.map(|d| d.summary.as_str()));
        let json = diagnostic
            .map(serde_json::to_string)
            .transpose()
            .map_err(StoreError::corrupt)?;
        let detail = detail
            .map(serde_json::to_string)
            .transpose()
            .map_err(StoreError::corrupt)?;
        let phase = action.phase.as_str();
        sqlx::query!(
            "INSERT INTO events(application_id,environment_id,operation_id,generation,attempt,kind,message,
            error_code,phase,resource,created_at_ms,scope,action_id,retry,duration_ms,diagnostic_id,
            diagnostic_json,actor_user_id,actor_credential_id,actor_operator_uid,actor_system,detail_json,
            retry_delay_ms)
            VALUES((SELECT application_id FROM environments WHERE id=?1),?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)",
            action.environment_id,
            action.operation_id,
            action.generation,
            action.attempt,
            kind,
            message,
            code,
            phase,
            action.resource,
            now,
            scope,
            action.id,
            retry,
            duration,
            id,
            json,
            action.actor_user_id,
            action.actor_credential_id,
            action.actor_operator_uid,
            action.actor_system,
            detail,
            delay_ms,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }
    /// Closes incomplete action records without inventing an external outcome.
    /// Each open action (all of them, or only `operation`'s) gets an
    /// `action_outcome_unknown` event and is removed from `active_actions`.
    ///
    /// # Errors
    /// Returns a storage error; reconciliation must not resume if it cannot record recovery.
    pub async fn interrupt_actions(&self, operation: Option<&str>) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        Self::close_actions_on(&mut tx, operation, None, now_ms()).await?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// Closes all outstanding actions in scope with their shared failure,
    /// or with an unknown outcome after an interruption.
    pub(super) async fn close_actions_on(
        tx: &mut SqliteConnection,
        operation: Option<&str>,
        failure: Option<&Diagnostic>,
        now: i64,
    ) -> Result<(), StoreError> {
        let event_kind = if failure.is_some() {
            EventKind::ActionFailed
        } else {
            EventKind::ActionOutcomeUnknown
        }
        .as_str();
        let message = failure.map_or("Execution was interrupted before its result was committed; reconciliation will inspect current runtime state", |d| d.summary.as_str());
        let code = failure.map(|d| d.code.as_str());
        let id = failure.map(|d| d.id.as_str());
        let json = failure
            .map(serde_json::to_string)
            .transpose()
            .map_err(StoreError::corrupt)?;
        sqlx::query!(
            "INSERT INTO events(application_id,environment_id,operation_id,generation,attempt,kind,message,phase,
            resource,created_at_ms,scope,action_id,retry,actor_user_id,actor_credential_id,actor_operator_uid,actor_system,
            error_code,diagnostic_id,diagnostic_json,duration_ms)
            SELECT (SELECT application_id FROM environments WHERE id=active_actions.environment_id),
            environment_id,operation_id,generation,attempt,?3,?4,phase,resource,?1,
            CASE WHEN environment_id IS NULL THEN 'daemon' ELSE 'application' END,
            id,retry,actor_user_id,actor_credential_id,actor_operator_uid,actor_system,
            ?5,?6,?7,CASE WHEN ?5 IS NOT NULL THEN MAX(0,?1-started_at_ms) END
            FROM active_actions
            WHERE ?2 IS NULL OR operation_id=?2",
            now,
            operation,
            event_kind,
            message,
            code,
            id,
            json,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!(
            "DELETE FROM active_actions WHERE ?1 IS NULL OR operation_id=?1",
            operation,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }
}
