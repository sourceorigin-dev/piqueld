//! Diagnostic history, daemon measurements, notification destinations and
//! delivery controls. It re-exports `piqueld_core::observability`, which
//! also holds how sizes, counts, times and durations read for people.
use crate::{
    Client, ClientError, Event, Page,
    audit::{AuditEvent, AuditFilter, AuditOutcome},
    auth::CredentialKind,
    client::{EnvelopedCall, GeneratedCall, check_page_limit},
};
pub use piqueld_core::observability::*;

/// Latest retained requests attributed to one agent, across all pages.
#[derive(Clone, Debug, serde::Serialize)]
pub struct AgentActivitySummary {
    /// Most recent allowed request, if any.
    pub last_success: Option<RecordedRequest>,
    /// Most recent denied or failed request, if any.
    pub last_failure: Option<RecordedRequest>,
}

/// The audit timestamp and outcome of a request, without request data.
#[derive(Clone, Debug, serde::Serialize)]
pub struct RecordedRequest {
    /// Unix milliseconds from the audit trail.
    pub created_at_ms: i64,
    /// Whether the daemon allowed, refused or failed the request.
    pub outcome: AuditOutcome,
    /// HTTP response status.
    pub status: u16,
    /// Permission the request lacked, when known.
    pub permission: Option<String>,
}

impl From<AuditEvent> for RecordedRequest {
    fn from(event: AuditEvent) -> Self {
        Self {
            created_at_ms: event.created_at_ms,
            outcome: event.outcome,
            status: event.status,
            permission: event.permission,
        }
    }
}

impl std::fmt::Display for RecordedRequest {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{} · HTTP {}", self.outcome, self.status)?;
        if let Some(permission) = &self.permission {
            write!(out, " · requires {permission}")?;
        } else if self.outcome != AuditOutcome::Allowed
            && let Some(reason) = http::StatusCode::from_u16(self.status)
                .ok()
                .and_then(|code| code.canonical_reason())
        {
            write!(out, " {reason}")?;
        }
        Ok(())
    }
}

impl Client {
    /// Reads the latest successful and unsuccessful audit entries for agent
    /// credential `id`, subject to the same visibility as [`Self::audit_events`].
    /// # Errors
    /// Returns transport, decoding or API errors from any of the three reads.
    pub async fn agent_activity_summary(
        &self,
        id: &str,
    ) -> Result<AgentActivitySummary, ClientError> {
        let latest = |outcome| async move {
            let filter = AuditFilter {
                credential_id: Some(id.to_owned()),
                credential_kind: Some(CredentialKind::Agent.to_string()),
                outcome: Some(outcome),
                ..AuditFilter::default()
            };
            self.audit_events(&filter, None, 1)
                .await
                .map(|page| page.items.into_iter().next())
        };
        let (allowed, denied, failed) = futures_util::future::try_join3(
            latest(AuditOutcome::Allowed),
            latest(AuditOutcome::Denied),
            latest(AuditOutcome::Failed),
        )
        .await?;
        Ok(AgentActivitySummary {
            last_success: allowed.map(Into::into),
            last_failure: denied
                .into_iter()
                .chain(failed)
                .max_by_key(|event| event.id)
                .map(Into::into),
        })
    }

    /// Reads a filtered page of durable history.
    /// # Errors
    /// Returns invalid page size, transport, decoding or API errors.
    pub async fn filtered_events(
        &self,
        filter: &EventFilter,
        cursor: Option<&str>,
        limit: u16,
    ) -> Result<Page<Event>, ClientError> {
        check_page_limit("event", limit)?;
        self.generated
            .list_events(
                filter.action_id.as_deref(),
                filter.application_id.as_deref(),
                filter.attempt,
                cursor,
                filter.descending.then_some(true),
                filter.environment_id.as_deref(),
                filter.error_code.as_deref(),
                filter.errors_only.then_some(true),
                filter.kind.as_deref(),
                Some(i64::from(limit)),
                filter.operation_id.as_deref(),
                filter.scope.as_ref(),
                filter.since_ms,
                filter.until_ms,
            )
            .data()
            .await
    }
    /// Reads a page of audited API requests, newest first. Callers without
    /// `audit:read` see only their own account's requests.
    /// # Errors
    /// Returns invalid page size, transport, decoding or API errors.
    pub async fn audit_events(
        &self,
        filter: &AuditFilter,
        cursor: Option<&str>,
        limit: u16,
    ) -> Result<Page<AuditEvent>, ClientError> {
        check_page_limit("audit", limit)?;
        self.generated
            .list_audit(
                filter.credential_id.as_deref(),
                filter.credential_kind.as_deref(),
                cursor,
                Some(i64::from(limit)),
                filter.outcome.as_ref(),
                filter.user_id.as_deref(),
                filter.username.as_deref(),
            )
            .data()
            .await
    }
    /// Verifies the audit trail's hash chain; requires `audit:read`.
    /// # Errors
    /// Returns transport, decoding or API errors.
    pub async fn verify_audit(
        &self,
    ) -> Result<piqueld_core::audit::AuditVerification, ClientError> {
        self.generated.verify_audit().data().await
    }
    /// The kinds of the retained events the caller may read, in name order.
    /// # Errors
    /// Returns transport, decoding or API errors.
    pub async fn event_kinds(&self) -> Result<Vec<String>, ClientError> {
        Ok(self.generated.list_event_kinds().data().await?.kinds)
    }
    /// Finds the contextual event for a diagnostic occurrence.
    /// # Errors
    /// Returns transport, decoding, absence or API errors.
    pub async fn diagnostic(&self, id: &str) -> Result<Event, ClientError> {
        self.generated.get_diagnostic(id).data().await
    }
    /// Gets cached daemon resource usage and queue measurements.
    /// # Errors
    /// Returns transport, decoding or API errors.
    pub async fn daemon_stats(&self) -> Result<DaemonStats, ClientError> {
        self.generated.system_resources().data().await
    }
    /// Gets deployment statistics for a selected time interval.
    /// # Errors
    /// Returns transport, decoding or API errors.
    pub async fn deployment_analytics(
        &self,
        environment: Option<&str>,
        since: Option<i64>,
        until: Option<i64>,
    ) -> Result<DeploymentAnalytics, ClientError> {
        self.generated
            .deployment_analytics(environment, since, until)
            .data()
            .await
    }
    /// Gets the traffic of environment `id`'s routes over a window, in Unix
    /// ms: the daemon's default, the last 30 days, without bounds. `service`
    /// and `hostname` narrow it to some routes.
    /// # Errors
    /// Returns transport, decoding or API errors.
    pub async fn environment_traffic(
        &self,
        id: &str,
        since: Option<i64>,
        until: Option<i64>,
        service: Option<&str>,
        hostname: Option<&str>,
    ) -> Result<TrafficReport, ClientError> {
        self.generated
            .environment_traffic(id, hostname, service, since, until)
            .data()
            .await
    }
    /// Gets one page of webhook delivery outcomes, newest first.
    /// # Errors
    /// Returns invalid page size, transport, decoding or API errors.
    pub async fn notification_deliveries(
        &self,
        cursor: Option<&str>,
        limit: u16,
    ) -> Result<Page<NotificationDelivery>, ClientError> {
        check_page_limit("delivery", limit)?;
        self.generated
            .notification_deliveries(cursor, Some(i64::from(limit)))
            .data()
            .await
    }
    /// Lists notification destinations, without their URLs.
    /// # Errors
    /// Returns transport, decoding or API errors.
    pub async fn notification_destinations(
        &self,
    ) -> Result<Vec<NotificationDestination>, ClientError> {
        self.generated.notification_destinations().data().await
    }
    /// Creates or replaces the destination `name`; see [`DestinationRequest`].
    /// # Errors
    /// Returns transport, invalid destination, decoding or API errors.
    pub async fn put_notification_destination(
        &self,
        name: &str,
        request: &DestinationRequest,
    ) -> Result<NotificationDestination, ClientError> {
        self.generated
            .put_notification_destination(name, request)
            .data()
            .await
    }
    /// Deletes the destination `name`, cancelling its pending deliveries.
    /// # Errors
    /// Returns transport, absence, decoding or API errors.
    pub async fn delete_notification_destination(&self, name: &str) -> Result<(), ClientError> {
        self.generated
            .delete_notification_destination(name)
            .payload()
            .await
            .map(|_| ())
    }
    /// Sends a test notification to the destination `name` at once.
    /// # Errors
    /// Returns transport, absence, decoding or API errors.
    pub async fn test_notification_destination(
        &self,
        name: &str,
    ) -> Result<DestinationTest, ClientError> {
        self.generated
            .test_notification_destination(name)
            .data()
            .await
    }
    /// Retries a failed notification under the active destination policy.
    /// # Errors
    /// Returns transport, absence, decoding or API errors, including 409
    /// `delivery_not_retryable` naming why it cannot be retried.
    pub async fn retry_notification(&self, id: &str) -> Result<(), ClientError> {
        self.generated
            .retry_notification_delivery(id)
            .payload()
            .await
            .map(|_| ())
    }
}
