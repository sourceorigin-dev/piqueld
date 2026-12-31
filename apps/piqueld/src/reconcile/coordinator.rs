//! The coordinator loop: scans environments, starts their operations and
//! repairs drift.
use super::{
    ActionKind, ApplicationState, Arc, BlockedPlan, CancellationToken, Controller, DockerApi,
    Duration, Notify, Operation, OperationError, OperationKind, OperationState, Plan, PlanRequest,
    StoreError, StoredEnvironment,
};
use futures_util::{FutureExt, StreamExt, future::BoxFuture, stream::FuturesUnordered};
use piqueld_core::{
    EnvironmentId,
    observability::{DeploymentFailure, DiagnosticCode},
    wait,
};
use std::collections::{HashMap, HashSet};
use tracing::Instrument;

/// Result of a discovery pass: whether it was a full scan, and each selected
/// environment with its latest operation.
type Discovered = (bool, Vec<(StoredEnvironment, Operation)>);
/// Application/diagnostic-code pairs already recorded during one discovery pass.
type ScanFailures = Arc<tokio::sync::Mutex<HashSet<(EnvironmentId, String)>>>;
/// Time running operations get on shutdown to record their outcome.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);
/// Longest interval between coordinator ticks, whatever the scan interval.
const MAX_TICK: Duration = Duration::from_secs(1);

impl<D: DockerApi> Controller<D> {
    /// One event loop polls environment futures and discovery concurrently,
    /// each recording its own failures. Full scans run every `interval`, or
    /// every `reconciliation.scan_interval_seconds` in effect when `None`.
    ///
    /// # Panics
    /// Panics if the scan interval is zero.
    ///
    /// # Errors
    /// Store failures are logged and retried. Shutdown cancels running
    /// operations and gives them [`SHUTDOWN_GRACE`] to record their outcome;
    /// health refreshes and discovery are dropped first.
    pub async fn run(
        &self,
        wake: Arc<Notify>,
        interval: Option<Duration>,
        cancellation: CancellationToken,
    ) -> Result<(), StoreError> {
        let interval =
            || interval.unwrap_or_else(|| self.store.settings().reconciliation.scan_interval());
        let mut jobs = FuturesUnordered::new();
        let mut active = HashMap::new();
        let mut health_active = HashSet::new();
        let mut health_jobs = FuturesUnordered::new();
        let mut discovery: Option<BoxFuture<'_, Option<Discovered>>> = None;
        let mut tick = wait::ticks(MAX_TICK.min(interval()));
        let mut last_scan: Option<tokio::time::Instant> = None;
        let mut recovered = false;
        let mut requested = true;
        loop {
            if requested && discovery.is_none() {
                let now = tokio::time::Instant::now();
                let full = last_scan.is_none_or(|last| now >= last + interval());
                if full {
                    last_scan = Some(now);
                }
                discovery = Some(self.discovery_pass(!recovered, full).boxed());
                requested = false;
            }
            let discovered = async {
                match discovery.as_mut() {
                    Some(discovery) => discovery.await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = cancellation.cancelled() => {
                    drop((health_jobs, discovery));
                    Self::finish_on_shutdown(jobs).await;
                    return Ok(());
                }
                () = wake.notified() => requested = true,
                () = self.relink.notified() => {
                    last_scan = None;
                    requested = true;
                }
                _ = tick.tick() => requested = true,
                result = discovered => {
                    discovery = None;
                    if let Some((full, applications)) = result {
                        recovered = true;
                        let failures = ScanFailures::default();
                        for (application, operation) in applications {
                            let id = application.id().clone();
                            if full && health_active.insert(id.clone()) {
                                let span = tracing::debug_span!(
                                    "application_health",
                                    environment_id = %id,
                                    operation_id = %operation.id,
                                    generation = application.application.generation,
                                );
                                let health = self.refresh_health(
                                    id.clone(),
                                    operation.id.clone(),
                                    application.application.generation,
                                    Arc::clone(&failures),
                                );
                                health_jobs.push(health.instrument(span));
                            }
                            if let Some((current, token)) = active.get(&id) {
                                let token: &CancellationToken = token;
                                if current != &operation.id {
                                    token.cancel();
                                }
                                continue;
                            }
                            let token = cancellation.child_token();
                            active.insert(id, (operation.id.clone(), token.clone()));
                            if operation.kind == OperationKind::Delete
                                && operation.state == OperationState::Requested
                                && application
                                    .resolved
                                    .as_ref()
                                    .is_some_and(piqueld_core::ResolvedApplication::has_links)
                            {
                                self.relink.notify_one();
                            }
                            jobs.push(self.scan_job(
                                application,
                                operation,
                                token,
                                Arc::clone(&failures),
                            ));
                        }
                    }
                }
                Some(id) = health_jobs.next(), if !health_jobs.is_empty() => {
                    health_active.remove(&id);
                }
                Some(id) = jobs.next(), if !jobs.is_empty() => {
                    active.remove(&id);
                    requested = true;
                }
            }
        }
    }

    /// Waits up to [`SHUTDOWN_GRACE`] for the running operation `jobs`, whose
    /// tokens shutdown cancelled, to stop at their next cancellation check and
    /// record their outcome; drops the rest.
    async fn finish_on_shutdown(jobs: FuturesUnordered<impl Future<Output = EnvironmentId>>) {
        if tokio::time::timeout(SHUTDOWN_GRACE, jobs.for_each(|_| async {}))
            .await
            .is_err()
        {
            tracing::warn!("operations still running at shutdown were dropped");
        }
    }

    /// Repairs the active target of environment `id`, records its fresh
    /// health and enforces its links, reporting failures as scan
    /// diagnostics. A failed repair must not keep a revoked link open, so
    /// links are enforced regardless. Resolves to `id`.
    async fn refresh_health(
        &self,
        id: EnvironmentId,
        operation_id: String,
        generation: u64,
        failures: ScanFailures,
    ) -> EnvironmentId {
        let maintained = self.maintain_active(&id, &operation_id).await;
        let reported = async {
            let observed = self.docker.observe(&id).await?;
            self.store.record_health(&operation_id, &observed).await?;
            self.enforce_grants(&id, &operation_id, &observed).await
        }
        .await;
        for error in [maintained.err(), reported.err()].into_iter().flatten() {
            if let Err(report_error) = self
                .record_scan_diagnostic(&id, &error.diagnostic(), &failures)
                .await
            {
                log_error!(
                    ERROR,
                    report_error,
                    environment_id = %id,
                    "health diagnostic could not be persisted",
                );
            }
            log_error!(WARN, error, environment_id = %id, operation_id = %operation_id, generation, "health reporting failed");
        }
        id
    }

    /// Scans `application` and its discovered `operation` until `token`
    /// cancels it, reporting a journal failure as a diagnostic, then asks the
    /// environments it links to to replan when its links changed. Resolves to
    /// the environment's ID.
    async fn scan_job(
        &self,
        application: StoredEnvironment,
        operation: Operation,
        token: CancellationToken,
        failures: ScanFailures,
    ) -> EnvironmentId {
        if let Err(error) =
            Box::pin(self.scan_application(&application, &operation, &token, &failures)).await
        {
            let failure = OperationError::Journal(error);
            self.store
                .report_diagnostic(&failure.diagnostic(), Some(application.id()))
                .await;
        }
        if self.relinked(&application).await {
            self.relink.notify_one();
        }
        application.id().clone()
    }

    /// Whether the exports or imports `before` deployed changed since, so the
    /// environments it links to must replan now rather than at the next full
    /// scan. Read failures count as unchanged; the next full scan replans anyway.
    async fn relinked(&self, before: &StoredEnvironment) -> bool {
        let links = |target: Option<&piqueld_core::ResolvedApplication>| {
            target.map(|target| (target.exports.clone(), target.imports.clone()))
        };
        self.store
            .get(before.id())
            .await
            .is_ok_and(|after| links(after.resolved.as_ref()) != links(before.resolved.as_ref()))
    }

    /// Recovers interrupted work on the first pass, prunes history on full
    /// scans, and finds environments to process. Failures are reported here.
    async fn discovery_pass(&self, recover: bool, full: bool) -> Option<Discovered> {
        let result = async {
            if recover {
                self.store.recover_interrupted().await?;
                self.store.recover_builds().await?;
            }
            if full {
                self.prune_history().await?;
            }
            self.discover(full).await
        }
        .await;
        match result {
            Ok(applications) => Some((full, applications)),
            Err(error) => {
                let failure = OperationError::Journal(error);
                self.store
                    .report_diagnostic(&failure.diagnostic(), None)
                    .await;
                None
            }
        }
    }

    /// Selects the environments needing work among all of them. A full scan
    /// selects every environment with an operation; otherwise only requested,
    /// cleanly running, or retry-due operations are selected. Reads every
    /// latest operation at once, as discovery runs every second.
    async fn discover(
        &self,
        full: bool,
    ) -> Result<Vec<(StoredEnvironment, Operation)>, StoreError> {
        let mut latest = self.store.latest_operations().await?;
        let mut applications = Vec::new();
        for app in self.store.every_environment().await? {
            if let Some(operation) = latest.remove(app.id())
                && (full
                    || operation.state == OperationState::Requested
                    || (operation.state == OperationState::Running
                        && operation.error_code.is_none())
                    || Self::retry_due(&operation))
            {
                applications.push((app, operation));
            }
        }
        Ok(applications)
    }

    /// Runs one concurrent observation/reconciliation pass, also used by runtime
    /// tests. Each environment then enforces its links and telemetry socket,
    /// as full scans do.
    ///
    /// # Errors
    /// Returns a store error if environments cannot be discovered or processed.
    pub async fn scan(&self, cancellation: &CancellationToken) -> Result<(), StoreError> {
        let applications = self.discover(true).await?;
        let mut jobs = FuturesUnordered::new();
        let failures = ScanFailures::default();
        for (application, operation) in applications {
            let scan_failures = Arc::clone(&failures);
            jobs.push(async move {
                Box::pin(self.scan_application(
                    &application,
                    &operation,
                    cancellation,
                    &scan_failures,
                ))
                .await?;
                let enforced = async {
                    let observed = self.docker.observe(application.id()).await?;
                    self.enforce_grants(application.id(), &operation.id, &observed)
                        .await
                }
                .await;
                match enforced {
                    Ok(()) => Ok(()),
                    Err(OperationError::Journal(error)) => Err(error),
                    Err(error) => {
                        self.record_scan_diagnostic(
                            application.id(),
                            &error.diagnostic(),
                            &scan_failures,
                        )
                        .await
                    }
                }
            });
        }
        while let Some(result) = jobs.next().await {
            result?;
        }
        Ok(())
    }

    /// Whether a transiently failed operation has waited out its backoff.
    /// Only codes diagnostic policy marks retryable qualify; the delay doubles
    /// per consecutive failure from 5s and is capped at 60s.
    ///
    /// ```text
    /// failures: 1   2    3    4    5+
    /// delay:    5s  10s  20s  40s  60s
    /// ```
    fn retry_due(operation: &Operation) -> bool {
        operation
            .retry_at_ms()
            .is_some_and(|at| piqueld_store::wall_time_ms() >= at)
    }

    /// The classification of the operation's recorded failure, if any.
    fn failure(operation: &Operation) -> Option<DiagnosticCode> {
        DiagnosticCode::parse(operation.error_code.as_deref()?)
    }

    /// Whether a failed job ended the operation's deployment before promotion.
    fn job_failed(operation: &Operation) -> bool {
        Self::failure(operation).and_then(DiagnosticCode::deployment_failure)
            == Some(DeploymentFailure::Job)
    }

    /// Whether a failure persists even when services match the target: ingress
    /// still awaits publication, or a failed job ended the deployment before
    /// promotion.
    fn failure_outlives_converged_plan(operation: &Operation) -> bool {
        Self::job_failed(operation)
            || Self::failure(operation) == Some(DiagnosticCode::IngressUnavailable)
    }

    /// Retries pending cleanup before processing `operation`, the latest
    /// operation discovery found for the environment. Cleanup alone never
    /// reopens a terminal job failure. Normal execution still runs when due,
    /// enforcing its backoff and cleanup fence.
    #[tracing::instrument(skip_all, fields(environment_id = %application.id(), operation_id = %operation.id, generation = application.application.generation))]
    async fn scan_application(
        &self,
        application: &StoredEnvironment,
        operation: &Operation,
        cancellation: &CancellationToken,
        failures: &ScanFailures,
    ) -> Result<(), StoreError> {
        if let Err(error) = self.retry_job_cleanup(application.id()).await {
            self.record_scan_diagnostic(application.id(), &error.diagnostic(), failures)
                .await?;
        }
        self.scan_latest_operation(application, operation, cancellation, failures)
            .await
    }

    /// Processes `discovered`, the operation discovery found, never one
    /// requested since: its state is read again first, and every transition
    /// rechecks that it is still the latest, so a superseded one changes nothing.
    ///
    /// 1. Repairs drift in the active target while a newer target is unpromoted.
    /// 2. Runs requested, cleanly running, or retry-due operations.
    /// 3. Otherwise plans the latest target against fresh observations: blocked
    ///    plans degrade the environment, converged plans mark it ready, and drift
    ///    after success (or a cleared permanent blocker) reopens the operation.
    ///
    /// Observation failures are recorded as deduplicated diagnostics, not errors.
    async fn scan_latest_operation(
        &self,
        application: &StoredEnvironment,
        discovered: &Operation,
        cancellation: &CancellationToken,
        failures: &ScanFailures,
    ) -> Result<(), StoreError> {
        let latest = &match self.store.operation(&discovered.id).await {
            Err(StoreError::NotFound) => return Ok(()),
            operation => operation?,
        };
        self.repair_before_execution(application, &latest.id, failures)
            .await?;
        let running = latest.state == OperationState::Running;
        if latest.state == OperationState::Requested
            || (running && (latest.error_code.is_none() || Self::retry_due(latest)))
        {
            return Box::pin(self.run_operation(latest, cancellation)).await;
        }
        if Self::retry_due(latest) {
            return self.rerun(latest, cancellation).await;
        }
        let application = self.store.get(application.id()).await?;
        let observed = match self.docker.observe(application.id()).await {
            Ok(observed) => observed,
            Err(error) => {
                self.record_scan_diagnostic(
                    application.id(),
                    &OperationError::from(error).diagnostic(),
                    failures,
                )
                .await?;
                return Ok(());
            }
        };
        let prepared = self.store.prepared_target(&latest.id).await?;
        let target = prepared.as_ref().or(application.resolved.as_ref());
        let request = if application.delete_intent() {
            self.delete_request(application.id())
        } else if let Some(target) = target {
            let stopped = self.store.is_stopped(application.id()).await?;
            PlanRequest::Reconcile {
                desired: self.runtime_target(target, &[], &observed, stopped).await?,
            }
        } else {
            return Ok(());
        };
        let plan = Plan::from_request(&request, &observed);
        if plan.is_blocked() {
            self.store
                .set_status_for_operation(
                    &latest.id,
                    ApplicationState::Degraded,
                    Some(&BlockedPlan::of(&plan).error().message()),
                )
                .await?;
            return Ok(());
        }
        if prepared.is_none() && !application.delete_intent() {
            return Ok(());
        }
        if (latest.state == OperationState::Succeeded && plan.requires_execution())
            || latest.was_blocked()
        {
            if running {
                return Box::pin(self.run_operation(latest, cancellation)).await;
            }
            return self.rerun(latest, cancellation).await;
        }
        if !plan.requires_execution()
            && !application.delete_intent()
            && !Self::failure_outlives_converged_plan(latest)
        {
            self.store
                .set_status_for_operation(&latest.id, ApplicationState::Ready, None)
                .await?;
        }
        Ok(())
    }

    /// Requests the finished `operation` again and runs it, unless a newer
    /// one replaced it.
    async fn rerun(
        &self,
        operation: &Operation,
        cancellation: &CancellationToken,
    ) -> Result<(), StoreError> {
        let requested = self
            .store
            .request_reconcile(&operation.environment_id, &operation.id)
            .await?;
        match requested {
            Some(operation) => Box::pin(self.run_operation(&operation, cancellation)).await,
            None => Ok(()),
        }
    }

    /// Runs `maintain_active`, recording non-journal failures as scan diagnostics so
    /// a failed repair never prevents the latest operation from executing.
    async fn repair_before_execution(
        &self,
        application: &StoredEnvironment,
        operation_id: &str,
        failures: &ScanFailures,
    ) -> Result<(), StoreError> {
        if let Err(error) = self.maintain_active(application.id(), operation_id).await {
            if let OperationError::Journal(error) = error {
                return Err(error);
            }
            self.record_scan_diagnostic(application.id(), &error.diagnostic(), failures)
                .await?;
            log_error!(WARN, error, "active target repair failed");
        }
        Ok(())
    }

    /// Targets whose job prerequisites and stopped services repair must
    /// preserve. Includes the pending run of each operation awaiting cleanup,
    /// even when the latest operation has no prepared target yet.
    pub(super) async fn protected_targets(
        &self,
        operation: &Operation,
        observed: &piqueld_core::ObservedApplication,
    ) -> Result<Vec<piqueld_core::ResolvedApplication>, StoreError> {
        let mut targets = Vec::new();
        if let Some(prepared) = self.store.prepared_target(&operation.id).await?
            && operation.state != OperationState::Cancelled
            && !Self::job_failed(operation)
            && !(operation.state == OperationState::Failed
                && self.conflict_blocks(operation, &prepared, observed).await?)
        {
            targets.push(prepared);
        }
        let rolling_out = !targets.is_empty();
        for id in self
            .store
            .pending_job_cleanup(&operation.environment_id)
            .await?
        {
            if !(rolling_out && id == operation.id)
                && let Some((pending, _)) = self.store.job_cleanup_target(&id).await?
            {
                targets.push(pending);
            }
        }
        Ok(targets)
    }

    /// Whether `operation` is waiting for a start or a conflict prevents
    /// planning `target` against `observed`. Restoring the active target
    /// can clear a failed service update.
    async fn conflict_blocks(
        &self,
        operation: &Operation,
        target: &piqueld_core::ResolvedApplication,
        observed: &piqueld_core::ObservedApplication,
    ) -> Result<bool, StoreError> {
        let stopped = self.store.is_stopped(&target.id).await?;
        if stopped && operation.blocked_deployment() {
            return Ok(true);
        }
        let desired = self.runtime_target(target, &[], observed, stopped).await?;
        let plan = Plan::from_request(&PlanRequest::Reconcile { desired }, observed);
        Ok(plan.is_blocked()
            && !matches!(BlockedPlan::of(&plan), BlockedPlan::ServiceUpdateFailed(_)))
    }

    /// Records a diagnostic at most once per environment and code within a pass.
    /// A health job and reconciliation can observe the same failure concurrently;
    /// the lock is held across the write so only one of them records it.
    async fn record_scan_diagnostic(
        &self,
        application: &EnvironmentId,
        diagnostic: &piqueld_core::observability::Diagnostic,
        failures: &ScanFailures,
    ) -> Result<(), StoreError> {
        let key = (application.clone(), diagnostic.code.clone());
        let mut recorded = failures.lock().await;
        if recorded.contains(&key) {
            return Ok(());
        }
        self.store
            .record_diagnostic(
                diagnostic,
                None,
                Some(application),
                piqueld_store::Attribution::default(),
            )
            .await?;
        recorded.insert(key);
        Ok(())
    }

    /// Keeps the currently active (published) target healthy while the latest
    /// operation has not been promoted.
    ///
    /// Applies at most `Plan::next_repair` per call (see `repair_once`),
    /// except in a stopped environment, whose services scale down without
    /// waiting, so it applies repairs until one would have to wait. Skips
    /// deletions and promoted operations. After a stopped deployment
    /// ends, scales down existing services and removes obsolete
    /// prerequisites without waiting for absent services to return.
    async fn maintain_active(
        &self,
        id: &EnvironmentId,
        operation_id: &str,
    ) -> Result<(), OperationError> {
        let operation = self.store.operation(operation_id).await?;
        if operation.kind == OperationKind::Delete || self.store.is_promoted(operation_id).await? {
            return Ok(());
        }
        let app = self.store.get(id).await?;
        let stopped = app.environment.stopped();
        let stopping = stopped && operation.state.terminal();
        let target = app.resolved.as_ref();
        if target.is_none() && !stopping {
            return Ok(());
        }
        let mut bound = target.map_or(0, |target| {
            target.services.len() + target.networks.len() + 1
        });
        if stopping {
            let observed = self.docker.observe(id).await?;
            if !observed
                .services
                .iter()
                .any(|service| service.is_owned_by(self.store.instance_id(), id))
            {
                return Ok(());
            }
            bound += observed.services.len() + observed.networks.len();
        }
        for _ in 0..bound {
            if !self.repair_once(id, operation_id, target, stopped).await? || !stopped {
                break;
            }
        }
        Ok(())
    }

    /// Applies one repair toward `target` under the mutation lock and records
    /// it in the journal. Returns whether it applied a repair. Skips stale
    /// operations. Preserves resources needed by pending jobs, route cutover
    /// or a deployment that can still roll out.
    /// Never restores services stopped by successful jobs before the next
    /// promotion. When stopped, removes obsolete owned services before
    /// checking the remaining plan for blockers or convergence.
    async fn repair_once(
        &self,
        id: &EnvironmentId,
        operation_id: &str,
        target: Option<&piqueld_core::ResolvedApplication>,
        stopped: bool,
    ) -> Result<bool, OperationError> {
        let accepted_routes = self.store.applied_routes(id).await?;
        let mut observed = self.docker.observe(id).await?;
        let _guard = self.mutations.lock().await;
        if self
            .store
            .latest_operation_for_environment(id)
            .await?
            .is_none_or(|op| op.id != operation_id)
            || self.store.is_promoted(operation_id).await?
            || self.store.is_stopped(id).await? != stopped
        {
            return Ok(false);
        }
        let protected = self
            .protected_targets(&self.store.operation(operation_id).await?, &observed)
            .await?;
        let migrated = self.store.migrations_since_promotion(id).await?;
        let keep = |service: &piqueld_core::DesiredService| !service.stopped_by(&migrated);
        let can_remove =
            accepted_routes.is_empty() || target.is_some_and(|app| app.routes == accepted_routes);
        let prerequisites = protected
            .iter()
            .flat_map(piqueld_core::ResolvedApplication::job_prerequisites)
            .collect::<std::collections::BTreeSet<_>>();
        if stopped
            && can_remove
            && let Some(service) = observed.services.iter().find(|found| {
                found.is_owned_by(self.store.instance_id(), id)
                    && !prerequisites.contains(found.name.as_str())
                    && !target.is_some_and(|app| {
                        app.services
                            .iter()
                            .any(|service| service.name.as_str() == found.name && keep(service))
                    })
            })
        {
            let action = ActionKind::RemoveService {
                name: service.name.clone(),
            };
            return self.apply_repair(id, operation_id, &action).await;
        }
        let Some(target) = target else {
            return Ok(false);
        };
        let mut desired = self
            .runtime_target(target, &accepted_routes, &observed, stopped)
            .await?;
        desired.services.retain(keep);
        if stopped {
            desired.services.retain_mut(|service| {
                let Some(found) = observed.services.iter().find(|found| {
                    found.name == service.name.as_str()
                        && found.is_owned_by(self.store.instance_id(), id)
                }) else {
                    return false;
                };
                service
                    .mounts
                    .retain(|mount| found.mounts.contains(&mount.into()));
                service.networks.retain(|network| {
                    found
                        .networks
                        .iter()
                        .any(|attachment| attachment.network == network.as_str())
                });
                true
            });
        }
        if stopped || desired.services.len() != target.services.len() {
            desired.networks.retain(|network| {
                if desired
                    .services
                    .iter()
                    .any(|service| service.networks.contains(&network.name))
                {
                    return true;
                }
                observed
                    .networks
                    .retain(|found| found.name != network.name.as_str());
                false
            });
            desired.volumes.retain(|volume| {
                desired.services.iter().any(|service| {
                    service
                        .mounts
                        .iter()
                        .any(|mount| mount.volume_name == volume.name)
                })
            });
        }
        let mut plan = Plan::from_request(&PlanRequest::Reconcile { desired }, &observed);
        if plan.is_blocked() {
            return Ok(false);
        }
        for prepared in protected {
            let prepared = self
                .runtime_target(&prepared, &accepted_routes, &observed, false)
                .await?;
            plan.preserve_job_prerequisites(&prepared, &observed);
        }
        let Some(action) = plan.next_repair() else {
            return Ok(false);
        };
        if action.kind.destructive() && !can_remove {
            return Ok(false);
        }
        self.apply_repair(id, operation_id, &action.kind).await
    }

    /// Journals and applies one repair under the caller's mutation lock.
    async fn apply_repair(
        &self,
        id: &EnvironmentId,
        operation_id: &str,
        action: &ActionKind,
    ) -> Result<bool, OperationError> {
        let ownership = self.ownership_labels(id);
        let journal = self
            .store
            .begin_action(
                Some(operation_id),
                action.phase(),
                Some(action.resource_name()),
            )
            .await?;
        let result = async {
            let secrets = self.service_secrets(action.secrets(), &ownership).await?;
            self.request_once(&journal, async {
                Ok(self.mutate_action(action, &ownership, &secrets).await?)
            })
            .await
        }
        .await;
        self.close_action(&journal, result).await.map(|()| true)
    }

    /// Prunes daemon events, the audit trail, receipts, expired auth state,
    /// build logs, traffic counts, and local snapshots no preview uses, plus
    /// deployment history, finished operations and events beyond their
    /// retention windows. A zero-day window disables pruning. Then removes
    /// the secret versions nothing can mount any more, including those this
    /// pass's history pruning just released (see `collect_secret_versions`),
    /// and refreshes the query planner's statistics.
    async fn prune_history(&self) -> Result<(), StoreError> {
        let retention = self.store.settings().retention;
        let (operation_days, event_days) =
            (retention.finished_operation_days, retention.event_days);
        self.store.prune_daemon_events().await?;
        self.store.prune_audit().await?;
        self.store.prune_receipts().await?;
        self.store.prune_auth().await?;
        self.store.prune_build_logs().await?;
        self.store.prune_traffic().await?;
        self.sources.prune_snapshots(&self.store).await?;
        self.store.prune_deployment_history().await?;
        let now = piqueld_store::wall_time_ms();
        let cutoff = |days: u64| {
            now.saturating_sub_unsigned(days.saturating_mul(86_400_000))
                .max(0)
        };
        if operation_days > 0 {
            self.store
                .prune_finished_operations(cutoff(operation_days))
                .await?;
        }
        if event_days > 0 {
            self.store.prune_events(cutoff(event_days)).await?;
        }
        self.collect_secret_versions().await?;
        self.store.optimize().await
    }

    /// Removes the Docker secrets of the secret versions nothing can mount
    /// any more (see `Store::unused_secret_versions`), one journaled
    /// `remove_secrets` action per environment, then the records of
    /// those Docker removed. A secret a service still mounts, which Swarm
    /// refuses to remove, is skipped and kept, with its record, until a
    /// later pass finds it unmounted; any other failure fails that
    /// environment's action and keeps all its records for the next pass. It
    /// runs in the discovery pass, so a slow engine delays discovery by up to
    /// the removal's request timeout for each environment with unused
    /// versions.
    async fn collect_secret_versions(&self) -> Result<(), StoreError> {
        for (environment, names) in self.store.unused_secret_versions().await? {
            let journal = self
                .store
                .begin_application_action(
                    piqueld_store::Attribution::default(),
                    &environment,
                    piqueld_core::Phase::RemoveSecrets,
                    None,
                )
                .await?;
            let ownership = self.ownership_labels(&environment);
            let removed = self
                .request_once(&journal, async {
                    Ok(self
                        .docker
                        .remove_unused_secrets(&names, &ownership)
                        .await?)
                })
                .await;
            self.record_outcome(&journal, &removed).await?;
            if let Ok(removed) = removed {
                for name in names.iter().filter(|name| !removed.contains(name)) {
                    tracing::debug!(%environment, secret = %name, "unused secret version still mounted; kept");
                }
                self.store
                    .forget_secret_versions(&environment, &removed)
                    .await?;
            }
        }
        self.store.forget_uncopied_secret_versions().await
    }
}
