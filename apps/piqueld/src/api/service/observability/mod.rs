//! Shared observability operations, independent of HTTP and the browser.
use super::{ApplicationError, ApplicationService};
use piqueld_core::{
    ApplicationId, EnvironmentId, Event,
    api::Page,
    observability::{
        DaemonStats, DeploymentAnalytics, Diagnostic, EventFilter, NotificationCategory,
        NotificationDelivery,
    },
};
use piqueld_store::{HistoryCursor, NewAuditEvent, Visibility};
use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::atomic::Ordering;

impl ApplicationService {
    /// Reads the current event and incident bounds for subscription negotiation.
    pub(crate) async fn history_bounds(
        &self,
    ) -> Result<piqueld_store::HistoryBounds, ApplicationError> {
        Ok(self.store.history_bounds().await?)
    }

    /// Lists structured events with indexed filters, limited to `visible`.
    /// # Errors
    /// Returns invalid filters, cursors or storage failures.
    pub async fn filtered_events(
        &self,
        filter: &EventFilter,
        visible: &Visibility,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<Event>, ApplicationError> {
        Ok(self
            .store
            .filtered_events(filter, visible, cursor, limit)
            .await?)
    }
    /// The kinds of the retained events `visible` allows, in name order.
    /// # Errors
    /// Returns storage failures.
    pub async fn event_kinds(&self, visible: &Visibility) -> Result<Vec<String>, ApplicationError> {
        Ok(self.store.event_kinds(visible).await?)
    }
    /// Looks up a diagnostic occurrence and its contextual event.
    /// # Errors
    /// Returns absence or storage failures.
    pub async fn diagnostic(&self, id: &str) -> Result<Event, ApplicationError> {
        Ok(self.store.diagnostic(id).await?)
    }
    /// Reads the next stream batch and the position it covers.
    /// # Errors
    /// Returns expired history, invalid filters or storage failures.
    pub async fn stream_events(
        &self,
        filter: &EventFilter,
        visible: &Visibility,
        after: i64,
        limit: usize,
    ) -> Result<(Vec<Event>, i64), ApplicationError> {
        Ok(self
            .store
            .stream_events(filter, visible, after, limit)
            .await?)
    }
    /// Reads retained history or resumes from the resource's explicit checkpoint.
    pub(crate) async fn resume_events(
        &self,
        filter: &EventFilter,
        visible: &Visibility,
        cursor: Option<HistoryCursor>,
        limit: usize,
    ) -> Result<(Vec<Event>, HistoryCursor), ApplicationError> {
        Ok(self
            .store
            .resume_events(filter, visible, cursor, limit)
            .await?)
    }

    /// Reads notification transitions and their resume position within `visible`.
    pub(crate) async fn stream_incidents(
        &self,
        visible: &Visibility,
        application: Option<&ApplicationId>,
        environment: Option<&EnvironmentId>,
        category: Option<NotificationCategory>,
        after: Option<HistoryCursor>,
        limit: usize,
    ) -> Result<(Vec<piqueld_store::Incident>, HistoryCursor), ApplicationError> {
        Ok(self
            .store
            .stream_incidents(visible, application, environment, category, after, limit)
            .await?)
    }

    /// Records an unexpected boundary failure. A failed write keeps its ID in fallback logs.
    pub(crate) async fn record_diagnostic(
        &self,
        diagnostic: &Diagnostic,
        request_id: Option<&str>,
        application: Option<&EnvironmentId>,
        actor: piqueld_store::Attribution<'_>,
    ) {
        if let Err(error) = self
            .store
            .record_diagnostic(diagnostic, request_id, application, actor)
            .await
        {
            log_error!(
                ERROR,
                error,
                diagnostic_id=%diagnostic.id,
                ?request_id,
                code=%diagnostic.code,
                summary=%diagnostic.summary,
                "diagnostic could not be persisted",
            );
        }
    }
    /// Returns cached resource statistics.
    /// # Errors
    /// Returns storage or filesystem failures.
    pub async fn daemon_stats(&self) -> Result<DaemonStats, ApplicationError> {
        Ok(self.store.daemon_stats().await?)
    }
    /// Derives deployment analytics over a bounded time selection, from the
    /// history `visible` allows, of the environment with ID `environment`
    /// when given.
    /// # Errors
    /// Returns invalid selection or storage failures.
    pub async fn deployment_analytics(
        &self,
        environment: Option<&str>,
        visible: &Visibility,
        since: i64,
        until: i64,
    ) -> Result<DeploymentAnalytics, ApplicationError> {
        Ok(self
            .store
            .deployment_analytics(environment, visible, since, until)
            .await?)
    }
    /// Records one audited API request in the background, so responses never
    /// wait for the writer, e.g. during a storage outage. At most
    /// [`super::AUDIT_BACKLOG`] records wait at once; further ones are dropped and
    /// logged rather than accumulating without bound. Anonymous requests, made
    /// by neither an account nor the host operator, also need one of half as
    /// many slots of their own, so a flood of them cannot crowd out records of
    /// identified callers.
    ///
    /// Records dropped or whose write failed are counted, and the next one
    /// written follows a [`NewAuditEvent::lost`] marker counting them, so
    /// the trail shows where records are missing.
    pub(crate) fn record_audit(&self, event: NewAuditEvent) {
        let lost = &self.audit_lost;
        let anonymous = if event.origin.user_id.is_some() || event.origin.operator.is_some() {
            None
        } else {
            let Ok(slot) = self.anonymous_backlog.clone().try_acquire_owned() else {
                tracing::error!(action = %event.action, "anonymous audit backlog is full; record dropped");
                lost.fetch_add(1, Ordering::Relaxed);
                return;
            };
            Some(slot)
        };
        let store = std::sync::Arc::clone(&self.store);
        let action = event.action.clone();
        let gap = lost.swap(0, Ordering::Relaxed);
        let unwritten = std::sync::Arc::clone(lost);
        let admitted = self.in_background(&action, anonymous, async move {
            if gap > 0
                && let Err(error) = store.record_audit(&NewAuditEvent::lost(gap)).await
            {
                unwritten.fetch_add(gap + 1, Ordering::Relaxed);
                return Err(error);
            }
            let written = store.record_audit(&event).await;
            if written.is_err() {
                unwritten.fetch_add(1, Ordering::Relaxed);
            }
            written
        });
        if !admitted {
            lost.fetch_add(gap + 1, Ordering::Relaxed);
        }
    }
    /// Notes that `credential_id`, owned by `user_id`, was used from
    /// `address`, raising a security event the first time a credential
    /// already used elsewhere appears on a new network. IPv6 addresses count
    /// by /64, the smallest prefix normally assigned to one client. Written in
    /// the background like audit records, once per pair per run.
    pub(crate) fn observe_address(&self, credential_id: &str, user_id: &str, address: IpAddr) {
        let pair = (credential_id.to_owned(), crate::auth::network(address));
        if !self.known_addresses.insert(&pair) {
            return;
        }
        let store = std::sync::Arc::clone(&self.store);
        let known = std::sync::Arc::clone(&self.known_addresses);
        let user_id = user_id.to_owned();
        let noted = pair.clone();
        let admitted = self.in_background("credential address", None, async move {
            let (credential_id, network) = &noted;
            let address = network.to_string();
            let result = store
                .note_credential_address(credential_id, &user_id, &address)
                .await;
            if result.is_err() {
                known.forget(&noted);
            }
            result
        });
        if !admitted {
            self.known_addresses.forget(&pair);
        }
    }
    /// Records the MCP client agent `credential_id` connected with: its
    /// `name` and `version`. Other credentials are left unchanged.
    /// # Errors
    /// Returns storage failures.
    pub(crate) async fn note_agent_client(
        &self,
        credential_id: &str,
        name: &str,
        version: &str,
    ) -> Result<(), ApplicationError> {
        Ok(self
            .store
            .note_agent_client(credential_id, name, version)
            .await?)
    }
    /// Runs `write` in the background under the audit backlog, or drops it
    /// with a log when the backlog is full, returning whether it was
    /// accepted. `what` names it in logs; `held`, like an anonymous backlog
    /// slot, is released once `write` finishes.
    fn in_background(
        &self,
        what: &str,
        held: Option<tokio::sync::OwnedSemaphorePermit>,
        write: impl Future<Output = Result<(), piqueld_store::StoreError>> + Send + 'static,
    ) -> bool {
        let Ok(slot) = self.audit_backlog.clone().try_acquire_owned() else {
            tracing::error!(what, "audit backlog is full; record dropped");
            return false;
        };
        let what = what.to_owned();
        tokio::spawn(async move {
            if let Err(error) = write.await {
                log_error!(ERROR, error, what, "audit record could not be written");
            }
            drop((slot, held));
        });
        true
    }
    /// Waits up to `deadline` for background audit records to be written, so a
    /// shutdown keeps the requests it just served, then, if `deadline` has
    /// time left, writes the [`NewAuditEvent::lost`] marker of records lost
    /// since the last one written, which no later record will carry. Called
    /// once the API listeners have stopped; records still pending afterwards,
    /// and a marker that could not be written, are logged.
    pub async fn drain_audit(&self, deadline: std::time::Duration) {
        let until = tokio::time::Instant::now() + deadline;
        let all = u32::try_from(super::AUDIT_BACKLOG).unwrap_or(u32::MAX);
        let drained = tokio::time::timeout_at(until, self.audit_backlog.acquire_many(all)).await;
        if drained.is_err() {
            let pending = super::AUDIT_BACKLOG - self.audit_backlog.available_permits();
            tracing::error!(pending, "audit records still pending at shutdown were lost");
        }
        let gap = self.audit_lost.swap(0, Ordering::Relaxed);
        if gap == 0 {
            return;
        }
        let marker = NewAuditEvent::lost(gap);
        match tokio::time::timeout_at(until, self.store.record_audit(&marker)).await {
            Ok(Ok(())) => return,
            Ok(Err(error)) => log_error!(
                ERROR,
                error,
                gap,
                "the marker of lost audit records could not be written",
            ),
            Err(elapsed) => log_error!(
                ERROR,
                elapsed,
                gap,
                "writing the marker of lost audit records timed out",
            ),
        }
        self.audit_lost.fetch_add(gap, Ordering::Relaxed);
    }
    /// Counts one refused API request for the `piqueld.access.denials` metric.
    pub(crate) fn count_denial(&self) {
        self.telemetry.count_denial();
    }
    /// Verifies the audit trail's hash chain.
    /// # Errors
    /// Returns storage errors.
    pub async fn verify_audit(
        &self,
    ) -> Result<piqueld_core::audit::AuditVerification, ApplicationError> {
        Ok(self.store.verify_audit().await?)
    }
    /// Lists audited requests, newest first.
    /// # Errors
    /// Returns invalid cursor or storage errors.
    pub async fn audit_events(
        &self,
        filter: &piqueld_core::audit::AuditFilter,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<piqueld_core::audit::AuditEvent>, ApplicationError> {
        Ok(self.store.audit_events(filter, cursor, limit).await?)
    }
    /// Lists retained notification delivery attempts.
    /// # Errors
    /// Returns pagination or storage failures.
    pub async fn notification_deliveries(
        &self,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<NotificationDelivery>, ApplicationError> {
        Ok(self.store.deliveries(cursor, limit).await?)
    }
    /// Lists notification destinations, without URLs.
    /// # Errors
    /// Returns storage failures.
    pub async fn notification_destinations(
        &self,
    ) -> Result<Vec<piqueld_core::observability::NotificationDestination>, ApplicationError> {
        Ok(self.store.notification_destinations().await?)
    }
    /// Creates or replaces a notification destination.
    /// # Errors
    /// Returns refusal, invalid destination, secret storage or storage failures.
    pub async fn put_notification_destination(
        &self,
        author: impl Into<super::Author<'_>>,
        name: &piqueld_core::observability::DestinationName,
        request: piqueld_core::observability::DestinationRequest,
    ) -> Result<piqueld_core::observability::NotificationDestination, ApplicationError> {
        (self.destinations).require_unpinned_where(|names| names.contains(name))?;
        Ok(self
            .store
            .put_notification_destination(author, name, request)
            .await?)
    }
    /// Stores the notification destinations the configuration file
    /// declares, in place of those it declared before. A failure, such as
    /// a lost master key, is logged, and the destinations stored before
    /// stay in use.
    pub(crate) async fn configure_notification_destinations(
        &self,
        config: &piqueld_config::NotificationsConfig,
    ) {
        let destinations = (config.destinations.iter())
            .map(|destination| piqueld_store::ConfiguredDestination {
                name: destination.name.clone(),
                settings: destination.settings.clone(),
                url: zeroize::Zeroizing::new(destination.url.expose().to_owned()),
            })
            .collect();
        if let Err(error) = (self.store)
            .configure_notification_destinations(destinations)
            .await
        {
            log_error!(
                ERROR,
                error,
                "could not store the configured notification destinations"
            );
        }
    }
    /// Deletes a notification destination set through the API, even one a
    /// configured destination takes the place of.
    /// # Errors
    /// Returns refusal, absence or storage failures.
    pub async fn delete_notification_destination(
        &self,
        author: impl Into<super::Author<'_>>,
        name: &piqueld_core::observability::DestinationName,
    ) -> Result<(), ApplicationError> {
        Ok(self
            .store
            .delete_notification_destination(author, name)
            .await?)
    }
    /// Requests another delivery attempt under the current configuration.
    /// # Errors
    /// Returns absent, disabled or invalid delivery errors.
    pub async fn retry_notification(
        &self,
        author: impl Into<super::Author<'_>>,
        id: &str,
    ) -> Result<(), ApplicationError> {
        Ok(self.store.retry_delivery(author, id).await?)
    }
}

/// Credential and network pairs already noted, or being noted, since start,
/// so each is written at most once per run. Pairs whose write fails are
/// forgotten so the next use retries.
#[derive(Default)]
pub(crate) struct KnownAddresses(parking_lot::Mutex<HashSet<(String, IpAddr)>>);

impl KnownAddresses {
    /// Remembers `pair`, returning whether it was new.
    fn insert(&self, pair: &(String, IpAddr)) -> bool {
        let mut known = self.0.lock();
        if known.len() >= 10_000 {
            known.clear();
        }
        known.insert(pair.clone())
    }

    /// Forgets `pair`, so its next use is noted again.
    fn forget(&self, pair: &(String, IpAddr)) {
        let mut known = self.0.lock();
        known.remove(pair);
    }
}

#[cfg(test)]
mod tests;
