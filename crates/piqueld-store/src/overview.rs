//! Instance totals and active operations from one read transaction.

use crate::{Store, StoreError, auth::access::scope_json, decode_name, now_ms};
use piqueld_core::{
    ApplicationId, EnvironmentId, Phase,
    access::Scope,
    api::{ActiveChange, DEFAULT_PAGE_SIZE, Overview, Problem, ProblemKind},
    timeline::WaitReason,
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
        let (problem_count, problems) =
            Self::problems(&mut tx, visible.as_deref(), cutoff, now, limit).await?;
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
            problem_count,
            problems,
        })
    }

    /// Counts all findings in the same snapshot and returns the first page.
    async fn problems(
        tx: &mut sqlx::SqliteConnection,
        visible: Option<&str>,
        cutoff: i64,
        now: i64,
        limit: i64,
    ) -> Result<(i64, Vec<Problem>), StoreError> {
        let long_before = now.saturating_sub(crate::seconds_ms(300));
        let rows = sqlx::query!(
            r#"WITH scoped AS (
                SELECT id,application_id,name,kind,delete_intent FROM environments
                WHERE ?1 IS NULL OR application_id IN (SELECT value FROM json_each(?1))
            ), failures(env,kind,observed,operation,attempt,message,phase,wait) AS (
                SELECT e.id,'deployment_failed',d.outcome_json->>'$.finished_at_ms',d.deployment_id,
                    d.attempt,d.outcome_json->>'$.error_message',NULL,NULL
                FROM scoped e JOIN deployment_attempts d ON d.rowid=(
                    SELECT t.rowid FROM operations o JOIN deployment_attempts t ON t.deployment_id=o.id
                    WHERE o.environment_id=e.id AND t.outcome_json->>'$.state' IN ('failed','succeeded')
                    ORDER BY o.created_at_ms DESC,o.id DESC,t.attempt DESC LIMIT 1)
                WHERE d.outcome_json->>'$.state'='failed'
            ), pending AS (
                SELECT o.id,o.environment_id,o.attempt,o.started_at_ms,o.updated_at_ms,o.state,o.error_message,
                    o.kind='delete' AND o.error_code IS NOT NULL AS delete_error
                FROM scoped e JOIN operations o ON o.environment_id=e.id
                WHERE o.state IN ('requested','running')
            ), findings AS (
                SELECT * FROM failures
                UNION ALL
                SELECT e.id,'environment_failed',s.updated_at_ms,NULL,NULL,s.message,NULL,NULL
                FROM scoped e JOIN environment_status s ON s.environment_id=e.id
                WHERE s.state IN ('degraded','failed') AND NOT EXISTS (
                    SELECT 1 FROM failures f WHERE f.env=e.id AND (s.message IS NULL OR s.message=f.message))
                UNION ALL
                SELECT e.id,CASE WHEN s.health_observed_at_ms < ?2 THEN 'stale' ELSE 'unhealthy' END,
                    s.health_observed_at_ms,NULL,NULL,s.runtime_health,NULL,NULL
                FROM scoped e JOIN environment_status s ON s.environment_id=e.id
                WHERE e.delete_intent=0 AND s.healthy_replicas IS NOT NULL AND
                    (s.health_observed_at_ms < ?2 OR s.runtime_health='degraded'
                    OR (s.runtime_health='absent' AND s.desired_replicas>0))
                UNION ALL
                SELECT environment_id,'environment_failed',updated_at_ms,id,NULLIF(attempt,0),error_message,NULL,NULL
                FROM pending WHERE delete_error
                UNION ALL
                SELECT o.environment_id,'long_running',coalesce(step.created_at_ms,o.updated_at_ms),o.id,
                    NULLIF(o.attempt,0),o.state,step.phase,step.detail_json->>'$.reason'
                FROM pending o
                LEFT JOIN events step ON step.id=(
                    SELECT id FROM events WHERE operation_id=o.id AND attempt=o.attempt
                    AND phase IS NOT NULL AND o.state='running' ORDER BY id DESC LIMIT 1)
                WHERE NOT o.delete_error AND coalesce(o.started_at_ms,o.updated_at_ms)<=?3
            )
            SELECT COUNT(*) OVER () AS "total!: i64",a.id AS "app_id!",a.name AS application,
                e.id AS "env_id!",e.name AS environment,e.kind='preview' AS "preview!: bool",
                f.kind AS "kind!: String", f.observed AS "observed!: i64",f.operation AS "operation?: String",
                f.attempt AS "attempt?: i64", f.message AS "message?: String", f.phase AS "phase?: String",f.wait AS "wait?: String"
            FROM findings f JOIN scoped e ON e.id=f.env JOIN applications a ON a.id=e.application_id
            ORDER BY f.kind='deployment_failed' DESC,f.observed DESC,e.id,f.kind LIMIT ?4"#,
            visible, cutoff, long_before, limit
        ).fetch_all(tx).await.map_err(StoreError::database)?;
        let count = rows.first().map_or(0, |row| row.total);
        let mut problems = Vec::with_capacity(rows.len());
        for row in rows {
            let kind = decode_name(&row.kind)?;
            let reason = match kind {
                ProblemKind::DeploymentFailed => {
                    row.message.unwrap_or_else(|| "Deployment failed".into())
                }
                ProblemKind::EnvironmentFailed => row
                    .message
                    .unwrap_or_else(|| "Environment failed to reconcile".into()),
                ProblemKind::Stale => "No recent health observation".into(),
                ProblemKind::Unhealthy if row.message.as_deref() == Some("absent") => {
                    "No services observed with replicas expected".into()
                }
                ProblemKind::Unhealthy => "A service is missing or has not converged".into(),
                ProblemKind::LongRunning => {
                    let evidence = if let Some(wait) = row.wait {
                        format!(
                            "Last recorded wait for {}",
                            decode_name::<WaitReason>(&wait)?.label()
                        )
                    } else if let Some(phase) = row.phase {
                        format!(
                            "Last recorded step was {}",
                            decode_name::<Phase>(&phase)?.label()
                        )
                    } else if row.message.as_deref() == Some("requested") {
                        "Waiting to start".into()
                    } else {
                        "No step recorded".into()
                    };
                    format!("Open for at least 5 minutes. {evidence}")
                }
            };
            problems.push(Problem {
                application_id: ApplicationId::parse(row.app_id).map_err(StoreError::corrupt)?,
                application: row.application,
                environment_id: EnvironmentId::parse(row.env_id).map_err(StoreError::corrupt)?,
                environment: row.environment,
                preview: row.preview,
                kind,
                observed_at_ms: row.observed,
                operation_id: row.operation,
                attempt: row
                    .attempt
                    .map(u64::try_from)
                    .transpose()
                    .map_err(StoreError::corrupt)?,
                reason,
            });
        }
        Ok((count, problems))
    }
}
