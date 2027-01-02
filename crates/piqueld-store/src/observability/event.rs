//! Immutable diagnostic history, independent of operation retention.
use crate::auth::access::{Visibility, scope_json};
use crate::{
    ApplicationId, EnvironmentId, Paging, Store, StoreError, days_ago_ms, decode_json, decode_name,
    decode_optional_json, new_id, now_ms,
};
use piqueld_core::{
    ErrorChain as _, Event, EventActor, EventDetail, EventKind, Operation,
    api::Page,
    observability::{Diagnostic, DiagnosticCode, EventFilter, EventScope, NotificationCategory},
    push::AlertCategory,
    sync::SystemActor,
    timeline::{PlanCoverage, StepKey},
};
use sqlx::{QueryBuilder, Sqlite, SqliteConnection};

/// A notification condition opening or recovering, with its source event.
#[derive(serde::Serialize)]
pub struct Incident {
    /// Failure category or recovery.
    pub category: NotificationCategory,
    /// The original event, including its stable ID and diagnostic.
    pub event: Event,
}

/// A history position and the pruning already accounted for when reading it.
/// An open condition can keep an older row alive past the pruning boundary.
#[derive(Clone, Copy, Debug)]
pub struct HistoryCursor {
    /// Last sequence or event ID covered by the page.
    position: i64,
    /// Retention pass at the start of a page inside a gap.
    generation: Option<i64>,
}

/// Retention and allocation bounds read in the same snapshot as a page.
#[derive(Clone, Copy)]
struct Coverage {
    /// Highest position removed by retention.
    pruned: i64,
    /// Last issued position, including deleted rows.
    latest: i64,
    /// Changes even when a newly pruned row precedes `pruned`.
    prune_generation: i64,
}

/// Last issued positions and retention boundaries for both feeds.
#[derive(Clone, Copy)]
pub struct HistoryBounds {
    /// Raw event IDs.
    events: Coverage,
    /// Announcement positions.
    incidents: Coverage,
}

impl HistoryBounds {
    /// Reads both feeds' bounds together for a history page or subscription.
    async fn read(db: &mut SqliteConnection) -> Result<Self, StoreError> {
        let row = sqlx::query!(
            r#"SELECT prune_generation,pruned_incident,pruned_through_id,
            COALESCE((SELECT seq FROM sqlite_sequence WHERE name='events'),0) AS "events!: i64",
            COALESCE((SELECT seq FROM sqlite_sequence WHERE name='incidents'),0) AS "incidents!: i64"
            FROM history_coverage WHERE singleton=1"#
        )
        .fetch_one(db)
        .await
        .map_err(StoreError::database)?;
        let coverage = |latest, pruned| Coverage {
            latest,
            pruned,
            prune_generation: row.prune_generation,
        };
        Ok(Self {
            events: coverage(row.events, row.pruned_through_id),
            incidents: coverage(row.incidents, row.pruned_incident),
        })
    }

    /// Whether this event position could have been issued, even if it has expired.
    #[must_use]
    pub fn includes_event(&self, cursor: HistoryCursor) -> bool {
        cursor.position <= self.events.latest
    }

    /// Whether this incident position could have been issued, even if it has expired.
    #[must_use]
    pub fn includes_incident(&self, cursor: HistoryCursor) -> bool {
        cursor.position <= self.incidents.latest
    }
}

impl Coverage {
    /// Resumes after the previous page unless retention has overtaken it.
    fn resume(&self, cursor: Option<HistoryCursor>) -> Result<i64, StoreError> {
        match cursor {
            Some(c) if c.position > self.latest => Err(StoreError::InvalidInput),
            Some(c) if c.position < self.pruned && c.generation != Some(self.prune_generation) => {
                Err(StoreError::HistoryExpired)
            }
            Some(c) => Ok(c.position),
            None => Ok(0),
        }
    }

    /// Records the retention pass only while paging through older retained rows.
    fn cursor(&self, position: i64) -> HistoryCursor {
        HistoryCursor {
            position,
            generation: (position < self.pruned).then_some(self.prune_generation),
        }
    }
}

impl std::str::FromStr for HistoryCursor {
    type Err = StoreError;

    fn from_str(cursor: &str) -> Result<Self, Self::Err> {
        let (position, generation) = match cursor.split_once(':') {
            Some((position, generation)) => (
                position,
                Some(
                    generation
                        .parse::<i64>()
                        .map_err(StoreError::invalid_input)?,
                ),
            ),
            None => (cursor, None),
        };
        let position = position.parse::<i64>().map_err(StoreError::invalid_input)?;
        if position < 0 || generation.is_some_and(|n| n < 0) {
            return Err(StoreError::InvalidInput);
        }
        Ok(Self {
            position,
            generation,
        })
    }
}

impl std::fmt::Display for HistoryCursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.position)?;
        if let Some(generation) = self.generation {
            write!(f, ":{generation}")?;
        }
        Ok(())
    }
}

/// One incident in announcement order.
#[derive(sqlx::FromRow)]
struct IncidentRow {
    /// Resume position independent of the source event's time.
    sequence: i64,
    /// Stored notification category.
    category: String,
    /// The retained source event.
    #[sqlx(flatten)]
    event: EventRow,
}

impl Store {
    /// Reads the current bounds before accepting a set of watches.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn history_bounds(&self) -> Result<HistoryBounds, StoreError> {
        HistoryBounds::read(&mut *self.connection().await?).await
    }

    /// Checks the selection and returns its attempt number as stored in `SQLite`.
    ///
    /// # Errors
    /// Returns an input error for an inverted time range, malformed ID or oversized attempt.
    pub fn validate_event_filter(filter: &EventFilter) -> Result<Option<i64>, StoreError> {
        if filter
            .since_ms
            .zip(filter.until_ms)
            .is_some_and(|(since, until)| since > until)
        {
            return Err(StoreError::InvalidInput);
        }
        if let Some(id) = &filter.application_id {
            ApplicationId::parse(id).map_err(StoreError::invalid_input)?;
        }
        if let Some(id) = &filter.environment_id {
            EnvironmentId::parse(id).map_err(StoreError::invalid_input)?;
        }
        filter
            .attempt
            .map(i64::try_from)
            .transpose()
            .map_err(StoreError::invalid_input)
    }

    /// The first incident after `after` that phones are alerted of, `visible`
    /// allows, and whose event is from `since_ms` or later and not of a
    /// preview or a deleted environment, with how to alert them.
    ///
    /// # Errors
    /// Returns storage errors.
    pub(crate) async fn next_alert(
        db: &mut SqliteConnection,
        visible: &Visibility,
        after: i64,
        since_ms: i64,
    ) -> Result<Option<(i64, AlertCategory)>, StoreError> {
        let mut query = QueryBuilder::new(
            "SELECT sequence,category FROM incidents JOIN events ON events.id=event_id
             WHERE (environment_id IS NULL OR EXISTS (SELECT 1 FROM environments v WHERE v.id=environment_id AND v.kind!='preview'))
             AND sequence > ",
        );
        query
            .push_bind(after)
            .push(" AND created_at_ms >= ")
            .push_bind(since_ms)
            .push(" AND category IN (");
        let mut categories = query.separated(",");
        for category in NotificationCategory::ALL {
            if AlertCategory::of(category).is_some() {
                categories.push_bind(category.as_str());
            }
        }
        query.push(")");
        EventRow::restrict(&mut query, visible);
        query.push(" ORDER BY sequence LIMIT 1");
        let Some((sequence, category)) = query
            .build_query_as::<(i64, String)>()
            .fetch_optional(db)
            .await
            .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        Ok(AlertCategory::of(decode_name(&category)?).map(|alert| (sequence, alert)))
    }

    /// Reads announced transitions and a resume position from one history snapshot.
    ///
    /// # Errors
    /// Returns expired history, invalid pagination or a storage error.
    pub async fn stream_incidents(
        &self,
        visible: &Visibility,
        application: Option<&ApplicationId>,
        environment: Option<&EnvironmentId>,
        category: Option<NotificationCategory>,
        cursor: Option<HistoryCursor>,
        limit: usize,
    ) -> Result<(Vec<Incident>, HistoryCursor), StoreError> {
        let paging = Paging::new(limit)?;
        let mut tx = self.snapshot().await?;
        let coverage = HistoryBounds::read(&mut tx).await?.incidents;
        let after = coverage.resume(cursor)?;
        let mut query = QueryBuilder::new(
            "SELECT sequence,category,events.* FROM incidents JOIN events ON events.id=event_id WHERE sequence > ",
        );
        query.push_bind(after);
        EventRow::restrict(&mut query, visible);
        if let Some(id) = application {
            query.push(" AND application_id=").push_bind(id.as_str());
        }
        if let Some(id) = environment {
            query.push(" AND environment_id=").push_bind(id.as_str());
        }
        if let Some(category) = category {
            query.push(" AND category=").push_bind(category.as_str());
        }
        query
            .push(" ORDER BY sequence LIMIT ")
            .push_bind(paging.fetch);
        let mut rows = query
            .build_query_as::<IncidentRow>()
            .fetch_all(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)?;
        let more = paging.truncate(&mut rows);
        let checkpoint = match rows.last() {
            Some(row) if more => row.sequence,
            _ => coverage.latest,
        };
        let items = rows
            .into_iter()
            .map(|row| {
                Ok(Incident {
                    category: decode_name(&row.category)?,
                    event: row.event.into_event()?,
                })
            })
            .collect::<Result<_, StoreError>>()?;
        Ok((items, coverage.cursor(checkpoint)))
    }

    /// Records an event of `kind` copying the operation's current context
    /// (environment, generation, attempt, error, phase, resource).
    /// For a failed operation it attaches a diagnostic, reusing the one already
    /// recorded for the same attempt and error code so repeated events share one
    /// occurrence ID.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn operation_event(
        tx: &mut SqliteConnection,
        id: &str,
        kind: EventKind,
        message: Option<&str>,
        now: i64,
    ) -> Result<(), StoreError> {
        let operation = Self::operation_on(tx, id).await?;
        let diagnostic = if let Some(code) = &operation.error_code {
            let attempt = i64::try_from(operation.attempt).map_err(StoreError::corrupt)?;
            let prior = sqlx::query_scalar!(
                "SELECT diagnostic_json
                FROM events
                WHERE operation_id=?1 AND attempt=?2 AND error_code=?3 AND diagnostic_json IS NOT NULL
                ORDER BY id DESC LIMIT 1",
                id,
                attempt,
                code,
            )
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?.flatten();
            Some(match prior {
                Some(json) => decode_json(&json)?,
                None => Diagnostic::from_recorded_code(
                    new_id("diagnostic"),
                    code,
                    message.unwrap_or("operation failed").to_owned(),
                ),
            })
        } else {
            None
        };
        if kind == EventKind::OperationFailed
            && operation.error_code.as_deref() == Some(DiagnosticCode::PreparationTimeout.as_str())
        {
            Self::close_actions_on(tx, Some(id), diagnostic.as_ref(), now).await?;
        }
        let kind = kind.as_str();
        let scope = diagnostic
            .as_ref()
            .map_or(EventScope::Application, |d| d.scope)
            .as_str();
        let diagnostic_id = diagnostic.as_ref().map(|d| d.id.as_str());
        let json = diagnostic
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(StoreError::corrupt)?;
        sqlx::query!(
            "INSERT INTO events(application_id,environment_id,operation_id,generation,attempt,kind,message,
            error_code,phase,resource,created_at_ms,scope,diagnostic_id,diagnostic_json)
            SELECT e.application_id,o.environment_id,o.id,o.generation,o.attempt,?1,?2,o.error_code,p.phase,
            p.resource,?3,?4,?5,?6
            FROM operations o JOIN operation_progress p ON p.operation_id=o.id
            LEFT JOIN environments e ON e.id=o.environment_id
            WHERE o.id=?7",
            kind,
            message,
            now,
            scope,
            diagnostic_id,
            json,
            id,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Records the steps operation `id` plans to run next, as a
    /// `plan_recorded` event its timeline replaces earlier plans of the same
    /// `coverage` with. Its phase is the coverage's, so the operation's
    /// phase shows it planning, and its resource is what blocks the plan, if
    /// anything does.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn record_plan(
        &self,
        id: &str,
        steps: Vec<StepKey>,
        coverage: PlanCoverage,
        blocked_by: Option<&str>,
    ) -> Result<(), StoreError> {
        let detail = serde_json::to_string(&EventDetail::Planned { steps, coverage })
            .map_err(StoreError::corrupt)?;
        let phase = coverage.phase().as_str();
        let now = now_ms();
        let event_kind = EventKind::PlanRecorded.as_str();
        self.write(sqlx::query!(
            "INSERT INTO events(application_id,environment_id,operation_id,generation,attempt,kind,
            phase,resource,created_at_ms,detail_json,actor_user_id,actor_credential_id,
            actor_operator_uid,actor_system)
            SELECT e.application_id,o.environment_id,o.id,o.generation,o.attempt,?6,?1,?2,
            ?3,?4,o.actor_user_id,o.actor_credential_id,o.actor_operator_uid,o.actor_system
            FROM operations o LEFT JOIN environments e ON e.id=o.environment_id
            WHERE o.id=?5",
            phase,
            blocked_by,
            now,
            detail,
            id,
            event_kind,
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Whether `operation`'s current attempt journaled staging its routes:
    /// its first pass always does, since the gateway may keep it waiting.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn routed(&self, operation: &Operation) -> Result<bool, StoreError> {
        let attempt = i64::try_from(operation.attempt).map_err(StoreError::corrupt)?;
        let event_kind = EventKind::ActionStarted.as_str();
        sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM events WHERE operation_id=?1 AND attempt=?2
            AND phase='routing' AND kind=?3) AS "routed!: bool""#,
            operation.id,
            attempt,
            event_kind,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(StoreError::database)
    }

    /// Reads legacy oldest-first event pages from every scope.
    /// # Errors
    /// Returns storage or pagination errors.
    #[cfg(any(test, feature = "testing"))]
    pub async fn events(
        &self,
        environment: Option<&EnvironmentId>,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<Event>, StoreError> {
        self.filtered_events(
            &EventFilter {
                environment_id: environment.map(ToString::to_string),
                ..EventFilter::default()
            },
            &Visibility::ALL,
            cursor,
            limit,
        )
        .await
    }

    /// Reads indexed, independently understandable history in either
    /// direction, limited to what `visible` allows.
    /// # Errors
    /// Returns storage, decoding or invalid selection errors.
    pub async fn filtered_events(
        &self,
        filter: &EventFilter,
        visible: &Visibility,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<Event>, StoreError> {
        let paging = Paging::new(limit)?;
        let cursor = cursor
            .map(Self::event_cursor)
            .transpose()?
            .unwrap_or(if filter.descending { i64::MAX } else { 0 });
        self.events_from(filter, visible, cursor, paging).await
    }

    /// A [`Self::filtered_events`] page of the events after the one with ID
    /// `cursor`, or before it when the filter is descending.
    pub(super) async fn events_from(
        &self,
        filter: &EventFilter,
        visible: &Visibility,
        cursor: i64,
        paging: Paging,
    ) -> Result<Page<Event>, StoreError> {
        let mut rows = EventRow::query(filter, visible, cursor, paging.fetch)?
            .build_query_as::<EventRow>()
            .fetch_all(&self.pool)
            .await
            .map_err(StoreError::database)?;
        let next_cursor = paging.next_cursor(&mut rows, |row| row.id);
        let items = rows
            .into_iter()
            .map(EventRow::into_event)
            .collect::<Result<_, StoreError>>()?;
        Ok(Page { items, next_cursor })
    }
    /// The kinds of the retained events `visible` allows, in name order, so
    /// history can be filtered by one.
    /// # Errors
    /// Returns storage errors.
    pub async fn event_kinds(&self, visible: &Visibility) -> Result<Vec<String>, StoreError> {
        let mut query = QueryBuilder::new("SELECT DISTINCT kind FROM events WHERE 1 = 1");
        EventRow::restrict(&mut query, visible);
        query.push(" ORDER BY kind");
        query
            .build_query_scalar::<String>()
            .fetch_all(&self.pool)
            .await
            .map_err(StoreError::database)
    }

    /// Reads the next oldest-first stream batch after `after` from one snapshot.
    /// The returned checkpoint covers every scanned event, including those the
    /// filter excluded, so a quiet filtered stream still advances past pruning.
    /// # Errors
    /// Returns expired history, storage, decoding or invalid selection errors.
    pub async fn stream_events(
        &self,
        filter: &EventFilter,
        visible: &Visibility,
        after: i64,
        limit: usize,
    ) -> Result<(Vec<Event>, i64), StoreError> {
        let cursor = (after > 0).then_some(HistoryCursor {
            position: after,
            generation: None,
        });
        let (items, next) = self.resume_events(filter, visible, cursor, limit).await?;
        Ok((items, next.position))
    }

    /// Reads the first retained page with `None` or resumes from an explicit
    /// checkpoint, including zero when the previous snapshot was empty.
    ///
    /// # Errors
    /// Returns expired history, storage, decoding or invalid selection errors.
    pub async fn resume_events(
        &self,
        filter: &EventFilter,
        visible: &Visibility,
        cursor: Option<HistoryCursor>,
        limit: usize,
    ) -> Result<(Vec<Event>, HistoryCursor), StoreError> {
        let paging = Paging::new(limit)?;
        let mut tx = self.snapshot().await?;
        let coverage = HistoryBounds::read(&mut tx).await?.events;
        let after = coverage.resume(cursor)?;
        let mut query = EventRow::query(filter, visible, after, paging.fetch)?;
        let mut rows = query
            .build_query_as::<EventRow>()
            .fetch_all(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)?;
        let more = paging.truncate(&mut rows);
        let checkpoint = match rows.last() {
            Some(row) if more => row.id,
            _ => coverage.latest,
        };
        let items = rows
            .into_iter()
            .map(EventRow::into_event)
            .collect::<Result<_, StoreError>>()?;
        Ok((items, coverage.cursor(checkpoint)))
    }
    /// Parses an event page cursor into the last event ID already returned.
    ///
    /// ```text
    /// "v1:42" -> 42
    /// "42" | "v1:-1" -> InvalidInput
    /// ```
    ///
    /// # Errors
    /// Returns [`StoreError::InvalidInput`] unless the cursor is `v1:` followed
    /// by a non-negative event ID.
    pub fn event_cursor(cursor: &str) -> Result<i64, StoreError> {
        Paging::cursor(Some(cursor))?
            .and_then(|id| id.parse::<i64>().ok())
            .filter(|id| *id >= 0)
            .ok_or(StoreError::InvalidInput)
    }
    /// Finds an exact event identity.
    /// # Errors
    /// Returns a storage error or not found.
    pub async fn event(&self, id: i64) -> Result<Event, StoreError> {
        if id <= 0 {
            return Err(StoreError::NotFound);
        }
        self.events_from(
            &EventFilter::default(),
            &Visibility::ALL,
            id - 1,
            Paging::new(1)?,
        )
        .await?
        .items
        .into_iter()
        .next()
        .filter(|e| e.id == id)
        .ok_or(StoreError::NotFound)
    }
    /// Resolves an occurrence ID to its original contextual event.
    /// # Errors
    /// Returns a storage error or not found.
    pub async fn diagnostic(&self, id: &str) -> Result<Event, StoreError> {
        let row = sqlx::query!(
            "SELECT id AS \"id!\" FROM events WHERE diagnostic_id=?1 ORDER BY id LIMIT 1",
            id,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?
        .ok_or(StoreError::NotFound)?;
        self.event(row.id).await
    }
    /// Records an unexpected failure independently of any operation, caused
    /// by `actor`'s request if any.
    /// # Errors
    /// Returns the underlying journal failure; callers must retain structured fallback logs.
    pub async fn record_diagnostic(
        &self,
        diagnostic: &Diagnostic,
        request_id: Option<&str>,
        environment: Option<&EnvironmentId>,
        actor: crate::Attribution<'_>,
    ) -> Result<(), StoreError> {
        let mut diagnostic = diagnostic.clone();
        if environment.is_none() {
            diagnostic.scope = EventScope::Daemon;
        }
        let scope = diagnostic.scope.as_str();
        let id = environment.map(EnvironmentId::as_str);
        let json = serde_json::to_string(&diagnostic).map_err(StoreError::corrupt)?;
        let now = now_ms();
        let operator = actor.operator_uid();
        let event_kind = EventKind::Diagnostic.as_str();
        self.write(sqlx::query!(
            "INSERT INTO events(scope,application_id,environment_id,kind,message,error_code,diagnostic_id,
            diagnostic_json,request_id,created_at_ms,actor_user_id,actor_credential_id,actor_operator_uid)
            SELECT ?1,(SELECT application_id FROM environments WHERE id=?2),?2,?12,?3,?4,?5,?6,?7,?8,?9,?10,?11
            WHERE ?1='daemon' OR EXISTS(SELECT 1
            FROM environments
            WHERE id=?2)",
            scope,
            id,
            diagnostic.summary,
            diagnostic.code,
            diagnostic.id,
            json,
            request_id,
            now,
            actor.user_id,
            actor.credential_id,
            operator,
            event_kind,
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Records an informational `kind` event about environment `id`, in its
    /// application's history, outside any operation.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn environment_event_on(
        tx: &mut SqliteConnection,
        id: &str,
        kind: EventKind,
        message: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        let kind = kind.as_str();
        sqlx::query!(
            "INSERT INTO events(application_id,environment_id,kind,message,created_at_ms) VALUES((SELECT application_id FROM environments WHERE id=?1),?1,?2,?3,?4)",
            id,
            kind,
            message,
            now
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Records an informational environment event outside any operation,
    /// caused by `actor`. The event stays in `application`'s history even if
    /// the environment has been deleted meanwhile, and is skipped once the
    /// application itself is gone, since its history has been removed.
    /// # Errors
    /// Returns storage errors.
    pub async fn record_environment_event(
        &self,
        actor: crate::Attribution<'_>,
        application: &ApplicationId,
        environment: &EnvironmentId,
        kind: EventKind,
        message: &str,
        resource: &str,
    ) -> Result<(), StoreError> {
        let (application, environment) = (application.as_str(), environment.as_str());
        let kind = kind.as_str();
        let now = now_ms();
        let operator = actor.operator_uid();
        self.write(sqlx::query!(
            "INSERT INTO events(application_id,environment_id,kind,message,resource,created_at_ms,
            actor_user_id,actor_credential_id,actor_operator_uid)
            SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9 WHERE EXISTS(SELECT 1 FROM applications WHERE id=?1)",
            application,
            environment,
            kind,
            message,
            resource,
            now,
            actor.user_id,
            actor.credential_id,
            operator,
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Records a daemon-scoped `daemon_started` event whose resource is
    /// `version`, noting the previously started version when it differs.
    /// Delivered as a `daemon_started` notification.
    /// # Errors
    /// Returns storage errors.
    pub async fn record_daemon_started(&self, version: &str) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        let kind = EventKind::DaemonStarted.as_str();
        let previous = sqlx::query_scalar!(
            "SELECT resource FROM events WHERE kind=?1 ORDER BY id DESC LIMIT 1",
            kind,
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .flatten();
        let message = match previous {
            Some(previous) if previous != version => {
                format!("piqueld {version} started (previously {previous})")
            }
            _ => format!("piqueld {version} started"),
        };
        Self::daemon_event_on(&mut tx, kind, &message, version).await?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// Records a daemon-scoped `daemon_rolled_back` event, `message`, whose
    /// resource is the backup restored. Delivered as a `daemon_rolled_back`
    /// notification.
    /// # Errors
    /// Returns storage errors.
    pub async fn record_daemon_rolled_back(
        &self,
        backup: &str,
        message: &str,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        let kind = EventKind::DaemonRolledBack.as_str();
        Self::daemon_event_on(&mut tx, kind, message, backup).await?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// Records a daemon-scoped event of `kind`, `message`, about `resource`.
    async fn daemon_event_on(
        tx: &mut SqliteConnection,
        kind: &str,
        message: &str,
        resource: &str,
    ) -> Result<(), StoreError> {
        let now = now_ms();
        sqlx::query!(
            "INSERT INTO events(scope,kind,message,resource,created_at_ms)
            VALUES('daemon',?4,?1,?2,?3)",
            message,
            resource,
            now,
            kind,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Records a daemon-scoped `kind` event, `message`, about `resource`,
    /// such as the version an `update_available` event names, unless one was
    /// already recorded for it; it notifies `kind`'s category. Returns
    /// whether it recorded one. Once retention removes that event, the same
    /// resource records again, such as a build still newest, as a reminder,
    /// unless it `happened_at_ms` before what retention removed.
    /// # Errors
    /// Returns storage errors.
    pub async fn record_daemon_event_once(
        &self,
        kind: EventKind,
        resource: &str,
        message: &str,
        happened_at_ms: Option<i64>,
    ) -> Result<bool, StoreError> {
        let mut tx = self.begin_immediate().await?;
        let kind = kind.as_str();
        let skip = sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM events WHERE kind=?1 AND resource=?2)
            OR COALESCE(?3<=(SELECT pruned_through_ms FROM history_coverage WHERE singleton=1),0)
            AS "skip!: bool""#,
            kind,
            resource,
            happened_at_ms,
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if skip {
            return Ok(false);
        }
        Self::daemon_event_on(&mut tx, kind, message, resource).await?;
        tx.commit().await.map_err(StoreError::database)?;
        Ok(true)
    }

    /// Logs a control-plane failure and records it in the journal, falling back
    /// to the daemon log alone when the journal write fails.
    pub async fn report_diagnostic(
        &self,
        diagnostic: &Diagnostic,
        environment: Option<&EnvironmentId>,
    ) {
        tracing::error!(diagnostic_id=%diagnostic.id, code=%diagnostic.code, summary=%diagnostic.summary, "control-plane failure");
        let daemon = crate::Attribution::default();
        if let Err(error) = self
            .record_diagnostic(diagnostic, None, environment, daemon)
            .await
        {
            tracing::error!(
                diagnostic_id = %diagnostic.id,
                error = %error.chain_line(),
                "diagnostic journal unavailable; occurrence retained in daemon logs"
            );
        }
    }

    /// Prunes application-scoped events. Daemon history has a separate policy.
    /// # Errors
    /// Returns storage errors.
    pub async fn prune_events(&self, cutoff_ms: i64) -> Result<u64, StoreError> {
        self.prune_scope(cutoff_ms, EventScope::Application).await
    }
    /// Prunes daemon-scoped events past the configured retention; zero days
    /// disables pruning.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn prune_daemon_events(&self) -> Result<(), StoreError> {
        let days = self.settings().retention.daemon_event_days;
        if days > 0 {
            let cutoff = days_ago_ms(days);
            self.prune_scope(cutoff, EventScope::Daemon).await?;
        }
        Ok(())
    }
    /// Deletes events in `scope` older than `cutoff`, except those still needed
    /// by open notification conditions, pending deliveries or recoveries, and
    /// active actions. Advances `history_coverage` so streams resuming before the
    /// pruned point get `HistoryExpired`. Returns the number of deleted events.
    async fn prune_scope(&self, cutoff: i64, scope: EventScope) -> Result<u64, StoreError> {
        let mut tx = self.begin_immediate().await?;
        let scope = scope.as_str();
        let removed = sqlx::query!(
            "DELETE
            FROM events
            WHERE scope=?1 AND created_at_ms<?2 AND NOT EXISTS(SELECT 1
            FROM notification_conditions c
            WHERE c.event_id=events.id) AND NOT EXISTS(SELECT 1
            FROM notification_deliveries d
            WHERE d.event_id=events.id AND d.state='pending') AND NOT EXISTS(SELECT 1
            FROM notification_deliveries failure JOIN notification_recovery_sources s ON s.failure_id=failure.id JOIN notification_deliveries recovery ON recovery.id=s.recovery_id
            WHERE failure.event_id=events.id AND recovery.state='pending') AND NOT EXISTS(SELECT 1
            FROM active_actions a
            WHERE a.id=events.action_id)
            RETURNING id,created_at_ms",
            scope,
            cutoff,
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if let Some(last_id) = removed.iter().map(|r| r.id).max() {
            let last_time = removed
                .iter()
                .map(|r| r.created_at_ms)
                .max()
                .ok_or(StoreError::Corrupt)?;
            sqlx::query!(
                "UPDATE history_coverage
                SET prune_generation=prune_generation+1,pruned_through_ms=MAX(COALESCE(pruned_through_ms,0),?1),pruned_through_id=MAX(pruned_through_id,?2)
                WHERE singleton=1",
                last_time,
                last_id,
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        }
        let count = u64::try_from(removed.len()).map_err(StoreError::corrupt)?;
        tx.commit().await.map_err(StoreError::database)?;
        Ok(count)
    }
}

/// Raw `events` row, decoded into an `Event` by `into_event`.
#[derive(sqlx::FromRow)]
struct EventRow {
    /// Event ID.
    id: i64,
    /// ID of the owning application.
    application_id: Option<String>,
    /// ID of the owning environment.
    environment_id: Option<String>,
    /// ID of the operation it belongs to.
    operation_id: Option<String>,
    /// Application generation it belongs to.
    generation: Option<i64>,
    /// Operation attempt it belongs to.
    attempt: Option<i64>,
    /// Event kind, as stored text.
    kind: String,
    /// Event message.
    message: Option<String>,
    /// Diagnostic code, for failures.
    error_code: Option<String>,
    /// Phase it belongs to, as stored text.
    phase: Option<String>,
    /// Resource it concerns.
    resource: Option<String>,
    /// When it happened, in Unix milliseconds.
    created_at_ms: i64,
    /// Retention scope, as stored text.
    scope: String,
    /// ID of the journal action, for action events.
    action_id: Option<String>,
    /// Retry number, for retries.
    retry: Option<i64>,
    /// Delay before the retry, in milliseconds.
    retry_delay_ms: Option<i64>,
    /// How long it took, in milliseconds.
    duration_ms: Option<i64>,
    /// ID of the request that caused it.
    request_id: Option<String>,
    /// Diagnostic, in JSON.
    diagnostic_json: Option<String>,
    /// Event detail, in JSON.
    detail_json: Option<String>,
    /// Account that caused it.
    actor_user_id: Option<String>,
    /// Credential that caused it.
    actor_credential_id: Option<String>,
    /// Host operator UID that caused it.
    actor_operator_uid: Option<i64>,
    /// Daemon component that caused it.
    actor_system: Option<String>,
}

impl EventRow {
    /// Who caused the event, from its actor columns, of which at most one
    /// kind is set: an account (with its credential), the host operator
    /// (with its browser session), or a system actor. A credential alone,
    /// or several kinds, is corruption.
    fn actor(
        user_id: Option<String>,
        credential_id: Option<String>,
        operator_uid: Option<i64>,
        system: Option<String>,
    ) -> Result<Option<EventActor>, StoreError> {
        Ok(match (user_id, operator_uid, system) {
            (None, None, None) if credential_id.is_none() => None,
            (Some(user_id), None, None) => Some(EventActor::Account {
                user_id,
                credential_id,
            }),
            (None, Some(uid), None) => Some(EventActor::Operator {
                operator: Store::host_operator(uid)?,
                session_id: credential_id,
            }),
            (None, None, Some(system)) if credential_id.is_none() => Some(EventActor::System {
                actor: SystemActor::parse(&system).ok_or(StoreError::Corrupt)?,
            }),
            _ => return Err(StoreError::Corrupt),
        })
    }

    /// Builds a keyset-paginated event query after (or, descending, before)
    /// `cursor`, fetching `fetch` rows that `visible` allows. Rejects inverted
    /// time ranges and malformed application or environment IDs.
    /// Optional predicates are assembled from fixed column names; every value is bound.
    /// Direct ordering lets `SQLite` stop after one page instead of sorting retained history.
    fn query<'a>(
        filter: &'a EventFilter,
        visible: &Visibility,
        cursor: i64,
        fetch: i64,
    ) -> Result<QueryBuilder<'a, Sqlite>, StoreError> {
        let attempt = Store::validate_event_filter(filter)?;
        let mut query = QueryBuilder::new(
            "SELECT id, application_id, environment_id, operation_id, generation, attempt, kind, message, error_code, \
             phase, resource, created_at_ms, scope, action_id, retry, retry_delay_ms, duration_ms, \
             request_id, diagnostic_json, detail_json, actor_user_id, actor_credential_id, actor_operator_uid, \
             actor_system FROM events WHERE id",
        );
        query
            .push(if filter.descending { " < " } else { " > " })
            .push_bind(cursor);
        for (column, value) in [
            ("application_id", filter.application_id.as_deref()),
            ("environment_id", filter.environment_id.as_deref()),
            ("operation_id", filter.operation_id.as_deref()),
            ("action_id", filter.action_id.as_deref()),
            ("kind", filter.kind.as_deref()),
            ("error_code", filter.error_code.as_deref()),
            ("scope", filter.scope.map(EventScope::as_str)),
        ] {
            if let Some(value) = value {
                query
                    .push(" AND ")
                    .push(column)
                    .push(" = ")
                    .push_bind(value);
            }
        }
        if let Some(attempt) = attempt {
            query.push(" AND attempt = ").push_bind(attempt);
        }
        if let Some(since) = filter.since_ms {
            query.push(" AND created_at_ms >= ").push_bind(since);
        }
        if let Some(until) = filter.until_ms {
            query.push(" AND created_at_ms <= ").push_bind(until);
        }
        if filter.errors_only {
            query.push(" AND error_code IS NOT NULL");
        }
        Self::restrict(&mut query, visible);
        query
            .push(if filter.descending {
                " ORDER BY id DESC LIMIT "
            } else {
                " ORDER BY id ASC LIMIT "
            })
            .push_bind(fetch);
        Ok(query)
    }

    /// Appends the `WHERE` conditions limiting `query` to the events
    /// `visible` allows.
    fn restrict(query: &mut QueryBuilder<'_, Sqlite>, visible: &Visibility) {
        if let Some(applications) = scope_json(&visible.applications) {
            query
                .push(" AND ((scope = 'application' AND application_id IN (SELECT value FROM json_each(")
                .push_bind(applications)
                .push(")))")
                .push(if visible.daemon {
                    " OR scope = 'daemon')"
                } else {
                    ")"
                });
        } else if !visible.daemon {
            query.push(" AND scope = 'application'");
        }
    }

    /// Converts raw columns into an `Event`, reporting out-of-range values or
    /// unknown scopes as corruption.
    fn into_event(self) -> Result<Event, StoreError> {
        let count = |stored: Option<i64>| {
            stored
                .map(u64::try_from)
                .transpose()
                .map_err(StoreError::corrupt)
        };
        Ok(Event {
            id: self.id,
            application_id: self
                .application_id
                .map(ApplicationId::parse)
                .transpose()
                .map_err(StoreError::corrupt)?,
            environment_id: self
                .environment_id
                .map(EnvironmentId::parse)
                .transpose()
                .map_err(StoreError::corrupt)?,
            operation_id: self.operation_id,
            generation: count(self.generation)?,
            attempt: count(self.attempt)?,
            kind: self.kind,
            message: self.message,
            error_code: self.error_code,
            phase: self.phase.as_deref().map(decode_name).transpose()?,
            resource: self.resource,
            created_at_ms: self.created_at_ms,
            scope: decode_name(&self.scope)?,
            action_id: self.action_id,
            retry: count(self.retry)?,
            retry_delay_ms: count(self.retry_delay_ms)?,
            duration_ms: count(self.duration_ms)?,
            request_id: self.request_id,
            actor: Self::actor(
                self.actor_user_id,
                self.actor_credential_id,
                self.actor_operator_uid,
                self.actor_system,
            )?,
            diagnostic: decode_optional_json(self.diagnostic_json.as_deref())?,
            detail: decode_optional_json(self.detail_json.as_deref())?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use piqueld_core::manifest::ApplicationTemplate;
    use sqlx::{Execute, Row};

    #[tokio::test]
    async fn environment_events_keep_their_application_until_it_is_deleted() {
        let (_temp, store) = Store::temporary().await;
        let app = crate::testing::prebuilt("app-event-test");
        store
            .save_application(&ApplicationTemplate::from(&app), None, None)
            .await
            .expect("the store can save application");
        let deleted = EnvironmentId::parse("env-deleted").expect("the environment id is valid");
        let gone = ApplicationId::parse("app-deleted").expect("the application id is valid");
        for application in [app.id(), &gone] {
            store
                .record_environment_event(
                    crate::Attribution::default(),
                    application,
                    &deleted,
                    EventKind::CommandFinished,
                    "done",
                    "web",
                )
                .await
                .expect("the store can record environment event");
        }
        let history = store
            .filtered_events(
                &EventFilter {
                    environment_id: Some(deleted.to_string()),
                    ..EventFilter::default()
                },
                &Visibility::ALL,
                None,
                10,
            )
            .await
            .expect("the store can filtered events")
            .items;
        assert_eq!(
            history
                .iter()
                .map(|event| event.application_id.as_ref())
                .collect::<Vec<_>>(),
            [Some(app.id())]
        );
    }

    #[tokio::test]
    async fn history_pages_use_indexes_without_sorting_retained_events() {
        let (_temp, store) = Store::temporary().await;
        for descending in [false, true] {
            for (filter, index) in [
                (EventFilter::default(), "INTEGER PRIMARY KEY"),
                (
                    EventFilter {
                        application_id: Some("app-query".into()),
                        ..Default::default()
                    },
                    "event_application",
                ),
                (
                    EventFilter {
                        environment_id: Some("app-query".into()),
                        ..Default::default()
                    },
                    "event_environment",
                ),
                (
                    EventFilter {
                        operation_id: Some("op-query".into()),
                        ..Default::default()
                    },
                    "event_operation",
                ),
                (
                    EventFilter {
                        action_id: Some("action-query".into()),
                        ..Default::default()
                    },
                    "event_action",
                ),
            ] {
                let filter = EventFilter {
                    descending,
                    ..filter
                };
                let mut query = EventRow::query(
                    &filter,
                    &Visibility::ALL,
                    if descending { i64::MAX } else { 0 },
                    51,
                )
                .expect("the query builds");
                let mut query = query.build();
                let explain = format!("EXPLAIN QUERY PLAN {}", query.sql());
                let args = query
                    .take_arguments()
                    .expect("the query has arguments")
                    .expect("the value is present");
                let rows = sqlx::query_with(&explain, args)
                    .fetch_all(&store.pool)
                    .await
                    .expect("the rows load");
                let plan = rows
                    .iter()
                    .map(|row| row.get::<String, _>("detail"))
                    .collect::<Vec<_>>()
                    .join("\n");
                assert!(plan.contains(index), "{plan}");
                assert!(!plan.contains("TEMP B-TREE"), "{plan}");
            }
        }
    }

    /// The schema can't name an `EventKind`, so each kind its indexes,
    /// triggers and views spell out (`security_denial_bursts`, the
    /// `operation_progress` view) must parse as one: a kind it misspells, or
    /// that a variant stops writing, would leave it matching nothing.
    #[tokio::test]
    async fn kinds_the_schema_spells_out_are_event_kinds() {
        let (_temp, store) = Store::temporary().await;
        let objects: Vec<(String, String)> =
            sqlx::query_as("SELECT tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL")
                .fetch_all(&store.pool)
                .await
                .expect("the rows load");
        let mut kinds = Vec::new();
        for (table, sql) in &objects {
            kinds.extend(event_kinds_in(table, sql));
        }
        assert!(!kinds.is_empty(), "the schema spells out event kinds");
        for kind in kinds {
            assert!(EventKind::parse(&kind).is_some(), "{kind}");
        }
    }

    /// The kinds `sql`, a schema object on `table`, compares an events row's
    /// `kind` with: `kind = '…'` or `kind IN ('…', …)`, on `events` itself or
    /// an alias of it, such as `failed.kind` after `FROM events failed`.
    fn event_kinds_in(table: &str, sql: &str) -> Vec<String> {
        let tokens = sql_tokens(sql);
        let token = |index: usize| tokens.get(index).map_or("", String::as_str);
        let mut rows = vec![if table == "events" { "" } else { "events" }.to_owned()];
        for (index, name) in tokens.iter().enumerate() {
            let alias = token(index + 1);
            let keyword = ["as", "where", "on", "set", "join", "left", "order", "limit"];
            if name.eq_ignore_ascii_case("events")
                && alias.starts_with(|c: char| c.is_ascii_alphabetic())
                && !keyword.iter().any(|word| alias.eq_ignore_ascii_case(word))
            {
                rows.push(alias.to_owned());
            }
        }
        let mut kinds = Vec::new();
        for index in 0..tokens.len() {
            let qualifier = if index >= 2 && token(index - 1) == "." {
                token(index - 2)
            } else {
                ""
            };
            if token(index) != "kind" || !rows.iter().any(|row| row == qualifier) {
                continue;
            }
            let literals = match token(index + 1).to_ascii_lowercase().as_str() {
                "=" => index + 2..index + 3,
                "in" => {
                    index + 3
                        ..(index + 3..tokens.len())
                            .find(|&i| token(i) == ")")
                            .unwrap_or(index + 3)
                }
                _ => continue,
            };
            kinds.extend(
                tokens[literals]
                    .iter()
                    .filter_map(|literal| literal.strip_prefix('\''))
                    .map(|literal| literal.trim_end_matches('\'').to_owned()),
            );
        }
        kinds
    }

    /// `sql` split into identifiers, quoted strings (quotes kept) and single
    /// punctuation characters.
    fn sql_tokens(sql: &str) -> Vec<String> {
        let mut tokens = Vec::new();
        let mut chars = sql.chars().peekable();
        while let Some(first) = chars.next() {
            if first.is_whitespace() {
                continue;
            }
            let mut token = first.to_string();
            if first == '\'' {
                for next in chars.by_ref() {
                    token.push(next);
                    if next == '\'' {
                        break;
                    }
                }
            } else if first.is_ascii_alphanumeric() || first == '_' {
                while let Some(&next) = chars.peek() {
                    if !(next.is_ascii_alphanumeric() || next == '_') {
                        break;
                    }
                    token.push(next);
                    chars.next();
                }
            }
            tokens.push(token);
        }
        tokens
    }
}
