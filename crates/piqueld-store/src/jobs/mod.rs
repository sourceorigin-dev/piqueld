//! Migration protection and outstanding job cleanup across deployment retries.
use super::{EnvironmentId, Store, StoreError};
use piqueld_core::DesiredJob;
use sqlx::SqliteConnection;

impl Store {
    /// Returns jobs whose services repair must leave down since the last
    /// promotion of `environment`. Includes successful jobs, failures with
    /// no exit code (including rejected tasks), and unfinished jobs until
    /// another attempt resumes or replaces them.
    ///
    /// # Errors
    /// Returns a storage or decoding error.
    pub async fn migrations_since_promotion(
        &self,
        environment: &EnvironmentId,
    ) -> Result<Vec<DesiredJob>, StoreError> {
        let id = environment.as_str();
        let jobs = sqlx::query_scalar!(
            r#"SELECT CAST(j.value AS TEXT) AS "job!: String"
               FROM operations o JOIN builds b ON b.operation_id=o.id
               JOIN json_each(o.target_json,'$.jobs') j ON json_extract(j.value,'$.logical_name')=b.job
               WHERE o.environment_id=?1 AND b.job IS NOT NULL
               AND (b.state='succeeded' OR b.exit_code=0 OR (b.exit_code IS NULL AND
                    (b.state='failed' OR (b.state IN ('running','interrupted') AND b.id=(
                        SELECT MAX(run.id) FROM builds run WHERE run.operation_id=o.id AND run.job=b.job)))))
               AND (o.created_at_ms,o.id) > (SELECT created_at_ms,id FROM operations
                    WHERE environment_id=?1 AND promoted=1 ORDER BY created_at_ms DESC,id DESC LIMIT 1)"#,
            id
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?;
        let mut migrations = Vec::new();
        for json in jobs {
            let job: DesiredJob = crate::decode_json(&json)?;
            if job.stops_services() {
                migrations.push(job);
            }
        }
        Ok(migrations)
    }

    /// Returns the prepared target with only the last job attempted by
    /// `operation`, and its build ID if the outcome is still unconfirmed.
    /// Jobs run serially and each waits for cleanup of the previous one.
    ///
    /// # Errors
    /// Returns a storage or decoding error.
    pub async fn job_cleanup_target(
        &self,
        operation: &str,
    ) -> Result<Option<(piqueld_core::ResolvedApplication, Option<i64>)>, StoreError> {
        let run = sqlx::query!(
            r#"SELECT job AS "job!", CASE WHEN state!='succeeded' AND exit_code IS NULL
               THEN id END AS "unconfirmed?: i64" FROM builds
               WHERE operation_id=?1 AND job IS NOT NULL ORDER BY id DESC LIMIT 1"#,
            operation
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?;
        let Some(run) = run else {
            return Ok(None);
        };
        let Some(mut target) = self.prepared_target(operation).await? else {
            return Ok(None);
        };
        target
            .jobs
            .retain(|job| job.logical_name.as_str() == run.job);
        Ok(Some((target, run.unconfirmed)))
    }

    /// Closes an interrupted migration that Docker cannot resume. The newest
    /// build belongs to this attempt. The previous run keeps its own exit
    /// code, if known, when this attempt starts a fresh container.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn finish_replaced_migration(
        &self,
        operation: &str,
        job: &str,
        code: Option<i64>,
    ) -> Result<(), StoreError> {
        let now = crate::now_ms();
        self.write(sqlx::query!(
            "UPDATE builds SET state='failed',exit_code=?3,finished_at_ms=COALESCE(finished_at_ms,?4)
             WHERE state IN ('running','interrupted') AND exit_code IS NULL
             AND id=(SELECT id FROM builds WHERE operation_id=?1 AND job=?2 ORDER BY id DESC LIMIT 1 OFFSET 1)",
            operation,
            job,
            code,
            now
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Records the exit code observed during cleanup of job run `id`.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn confirm_job_exit(&self, id: i64, code: i64) -> Result<(), StoreError> {
        let now = crate::now_ms();
        self.write(sqlx::query!(
            "UPDATE builds SET state=CASE WHEN ?3=0 THEN 'succeeded' ELSE 'failed' END,
                exit_code=?3,finished_at_ms=?2 WHERE id=?1 AND job IS NOT NULL AND exit_code IS NULL",
            id,
            now,
            code
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Saves cleanup intent before attempting to stop an operation's job runs.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn request_job_cleanup(&self, operation: &str) -> Result<(), StoreError> {
        let _writer = self.writers.lock().await;
        Self::request_job_cleanup_on(&mut *self.connection().await?, operation).await
    }

    /// Also used inside the transaction that records a terminal job failure,
    /// so failed persistence of the earlier request cannot lose cleanup intent.
    pub(super) async fn request_job_cleanup_on(
        connection: &mut SqliteConnection,
        operation: &str,
    ) -> Result<(), StoreError> {
        sqlx::query!(
            "INSERT INTO job_cleanup(operation_id) VALUES(?1) ON CONFLICT DO NOTHING",
            operation
        )
        .execute(connection)
        .await
        .map_err(StoreError::constraint)?;
        Ok(())
    }

    /// Finds pending cleanup, including runs from superseded operations.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn pending_job_cleanup(
        &self,
        environment: &EnvironmentId,
    ) -> Result<Vec<String>, StoreError> {
        let environment = environment.as_str();
        sqlx::query_scalar!(
            "SELECT job_cleanup.operation_id FROM job_cleanup JOIN operations ON operations.id=job_cleanup.operation_id WHERE operations.environment_id=?1 ORDER BY job_cleanup.operation_id",
            environment
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)
    }

    /// Clears intent only after Docker confirms the job containers have stopped.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn finish_job_cleanup(&self, operation: &str) -> Result<(), StoreError> {
        self.write(sqlx::query!(
            "DELETE FROM job_cleanup WHERE operation_id=?1",
            operation
        ))
        .await
        .map_err(StoreError::database)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
