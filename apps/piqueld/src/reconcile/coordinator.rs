//! The coordinator loop: scans environments, starts their operations and
//! repairs drift.
use super::{
    ApplicationState, Arc, BlockedPlan, CancellationToken, Controller, DockerApi, Duration, Notify,
    Operation, OperationError, OperationKind, OperationState, Plan, PlanRequest, StoreError,
    StoredEnvironment,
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
    /// Polls environment futures and discovery concurrently. Full scans run
    /// every `interval`, or every `reconciliation.scan_interval_seconds` when
    /// `None`. What a full scan skips as still running is redone once it
    /// ends, and an environment that withdrew a port is scanned again.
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
        let mut rescan = HashSet::new();
        let mut health_active = HashSet::new();
        let mut health_skipped = HashMap::new();
        let health = |id: EnvironmentId, operation_id: String, generation: u64, failures| {
            let span = tracing::debug_span!(
                "application_health",
                environment_id = %id,
                operation_id = %operation_id,
                generation,
            );
            self.refresh_health(id, operation_id, generation, failures)
                .instrument(span)
        };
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
                discovery = Some(
                    self.discovery_pass(!recovered, full, rescan.clone())
                        .boxed(),
                );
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
                            let generation = application.application.generation;
                            if full && !health_active.insert(id.clone()) {
                                health_skipped.insert(
                                    id.clone(),
                                    (operation.id.clone(), generation, Arc::clone(&failures)),
                                );
                            } else if full {
                                health_jobs.push(health(
                                    id.clone(),
                                    operation.id.clone(),
                                    generation,
                                    Arc::clone(&failures),
                                ));
                            }
                            if let Some((current, token)) = active.get(&id) {
                                let token: &CancellationToken = token;
                                if current != &operation.id {
                                    token.cancel();
                                } else if full && operation.kind != OperationKind::Delete {
                                    rescan.insert(id);
                                }
                                continue;
                            }
                            rescan.remove(&id);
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
                Some((id, withdrew)) = health_jobs.next(), if !health_jobs.is_empty() => {
                    if withdrew {
                        rescan.insert(id.clone());
                        requested = true;
                    }
                    match health_skipped.remove(&id) {
                        Some((operation_id, generation, failures)) => health_jobs.push(health(
                            id,
                            operation_id,
                            generation,
                            failures,
                        )),
                        None => {
                            health_active.remove(&id);
                        }
                    }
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
    /// health and enforces its links, host ports and telemetry socket,
    /// reporting failures as scan diagnostics. A failed repair must not keep
    /// a revoked grant open, so they are enforced regardless. Resolves to
    /// `id` and whether a host port was withdrawn.
    async fn refresh_health(
        &self,
        id: EnvironmentId,
        operation_id: String,
        generation: u64,
        failures: ScanFailures,
    ) -> (EnvironmentId, bool) {
        let maintained = self
            .maintain_active(&id, &operation_id, RepairPass::Health)
            .await;
        let mut withdrew = false;
        let reported = async {
            let observed = self.docker.observe(&id).await?;
            self.store.record_health(&operation_id, &observed).await?;
            let (withdrawn, enforced) = self.enforce_grants(&id, &operation_id, &observed).await;
            withdrew = withdrawn;
            enforced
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
        (id, withdrew)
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
    /// scans, and finds environments to process, `rescan` among them.
    /// Failures are reported here.
    async fn discovery_pass(
        &self,
        recover: bool,
        full: bool,
        rescan: HashSet<EnvironmentId>,
    ) -> Option<Discovered> {
        let result = async {
            if recover {
                self.store.recover_interrupted().await?;
                self.store.recover_builds().await?;
            }
            if full {
                self.prune_history().await?;
            }
            self.discover(full, &rescan).await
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
    /// selects every environment with an operation; otherwise only those in
    /// `rescan` and requested, cleanly running, or retry-due operations are
    /// selected. Reads every latest operation at once, as discovery runs
    /// every second.
    async fn discover(
        &self,
        full: bool,
        rescan: &HashSet<EnvironmentId>,
    ) -> Result<Vec<(StoredEnvironment, Operation)>, StoreError> {
        let mut latest = self.store.latest_operations().await?;
        let mut applications = Vec::new();
        for app in self.store.every_environment().await? {
            if let Some(operation) = latest.remove(app.id())
                && (full
                    || rescan.contains(app.id())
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
    /// tests. Each environment then enforces its links, host ports and
    /// telemetry socket, as full scans do.
    ///
    /// # Errors
    /// Returns a store error if environments cannot be discovered or processed.
    pub async fn scan(&self, cancellation: &CancellationToken) -> Result<(), StoreError> {
        let applications = self.discover(true, &HashSet::new()).await?;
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
                        .1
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

    /// Processes `discovered`, the operation discovery found, rereading its
    /// state; every transition rechecks that it is still the latest.
    ///
    /// 1. Repairs drift in the active target while a newer target is unpromoted.
    /// 2. Runs requested, cleanly running, or retry-due operations.
    /// 3. Otherwise plans the latest target against fresh observations: blocked
    ///    plans degrade the environment, converged plans mark it ready, and drift
    ///    after success, a cleared permanent blocker, or a freed host port
    ///    reopens it; while stopped, a busy-port failure reopens only if promoted.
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
            if let Some(operation) = self
                .store
                .request_reconcile(
                    application.id(),
                    &latest.id,
                    piqueld_store::WhileStopped::Reopen,
                )
                .await?
            {
                Box::pin(self.run_operation(&operation, cancellation)).await?;
            }
            return Ok(());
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
        let stopped = self.store.is_stopped(application.id()).await?;
        let request = if application.delete_intent() {
            self.delete_request(application.id())
        } else if let Some(target) = target {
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
        if Self::failure(latest) == Some(DiagnosticCode::PortInUse)
            && !application.delete_intent()
            && if stopped {
                !self.store.is_promoted(&latest.id).await?
            } else {
                Box::pin(self.check_ports(&plan, &observed))
                    .await
                    .is_err_and(|error| error.diagnostic_code() == DiagnosticCode::PortInUse)
            }
        {
            return Ok(());
        }
        if !plan.requires_execution()
            && !application.delete_intent()
            && !Self::failure_outlives_converged_plan(latest)
        {
            self.store
                .set_status_for_operation(&latest.id, ApplicationState::Ready, None)
                .await?;
        }
        let was_blocked = matches!(
            Self::failure(latest),
            Some(
                DiagnosticCode::OwnershipConflict
                    | DiagnosticCode::DockerConfigurationConflict
                    | DiagnosticCode::ServiceUpdateFailed
                    | DiagnosticCode::PortInUse
                    | DiagnosticCode::PlanBlocked
            )
        );
        if (latest.state == OperationState::Succeeded && plan.requires_execution()) || was_blocked {
            if running {
                return Box::pin(self.run_operation(latest, cancellation)).await;
            }
            let while_stopped = if Self::failure(latest) == Some(DiagnosticCode::PortInUse) {
                piqueld_store::WhileStopped::Wait
            } else {
                piqueld_store::WhileStopped::Reopen
            };
            if let Some(operation) = self
                .store
                .request_reconcile(application.id(), &latest.id, while_stopped)
                .await?
            {
                Box::pin(self.run_operation(&operation, cancellation)).await?;
            }
        }
        Ok(())
    }

    /// Runs `maintain_active`, recording non-journal failures as scan diagnostics so
    /// a failed repair never prevents the latest operation from executing.
    async fn repair_before_execution(
        &self,
        application: &StoredEnvironment,
        operation_id: &str,
        failures: &ScanFailures,
    ) -> Result<(), StoreError> {
        if let Err(error) = self
            .maintain_active(application.id(), operation_id, RepairPass::BeforeExecution)
            .await
        {
            if let OperationError::Journal(error) = error {
                return Err(error);
            }
            self.record_scan_diagnostic(application.id(), &error.diagnostic(), failures)
                .await?;
            log_error!(WARN, error, "active target repair failed");
        }
        Ok(())
    }

    /// The prepared target the unpromoted operation may still roll out, if
    /// any, as `observed` shows the runtime. A failed job or a cancellation
    /// ends the deployment once no job container can still be running, and so
    /// does a failure a host port in use causes, or one whose own plan a
    /// conflict only an operator resolves blocks. Unless `stopped`, the state
    /// the caller plans the environment in, a deployment whose job that stops
    /// services succeeded stays until it continues, as those services would
    /// run against data in the new format.
    /// Other failures are retried, so restoring the active target meanwhile
    /// would only churn their prerequisites.
    pub(super) async fn rolling_out(
        &self,
        operation: &Operation,
        observed: &piqueld_core::ObservedApplication,
        stopped: bool,
    ) -> Result<Option<piqueld_core::ResolvedApplication>, StoreError> {
        let Some(prepared) = self.store.prepared_target(&operation.id).await? else {
            return Ok(None);
        };
        let ended = operation.state == OperationState::Cancelled
            || Self::job_failed(operation)
            || (operation.state == OperationState::Failed
                && (Self::failure(operation) == Some(DiagnosticCode::PortInUse)
                    || self.conflict_blocks(&prepared, observed, stopped).await?)
                && (stopped || !self.migrated_while_stopped(operation, &prepared).await?));
        let stopping = ended
            && !self
                .store
                .pending_job_cleanup(&operation.environment_id)
                .await?
                .is_empty();
        Ok((!ended || stopping).then_some(prepared))
    }

    /// Whether a job of `operation`, which prepared `target`, that stops
    /// services succeeded, so what they use is in its new format.
    async fn migrated_while_stopped(
        &self,
        operation: &Operation,
        target: &piqueld_core::ResolvedApplication,
    ) -> Result<bool, StoreError> {
        let succeeded = self.store.succeeded_jobs(&operation.id).await?;
        Ok(target
            .jobs
            .iter()
            .any(|job| job.stops_services() && succeeded.contains(job.logical_name.as_str())))
    }

    /// Whether a conflict blocks planning `target` against `observed`, as
    /// `stopped` or running: one only an operator resolves, unlike a failed
    /// service update, which restoring the active target would clear.
    async fn conflict_blocks(
        &self,
        target: &piqueld_core::ResolvedApplication,
        observed: &piqueld_core::ObservedApplication,
        stopped: bool,
    ) -> Result<bool, StoreError> {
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
    /// Applies `Plan::next_repair` (see `repair_once`) as `pass` says, until
    /// a repair would have to wait or none is left, at most once per service
    /// and network of the active and prepared targets. Skips deletions and
    /// promoted operations.
    async fn maintain_active(
        &self,
        id: &EnvironmentId,
        operation_id: &str,
        pass: RepairPass,
    ) -> Result<(), OperationError> {
        let operation = self.store.operation(operation_id).await?;
        if operation.kind == OperationKind::Delete || self.store.is_promoted(operation_id).await? {
            return Ok(());
        }
        let app = self.store.get(id).await?;
        let Some(target) = app.resolved else {
            return Ok(());
        };
        let prepared = self.store.prepared_target(operation_id).await?;
        let bound = [Some(&target), prepared.as_ref()]
            .into_iter()
            .flatten()
            .map(|target| target.services.len() + target.networks.len())
            .sum::<usize>()
            + 1;
        for _ in 0..bound {
            if !self.repair_once(id, operation_id, &target).await?
                || (pass == RepairPass::BeforeExecution && !self.store.is_stopped(id).await?)
            {
                break;
            }
        }
        Ok(())
    }

    /// Applies `Plan::next_repair` toward `target`, the active target, under
    /// the global mutation lock and in its own journal entry, and returns
    /// whether it did. Skips blocked plans, operations no longer the latest
    /// or promoted since, environments stopped or started since, and
    /// removals that would drop resources still
    /// referenced by routes awaiting cutover. While the deployment may still
    /// roll out, prepared job prerequisites and services stopped for a job
    /// are left to it; once it has ended, repair restores them.
    async fn repair_once(
        &self,
        id: &EnvironmentId,
        operation_id: &str,
        target: &piqueld_core::ResolvedApplication,
    ) -> Result<bool, OperationError> {
        let accepted_routes = self.store.applied_routes(id).await?;
        let observed = self.docker.observe(id).await?;
        let stopped = self.store.is_stopped(id).await?;
        let desired = self
            .runtime_target(target, &accepted_routes, &observed, stopped)
            .await?;
        let mut plan = Plan::from_request(&PlanRequest::Reconcile { desired }, &observed);
        if plan.is_blocked() {
            return Ok(false);
        }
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
        if let Some(prepared) = self
            .rolling_out(
                &self.store.operation(operation_id).await?,
                &observed,
                stopped,
            )
            .await?
        {
            let prepared = self
                .runtime_target(&prepared, &accepted_routes, &observed, false)
                .await?;
            plan.preserve_job_prerequisites(&prepared, &observed);
        }
        let Some(action) = plan.next_repair() else {
            return Ok(false);
        };
        if action.kind.destructive()
            && !accepted_routes.is_empty()
            && target.routes != accepted_routes
        {
            return Ok(false);
        }
        let ownership = self.ownership_labels(id);
        let journal = self
            .store
            .begin_action(
                Some(operation_id),
                action.kind.phase(),
                Some(action.kind.resource_name()),
            )
            .await?;
        let result = async {
            let secrets = self
                .service_secrets(action.kind.secrets(), &ownership)
                .await?;
            let granted = self.store.granted_ports(id).await?;
            self.request_once(&journal, async {
                Ok(self
                    .mutate_action(&action.kind, &ownership, &secrets, &granted)
                    .await?)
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
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let cutoff = |days| {
            i64::try_from(now.saturating_sub(u128::from(days) * 86_400_000)).unwrap_or(i64::MAX)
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

/// How many repairs `Controller::maintain_active` applies to the active target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RepairPass {
    /// A health refresh: every repair until one would have to wait.
    Health,
    /// Before the latest operation runs: one repair, or every repair until
    /// one would have to wait while the environment is stopped.
    BeforeExecution,
}
