//! Missed check-ins, independent of delivery of the daemon's event alerts.
use crate::storage::{column, millis, now_ms};
use crate::{Relay, StorageError};
use piqueld_core::ErrorChain as _;
use piqueld_core::push::{
    Alert, AlertCategory, HEARTBEAT_INTERVAL, Heartbeat, InstallationId, SubscriptionId,
};
use sqlx::Row as _;
use std::time::Duration;

/// How often the relay looks for missed check-ins and recoveries.
const SWEEP_INTERVAL: Duration = Duration::from_secs(5);

impl Relay {
    /// Records a newer signal and replaces the set of eligible phones. A
    /// disarm retains only the sequence so an older request can't rearm it.
    pub(crate) async fn record_heartbeat(
        &self,
        installation: &InstallationId,
        signal: &Heartbeat,
        now: i64,
    ) -> Result<bool, StorageError> {
        let mut tx = self.pool.begin().await?;
        let deadline = signal
            .misses
            .map(|n| now + millis(HEARTBEAT_INTERVAL) * i64::from(n));
        let updated = sqlx::query(
            "INSERT INTO heartbeats(installation_id,sequence,deadline_ms)
             SELECT id,?2,?3 FROM installations WHERE id=?1
             ON CONFLICT(installation_id) DO UPDATE SET
                 sequence=excluded.sequence, deadline_ms=excluded.deadline_ms
             WHERE excluded.sequence>heartbeats.sequence",
        )
        .bind(installation.as_str())
        .bind(signal.sequence)
        .bind(deadline)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() == 0 {
            return Ok(false);
        }
        if deadline.is_some() {
            for id in &signal.subscriptions {
                sqlx::query(
                    "INSERT INTO heartbeat_phones(subscription_id,eligible_sequence)
                     SELECT id,?3 FROM subscriptions WHERE installation_id=?1 AND id=?2
                     ON CONFLICT(subscription_id) DO UPDATE SET
                         eligible_sequence=excluded.eligible_sequence,
                         attempts=CASE WHEN alerted_sequence IS NULL THEN 0 ELSE attempts END,
                         retry_at_ms=CASE WHEN alerted_sequence IS NULL THEN 0 ELSE retry_at_ms END",
                )
                .bind(installation.as_str())
                .bind(id.as_str())
                .bind(signal.sequence)
                .execute(&mut *tx)
                .await?;
            }
        }
        sqlx::query(
            "DELETE FROM heartbeat_phones WHERE eligible_sequence<>?2 AND subscription_id IN
             (SELECT id FROM subscriptions WHERE installation_id=?1)",
        )
        .bind(installation.as_str())
        .bind(signal.sequence)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Checks for missed heartbeats and recovery every five seconds.
    pub async fn monitor(&self) {
        let mut ticks = piqueld_core::wait::ticks(SWEEP_INTERVAL);
        loop {
            ticks.tick().await;
            if let Err(error) = self.check_heartbeats(now_ms()).await {
                tracing::error!(error = %error.chain(), "couldn't check heartbeats");
            }
        }
    }

    /// Alerts each eligible phone once after its installation's deadline,
    /// and once when a newer heartbeat arrives. Run one loop per database.
    /// `now` is the relay's time in Unix milliseconds.
    ///
    /// # Errors
    /// The relay database failed. Failed deliveries get two more attempts
    /// a minute apart while the transition still applies.
    pub async fn check_heartbeats(&self, now: i64) -> Result<(), StorageError> {
        let due = sqlx::query(
            "SELECT subscription_id,installation_id,sequence,alerted_sequence FROM heartbeat_phones
             JOIN subscriptions ON subscriptions.id=subscription_id
             JOIN heartbeats USING(installation_id)
             WHERE attempts<3 AND retry_at_ms<=?1
               AND ((alerted_sequence IS NULL AND deadline_ms<=?1) OR alerted_sequence<sequence)",
        )
        .bind(now)
        .fetch_all(&self.pool)
        .await?;
        for row in due {
            let installation: InstallationId = column(&row, "installation_id")?;
            let subscription: SubscriptionId = column(&row, "subscription_id")?;
            let sequence: i64 = row.try_get("sequence")?;
            let alerted: Option<i64> = row.try_get("alerted_sequence")?;
            let attempt: Option<i64> = sqlx::query_scalar(
                "UPDATE heartbeat_phones SET attempts=attempts+1,retry_at_ms=?4
                 WHERE subscription_id=?1 AND eligible_sequence=?2 AND retry_at_ms<=?3
                 RETURNING attempts",
            )
            .bind(subscription.as_str())
            .bind(sequence)
            .bind(now)
            .bind(now + millis(HEARTBEAT_INTERVAL))
            .fetch_optional(&self.pool)
            .await?;
            let Some(attempt) = attempt else { continue };
            let category = if alerted.is_some() {
                AlertCategory::HeartbeatResumed
            } else {
                AlertCategory::HeartbeatMissed
            };
            let sent = self
                .deliver(&installation, &subscription, Alert { category })
                .await;
            if sent.is_ok() || (alerted.is_some() && attempt == 3) {
                sqlx::query(
                    "UPDATE heartbeat_phones SET alerted_sequence=?2,attempts=0,retry_at_ms=0
                     WHERE subscription_id=?1",
                )
                .bind(subscription.as_str())
                .bind(alerted.is_none().then_some(sequence))
                .execute(&self.pool)
                .await?;
            }
        }
        Ok(())
    }
}
