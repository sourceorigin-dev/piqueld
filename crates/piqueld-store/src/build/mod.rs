//! Build records outlive their output, until deployment history prunes their
//! operation; output is chunked and bounded.
use super::auth::access::scope_json;
use super::{
    Paging, Store, StoreError, days_ago_ms, decode_json, decode_name, decode_optional_json, now_ms,
};
use piqueld_core::access::Scope;
use piqueld_core::{
    ApplicationId, BuildInputs, BuiltImage, EnvironmentId, ErrorChain as _, GitCommit,
    api::{BuildLogChunk, BuildLogPage, BuildProvenance, BuildRecord, BuildState, LogStream, Page},
    build_machine::BuilderEndpoint,
    manifest::ValidatedSource as Source,
    observability::DiagnosticCode,
};
use sqlx::{QueryBuilder, Sqlite, SqliteConnection};

/// A succeeded build whose image another build may reuse; see
/// [`Store::reusable_builds`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReusableBuild {
    /// The build that produced the image.
    pub id: i64,
    /// The image it produced.
    pub image: BuiltImage,
}

/// How a build ended: its terminal state, and the image of a succeeded one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildOutcome {
    /// The terminal state.
    pub state: BuildState,
    /// The image the build produced or reused.
    pub image: Option<String>,
    /// The earlier build whose image it reused instead of building.
    pub reused_build: Option<i64>,
    /// How it built the image, when it built one.
    pub provenance: Option<BuildProvenance>,
}
impl BuildOutcome {
    /// A build that ended in `state` without an image.
    #[must_use]
    pub const fn without_image(state: BuildState) -> Self {
        Self {
            state,
            image: None,
            reused_build: None,
            provenance: None,
        }
    }
}

/// Whether a build's log took output offered to [`Store::append_build_log`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LogAppend {
    /// The output was stored.
    Accepted,
    /// The log accepts no more output: it reached its byte cap, is marked
    /// truncated or expired, or the build finished. Output past the cap was
    /// dropped.
    Closed,
}

/// The end of a build's output, written as the build finishes (see
/// [`Store::finish_build`]): output held back until then, and whether any of
/// its output was dropped.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LogEnding {
    /// Output to append, oldest first.
    pub output: Vec<(LogStream, Vec<u8>)>,
    /// Whether to mark the log truncated.
    pub truncated: bool,
}

/// `builds` row read by the build listing.
#[derive(sqlx::FromRow)]
struct BuildRow {
    /// Build ID.
    id: i64,
    /// ID of the owning environment.
    environment_id: String,
    /// ID of the operation it belongs to.
    operation_id: String,
    /// Service the build is for.
    service: String,
    /// Job the build runs, when it builds a job.
    job: Option<String>,
    /// Build source, in JSON.
    source_json: String,
    /// Build state, as stored text.
    state: String,
    /// When it started, in Unix milliseconds.
    started_at_ms: i64,
    /// When it finished, in Unix milliseconds; `NULL` while running.
    finished_at_ms: Option<i64>,
    /// Resolved Git commit, once checked out.
    commit_hash: Option<String>,
    /// Image the build produced or ran.
    image_id: Option<String>,
    /// Build whose image this build reused.
    reused_build_id: Option<i64>,
    /// Platform the image was built for, when the build built one.
    platform: Option<String>,
    /// The build machine's `BuildKit` endpoint, when one built the image.
    builder: Option<String>,
    /// Base images the build resolved, as a JSON array of repository digests.
    base_images_json: Option<String>,
    /// Exit code of a job run.
    exit_code: Option<i64>,
    /// Output bytes retained.
    log_bytes: i64,
    /// Nonzero when output exceeded the cap.
    log_truncated: i64,
    /// Nonzero when retention removed the output.
    log_expired: i64,
}

/// `build_log_chunks` row shared by the stream-filtered and unfiltered page queries.
struct BuildLogRow {
    /// Byte offset of the chunk in the log.
    offset: i64,
    /// Chunk bytes.
    data: Vec<u8>,
    /// Output stream, as stored text.
    stream: String,
    /// When the chunk was written, in Unix milliseconds.
    timestamp_ms: i64,
}

impl BuildRow {
    /// Converts raw columns into a build record, reporting unknown states as
    /// corruption.
    fn decode(self) -> Result<BuildRecord, StoreError> {
        let built_on = self
            .image_id
            .as_deref()
            .filter(|_| self.job.is_none() && self.reused_build_id.is_none())
            .and_then(|image| BuiltImage::parse(image).ok())
            .as_ref()
            .map(piqueld_core::api::BuiltOn::of);
        let provenance = self
            .platform
            .map(|platform| {
                Ok::<_, StoreError>(BuildProvenance {
                    platform,
                    builder: self
                        .builder
                        .map(BuilderEndpoint::try_from)
                        .transpose()
                        .map_err(StoreError::corrupt)?,
                    base_images: decode_optional_json(self.base_images_json.as_deref())?
                        .unwrap_or_default(),
                })
            })
            .transpose()?;
        Ok(BuildRecord {
            id: self.id,
            environment_id: EnvironmentId::parse(self.environment_id)
                .map_err(StoreError::corrupt)?,
            operation_id: self.operation_id,
            service: self.service,
            job: self.job,
            source: decode_json(&self.source_json)?,
            state: decode_name(&self.state)?,
            started_at_ms: self.started_at_ms,
            finished_at_ms: self.finished_at_ms,
            commit: self.commit_hash,
            built_on,
            provenance,
            image_id: self.image_id,
            reused_build: self.reused_build_id,
            exit_code: self.exit_code,
            log_bytes: self.log_bytes,
            log_truncated: self.log_truncated != 0,
            log_expired: self.log_expired != 0,
        })
    }
}

impl Store {
    /// The most output bytes a build starting now keeps,
    /// `build_history.log_max_bytes`. A build keeps the cap it started with.
    #[must_use]
    pub fn build_log_max_bytes(&self) -> u32 {
        self.settings().build_history.log_max_bytes
    }
    /// Records a new running build attempt for one service of an operation, or
    /// a job run when `job` names the job, and returns its row ID. Records
    /// that ID on the journaled action in the same transaction.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn start_build(
        &self,
        environment: &EnvironmentId,
        operation: &str,
        service: &str,
        source: &Source,
        job: Option<&str>,
        action: Option<&super::JournalAction>,
    ) -> Result<i64, StoreError> {
        let source = serde_json::to_string(source).map_err(StoreError::invalid_input)?;
        let id = environment.as_str();
        let now = now_ms();
        let mut tx = self.begin_immediate().await?;
        let build_id = sqlx::query!(
            "INSERT INTO builds(environment_id,operation_id,service,job,source_json,state,started_at_ms)
             VALUES(?1,?2,?3,?4,?5,'running',?6)",
            id, operation, service, job, source, now
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .last_insert_rowid();
        if let Some(action) = action {
            Self::action_progress_on(
                &mut tx,
                action,
                &piqueld_core::EventDetail::Build { build_id },
            )
            .await?;
        }
        tx.commit().await.map_err(StoreError::database)?;
        Ok(build_id)
    }
    /// Appends build output, splitting it into chunks of at most 4096 bytes.
    /// Output past `cap`, the build's byte cap, is dropped and the build is
    /// marked truncated; nothing more is accepted after truncation, expiry, or completion.
    /// Cut points never split a UTF-8 sequence, so multibyte text survives paging.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn append_build_log(
        &self,
        id: i64,
        bytes: &[u8],
        stream: LogStream,
        cap: u32,
    ) -> Result<LogAppend, StoreError> {
        let mut tx = self.begin_immediate().await?;
        let appended = self
            .append_build_log_on(&mut tx, id, bytes, stream, cap)
            .await?;
        tx.commit().await.map_err(StoreError::database)?;
        Ok(appended)
    }
    /// [`Self::append_build_log`] in `tx`.
    async fn append_build_log_on(
        &self,
        tx: &mut SqliteConnection,
        id: i64,
        bytes: &[u8],
        stream: LogStream,
        cap: u32,
    ) -> Result<LogAppend, StoreError> {
        let stream = stream.as_str();
        let timestamp = now_ms();
        let row = sqlx::query!(
            "SELECT log_bytes,log_expired,log_truncated,state FROM builds WHERE id=?1",
            id
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .ok_or(StoreError::NotFound)?;
        if row.log_expired != 0
            || row.log_truncated != 0
            || row.state != BuildState::Running.as_str()
        {
            return Ok(LogAppend::Closed);
        }
        let remaining = i64::from(cap).saturating_sub(row.log_bytes).max(0);
        let mut count = bytes
            .len()
            .min(usize::try_from(remaining).map_err(StoreError::invalid_input)?);
        if count < bytes.len() {
            count = BuildLogChunk::complete_prefix(&bytes[..count]);
        }
        let mut offset = row.log_bytes;
        let mut remaining = &bytes[..count];
        while !remaining.is_empty() {
            let mut end = remaining.len().min(4096);
            if end < remaining.len() {
                end = BuildLogChunk::complete_prefix(&remaining[..end]);
            }
            let chunk = &remaining[..end];
            sqlx::query!(
                "INSERT INTO build_log_chunks(build_id,offset,data,stream,timestamp_ms) VALUES(?1,?2,?3,?4,?5)",
                id,
                offset,
                chunk,
                stream,
                timestamp
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
            offset += i64::try_from(chunk.len()).map_err(StoreError::invalid_input)?;
            remaining = &remaining[end..];
        }
        let truncated = count < bytes.len();
        sqlx::query!(
            "UPDATE builds SET log_bytes=?1,log_truncated=log_truncated OR ?2 WHERE id=?3",
            offset,
            truncated,
            id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        Ok(if truncated {
            LogAppend::Closed
        } else {
            LogAppend::Accepted
        })
    }
    /// Records the repository commit a build checked out.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn build_commit(&self, id: i64, commit: &str) -> Result<(), StoreError> {
        self.write(sqlx::query!(
            "UPDATE builds SET commit_hash=?1 WHERE id=?2",
            commit,
            id
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }
    /// Records the exit code of a finished job run.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn build_exit_code(&self, id: i64, code: i64) -> Result<(), StoreError> {
        self.write(sqlx::query!(
            "UPDATE builds SET exit_code=?1 WHERE id=?2",
            code,
            id
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }
    /// Marks a running build finished with `outcome`: its terminal state,
    /// its image, how it built it, and the build it reused that image from,
    /// if any. In the same transaction, appends `ending`'s output and marks
    /// the log truncated if `ending` says so, so a build never finishes
    /// without the end of its output, within `cap`, the build's byte cap.
    /// Already finished builds are left unchanged; `Running` is invalid
    /// input.
    ///
    /// # Errors
    /// Returns a storage error; then nothing is written.
    pub async fn finish_build(
        &self,
        id: i64,
        outcome: &BuildOutcome,
        ending: &LogEnding,
        cap: u32,
    ) -> Result<(), StoreError> {
        if outcome.state == BuildState::Running {
            return Err(StoreError::InvalidInput);
        }
        let mut tx = self.begin_immediate().await?;
        for (stream, bytes) in &ending.output {
            if self
                .append_build_log_on(&mut tx, id, bytes, *stream, cap)
                .await?
                == LogAppend::Closed
            {
                break;
            }
        }
        let state = outcome.state.as_str();
        let now = now_ms();
        let provenance = outcome.provenance.as_ref();
        let platform = provenance.map(|provenance| provenance.platform.as_str());
        let builder = provenance
            .and_then(|provenance| provenance.builder.as_ref())
            .map(ToString::to_string);
        let base_images = provenance
            .map(|provenance| serde_json::to_string(&provenance.base_images))
            .transpose()
            .map_err(StoreError::invalid_input)?;
        sqlx::query!(
            "UPDATE builds SET state=?1,finished_at_ms=?2,image_id=?3,reused_build_id=?4,log_truncated=log_truncated OR ?5,platform=?6,builder=?7,base_images_json=?8 WHERE id=?9 AND state='running'",
            state,
            now,
            outcome.image,
            outcome.reused_build,
            ending.truncated,
            platform,
            builder,
            base_images,
            id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)
    }
    /// The succeeded builds of `environment`'s application whose image a
    /// build of `source` at `commit` may reuse, newest first: those that
    /// checked out the same commit with the same [`BuildInputs`], whichever
    /// branch or environment they built for. A build that itself reused an
    /// image is reported as the build that produced it.
    ///
    /// Callers check that the image is still present. A build whose record
    /// no longer decodes is skipped with a warning: reuse only saves a build.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn reusable_builds(
        &self,
        environment: &EnvironmentId,
        source: &Source,
        commit: &GitCommit,
    ) -> Result<Vec<ReusableBuild>, StoreError> {
        let inputs = BuildInputs::new(source, Some(commit));
        let (commit_hash, environment) = (commit.as_str(), environment.as_str());
        Ok(sqlx::query!(
            r#"SELECT id AS "id!",source_json,image_id AS "image_id!",reused_build_id FROM builds
               WHERE commit_hash=?1 AND state='succeeded' AND job IS NULL AND image_id IS NOT NULL
               AND environment_id IN (SELECT id FROM environments WHERE application_id=
                   (SELECT application_id FROM environments WHERE id=?2))
               ORDER BY id DESC"#,
            commit_hash,
            environment
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .filter_map(|row| {
            let decoded = decode_json::<Source>(&row.source_json)
                .and_then(|source| {
                    Ok((source, BuiltImage::parse(row.image_id).map_err(StoreError::corrupt)?))
                });
            let (source, image) = decoded
                .inspect_err(|error| {
                    tracing::warn!(build = row.id, error = %error.chain_line(), "skipping a build whose record no longer decodes");
                })
                .ok()?;
            (BuildInputs::new(&source, Some(commit)) == inputs).then(|| ReusableBuild {
                id: row.reused_build_id.unwrap_or(row.id),
                image,
            })
        })
        .collect())
    }
    /// Names of the jobs an operation already ran successfully. Retries and
    /// restarts skip them, so each job succeeds at most once per operation.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn succeeded_jobs(
        &self,
        operation: &str,
    ) -> Result<std::collections::BTreeSet<String>, StoreError> {
        Ok(sqlx::query_scalar!(
            "SELECT job AS \"job!\" FROM builds WHERE operation_id=?1 AND job IS NOT NULL AND (state='succeeded' OR exit_code=0)",
            operation
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .collect())
    }
    /// Marks unfinished builds as interrupted, preserving any job failure
    /// already recorded on the operation before output collection.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn recover_builds(&self) -> Result<(), StoreError> {
        let now = now_ms();
        let failed = DiagnosticCode::JobFailed.as_str();
        let timeout = DiagnosticCode::JobTimeout.as_str();
        self.write(sqlx::query!(
            "WITH failed_jobs AS (
                SELECT MAX(b.id) FROM job_cleanup c JOIN operations o ON o.id=c.operation_id
                JOIN builds b ON b.operation_id=o.id
                WHERE o.error_code IN (?2,?3) AND b.job IS NOT NULL GROUP BY o.id
             )
             UPDATE builds SET state=CASE WHEN id IN failed_jobs THEN 'failed' ELSE 'interrupted' END,
                finished_at_ms=COALESCE(finished_at_ms,?1)
             WHERE state='running' OR (state='interrupted' AND id IN failed_jobs)",
            now,
            failed,
            timeout
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }
    /// Deletes output of builds finished before the retention window, keeping
    /// their metadata and flagging the output as expired. Builds already
    /// flagged are skipped.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn prune_build_logs(&self) -> Result<(), StoreError> {
        let cutoff = days_ago_ms(self.settings().build_history.log_retention_days.into());
        let mut tx = self.begin_immediate().await?;
        sqlx::query!("DELETE FROM build_log_chunks WHERE build_id IN (SELECT id FROM builds WHERE finished_at_ms<?1 AND log_expired=0)",cutoff).execute(&mut *tx).await.map_err(StoreError::database)?;
        sqlx::query!(
            "UPDATE builds SET log_expired=1,log_bytes=0 WHERE finished_at_ms<?1 AND log_expired=0",
            cutoff
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)
    }
    /// Lists build attempts newest first, optionally limited to the
    /// environments of one application and/or to one environment, and only
    /// of live environments of applications within `visible`.
    /// # Errors
    /// Returns invalid pagination or database errors.
    pub async fn builds(
        &self,
        application: Option<&ApplicationId>,
        environment: Option<&EnvironmentId>,
        visible: &Scope,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<BuildRecord>, StoreError> {
        let paging = Paging::new(limit)?;
        let before = Paging::cursor(cursor)?
            .map(str::parse::<i64>)
            .transpose()
            .map_err(StoreError::invalid_input)?
            .unwrap_or(i64::MAX);
        if before < 1 {
            return Err(StoreError::InvalidInput);
        }
        let mut query = QueryBuilder::<Sqlite>::new(
            "SELECT id,environment_id,operation_id,service,job,source_json,state,started_at_ms,\
             finished_at_ms,commit_hash,image_id,reused_build_id,platform,builder,base_images_json,exit_code,\
             log_bytes,log_truncated,log_expired \
             FROM builds WHERE id<",
        );
        query.push_bind(before);
        if let Some(environment) = environment {
            query
                .push(" AND environment_id=")
                .push_bind(environment.as_str());
        }
        if let Some(visible) = scope_json(visible) {
            query
                .push(" AND environment_id IN (SELECT e.id FROM environments e JOIN json_each(")
                .push_bind(visible)
                .push(") v ON v.value=e.application_id)");
        }
        if let Some(application) = application {
            query
                .push(" AND environment_id IN (SELECT id FROM environments WHERE application_id=")
                .push_bind(application.as_str())
                .push(")");
        }
        query
            .push(" ORDER BY id DESC LIMIT ")
            .push_bind(paging.fetch);
        let mut rows = query
            .build_query_as::<BuildRow>()
            .fetch_all(&self.pool)
            .await
            .map_err(StoreError::database)?;
        let next_cursor = paging.next_cursor(&mut rows, |row| row.id);
        let items = rows
            .into_iter()
            .map(BuildRow::decode)
            .collect::<Result<_, _>>()?;
        Ok(Page { items, next_cursor })
    }

    /// Latest persisted output or completion time of build `id`, in Unix milliseconds.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn build_progress(&self, id: i64) -> Result<Option<i64>, StoreError> {
        sqlx::query_scalar!(
            r#"SELECT coalesce(finished_at_ms, (SELECT timestamp_ms FROM build_log_chunks
                WHERE build_id = builds.id ORDER BY offset DESC LIMIT 1)) AS "progress?: i64"
                FROM builds WHERE id = ?"#,
            id,
        )
        .fetch_optional(&self.pool)
        .await
        .map(Option::flatten)
        .map_err(StoreError::database)
    }

    /// Returns the owner of the environment a build attempt belongs to, if
    /// the build exists.
    /// # Errors
    /// Returns storage errors.
    pub async fn build_owner(
        &self,
        id: i64,
    ) -> Result<Option<super::EnvironmentOwner>, StoreError> {
        sqlx::query!(
            r#"SELECT e.application_id AS "application_id!",e.kind='preview' AS "preview!: bool" FROM builds b JOIN environments e ON e.id=b.environment_id WHERE b.id=?1"#,
            id
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?
        .map(|row| {
            Ok(super::EnvironmentOwner {
                application: ApplicationId::parse(row.application_id)
                    .map_err(StoreError::corrupt)?,
                preview: row.preview,
            })
        })
        .transpose()
    }
    /// Reads the newest output chunks before an optional exclusive cursor. Stream filtering happens before pagination.
    /// Pages hold up to 16 chunks in offset order; `previous_offset` is the cursor
    /// for the next older page.
    /// # Errors
    /// Returns not found, invalid cursors, or storage errors.
    pub async fn build_logs(
        &self,
        id: i64,
        before: Option<i64>,
        stream: Option<LogStream>,
    ) -> Result<BuildLogPage, StoreError> {
        if before.is_some_and(|value| value < 0) {
            return Err(StoreError::InvalidInput);
        }
        let mut tx = self.snapshot().await?;
        let row = sqlx::query!(
            "SELECT log_truncated,log_expired FROM builds WHERE id=?1",
            id
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .ok_or(StoreError::NotFound)?;
        let before = before.unwrap_or(i64::MAX);
        let mut chunks = if let Some(stream) = stream {
            let stream = stream.as_str();
            sqlx::query_as!(
                BuildLogRow,
                "SELECT offset,data,stream,timestamp_ms FROM build_log_chunks
                 WHERE build_id=?1 AND stream=?2 AND offset<?3
                 ORDER BY offset DESC LIMIT 17",
                id,
                stream,
                before
            )
            .fetch_all(&mut *tx)
            .await
        } else {
            sqlx::query_as!(
                BuildLogRow,
                "SELECT offset,data,stream,timestamp_ms FROM build_log_chunks
                 WHERE build_id=?1 AND offset<?2 ORDER BY offset DESC LIMIT 17",
                id,
                before
            )
            .fetch_all(&mut *tx)
            .await
        }
        .map_err(StoreError::database)?;
        let more = chunks.len() > 16;
        chunks.truncate(16);
        chunks.reverse();
        let previous_offset = more.then(|| chunks[0].offset);
        let items = chunks
            .into_iter()
            .map(|chunk| {
                Ok(BuildLogChunk {
                    offset: chunk.offset,
                    timestamp_ms: chunk.timestamp_ms,
                    stream: decode_name(&chunk.stream)?,
                    text: String::from_utf8_lossy(&chunk.data).into_owned(),
                })
            })
            .collect::<Result<_, StoreError>>()?;
        Ok(BuildLogPage {
            items,
            previous_offset,
            truncated: row.log_truncated != 0,
            expired: row.log_expired != 0,
        })
    }
}

#[cfg(test)]
mod tests;
