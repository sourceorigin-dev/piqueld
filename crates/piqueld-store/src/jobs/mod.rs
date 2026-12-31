//! Migration protection and outstanding job cleanup across deployment retries.
use super::{EnvironmentId, Store, StoreError};
use piqueld_core::DesiredJob;
use sqlx::SqliteConnection;

impl Store {
    /// Returns jobs whose services repair must leave down since the last
    /// promotion of `environment`. Includes successful migrations and those
    /// with no known exit after failure, supersession or cancellation.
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
               AND (b.state='succeeded' OR (b.exit_code IS NULL
                    AND b.id=(SELECT MAX(run.id) FROM builds run WHERE run.operation_id=o.id AND run.job=b.job)
                    AND (b.state='failed' OR (b.state='interrupted' AND (o.state='cancelled' OR EXISTS(
                        SELECT 1 FROM operations newer WHERE newer.environment_id=o.environment_id
                        AND (newer.created_at_ms,newer.id)>(o.created_at_ms,o.id)))))))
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
            r#"SELECT job AS "job!", CASE WHEN state!='succeeded' AND COALESCE(exit_code,0)=0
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

    /// Records the exit code observed during cleanup of job run `id`.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn confirm_job_exit(&self, id: i64, code: i64) -> Result<(), StoreError> {
        let now = crate::now_ms();
        self.write(sqlx::query!(
            "UPDATE builds SET state=CASE WHEN ?3=0 THEN 'succeeded' ELSE 'failed' END,
                exit_code=?3,finished_at_ms=?2 WHERE id=?1 AND job IS NOT NULL AND COALESCE(exit_code,0)=0",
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
