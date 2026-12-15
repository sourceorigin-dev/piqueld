//! Instance totals and active operations from one read transaction.

use crate::{Store, StoreError, auth::access::scope_json, decode_name, now_ms};
use piqueld_core::{
    ApplicationId, EnvironmentId,
    access::Scope,
    api::{ActiveChange, DEFAULT_PAGE_SIZE, Overview},
};

impl Store {
    /// How old a service health observation may be before it is stale.
    pub(crate) fn health_max_age_ms(&self) -> i64 {
        crate::seconds_ms(self.settings().reconciliation.scan_interval_seconds.max(15))
            .saturating_mul(3)
    }

    /// Summarizes stored observations and active operations within `visible`.
    ///
    /// # Errors
    /// Returns storage or decoding errors.
    pub async fn overview(&self, visible: &Scope) -> Result<Overview, StoreError> {
        let visible = scope_json(visible);
        let mut tx = self.snapshot().await?;
        let now = now_ms();
        let cutoff = now.saturating_sub(self.health_max_age_ms());
        let totals = sqlx::query!(
            r#"SELECT COUNT(DISTINCT a.id) AS "applications!: i64",
                COUNT(*) FILTER (WHERE e.kind='environment') AS "environments!: i64",
                COUNT(*) FILTER (WHERE e.kind='preview') AS "previews!: i64",
                COUNT(e.id) - COUNT(s.environment_id) AS "missing!: i64",
                COUNT(*) FILTER (WHERE s.health_observed_at_ms < ?2) AS "stale!: i64",
                MIN(s.health_observed_at_ms) AS "oldest?: i64",
                MAX(s.health_observed_at_ms) AS "newest?: i64",
                SUM(s.healthy_replicas) FILTER (WHERE s.health_observed_at_ms >= ?2) AS "healthy?: i64",
                SUM(s.desired_replicas) FILTER (WHERE s.health_observed_at_ms >= ?2) AS "desired?: i64"
            FROM applications a LEFT JOIN environments e ON e.application_id=a.id
            LEFT JOIN environment_status s ON s.environment_id=e.id AND s.healthy_replicas IS NOT NULL
            WHERE ?1 IS NULL OR a.id IN (SELECT value FROM json_each(?1))"#,
            visible, cutoff
        ).fetch_one(&mut *tx).await.map_err(StoreError::database)?;
        let limit = i64::from(DEFAULT_PAGE_SIZE);
        let rows = sqlx::query!(
            r#"WITH active AS (
                SELECT o.id,COUNT(*) OVER () AS total
                FROM operations o JOIN environments e ON e.id=o.environment_id
                WHERE o.state IN ('requested','running') AND (?1 IS NULL OR e.application_id IN (SELECT value FROM json_each(?1)))
                ORDER BY o.created_at_ms DESC,o.id DESC LIMIT ?2
            )
            SELECT active.total AS "total!: i64",
                a.id AS "app_id!",a.name AS application,e.id AS "env_id!",e.name AS environment,
                e.kind='preview' AS "preview!: bool",o.id AS "operation_id!",o.kind,o.state,
                o.attempt,o.updated_at_ms,o.generation,c.id AS "current_id?",published.generation AS "current_generation?",
                COALESCE(ci.repository_commit,c.variables_json->>'$."git.sha"',
                    COALESCE(ci.application_json,c.template_json)->>'$.spec.manifest.repository.commit') AS "current_sha?: String",
                COALESCE(i.repository_commit,d.variables_json->>'$."git.sha"',
                    COALESCE(i.application_json,d.template_json)->>'$.spec.manifest.repository.commit') AS "target_sha?: String"
            FROM active JOIN operations o ON o.id=active.id
            JOIN environments e ON e.id=o.environment_id
            JOIN applications a ON a.id=e.application_id
            LEFT JOIN deployments d ON d.id=o.id
            LEFT JOIN deployment_inputs i ON i.operation_id=o.id
            LEFT JOIN operations published ON published.id=(
                SELECT p.id FROM operations p JOIN deployments pd ON pd.id=p.id
                WHERE p.environment_id=e.id AND p.promoted=1 ORDER BY p.created_at_ms DESC,p.id DESC LIMIT 1)
            LEFT JOIN deployments c ON c.id=published.id
            LEFT JOIN deployment_inputs ci ON ci.operation_id=published.id
            ORDER BY o.created_at_ms DESC,o.id DESC"#,
            visible, limit
        ).fetch_all(&mut *tx).await.map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)?;
        let active_count = rows.first().map_or(0, |row| row.total);
        let mut active = Vec::with_capacity(rows.len());
        for row in rows {
            active.push(ActiveChange {
                application_id: ApplicationId::parse(row.app_id).map_err(StoreError::corrupt)?,
                application: row.application,
                environment_id: EnvironmentId::parse(row.env_id).map_err(StoreError::corrupt)?,
                environment: row.environment,
                preview: row.preview,
                operation_id: row.operation_id,
                kind: decode_name(&row.kind)?,
                state: decode_name(&row.state)?,
                attempt: u64::try_from(row.attempt).map_err(StoreError::corrupt)?,
                updated_at_ms: row.updated_at_ms,
                current_deployment_id: row.current_id,
                current_generation: row
                    .current_generation
                    .map(u64::try_from)
                    .transpose()
                    .map_err(StoreError::corrupt)?,
                target_generation: u64::try_from(row.generation).map_err(StoreError::corrupt)?,
                current_git_sha: row.current_sha,
                target_git_sha: row.target_sha,
            });
        }
        Ok(Overview {
            as_of_ms: now,
            applications: totals.applications,
            environments: totals.environments,
            previews: totals.previews,
            healthy_replicas: totals.healthy,
            desired_replicas: totals.desired,
            missing_observations: totals.missing,
            stale_observations: totals.stale,
            fresh_since_ms: cutoff,
            oldest_observation_ms: totals.oldest,
            newest_observation_ms: totals.newest,
            active_count,
            active,
        })
    }
}
