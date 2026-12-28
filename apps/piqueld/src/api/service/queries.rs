//! Application and environment queries and previews shared by every transport.
use super::views::{detail_diagnostics, observed_view};
use super::{ApplicationError, ApplicationService, BoundaryError};
use piqueld_core::{
    ApplicationId, EnvironmentId, NormalizedApplication, ObservedApplication, Plan, PlanRequest,
    ResolutionSet,
    access::{AppPermission, Grants, Scope, Target},
    api::{
        ApplicationSummary, ApplicationView, DiagnosticView, EnvironmentDetailView,
        EnvironmentStatusView, EnvironmentView, MAX_PAGE_SIZE, ManifestChange, Page, PlanView,
        RouteUrl, RuntimeCoverage, ServiceRolloutView,
    },
    manifest::{
        ApplicationTemplate, Declaration, RenderContext, RenderTarget, Rendering,
        RepositoryManifest, Rollback, ValidatedTemplate,
    },
};
use piqueld_store::{StoreError, StoredApplication, StoredEnvironment};

impl ApplicationService {
    /// Summarizes the applications in `visible` and their active changes.
    /// # Errors
    /// Returns storage errors.
    pub async fn overview(
        &self,
        visible: &Scope,
    ) -> Result<piqueld_core::api::Overview, ApplicationError> {
        Ok(self.store.overview(visible).await?)
    }

    /// Lists saved application summaries and their environments without
    /// observing the runtime, only the one named `name` when it is given.
    /// # Errors
    /// Returns invalid pagination or storage errors.
    pub async fn applications(
        &self,
        visible: &Scope,
        name: Option<&str>,
        cursor: Option<&str>,
        limit: Option<u16>,
    ) -> Result<Page<ApplicationSummary>, ApplicationError> {
        let limit = limit.unwrap_or(MAX_PAGE_SIZE);
        if !(1..=MAX_PAGE_SIZE).contains(&limit) {
            return Err(ApplicationError::InvalidPagination);
        }
        self.store
            .list_summaries(visible, name, cursor, usize::from(limit))
            .await
            .map_err(|error| match error {
                StoreError::InvalidInput | StoreError::InvalidInputSource(_) => {
                    ApplicationError::InvalidPagination
                }
                error => error.into(),
            })
    }
    /// Reads saved application intent and its environments.
    /// # Errors
    /// Returns absence or storage errors.
    pub async fn application(
        &self,
        id: &ApplicationId,
    ) -> Result<ApplicationView, ApplicationError> {
        let application = self.store.application(id).await?;
        self.application_view(id, application).await
    }
    /// Projects application `id`'s stored intent into the API view, with its
    /// environments, its previews, the spec hash, its repository manifest
    /// while repository-backed, and its last sync check while it syncs: a
    /// check from before sync was turned off describes nothing current.
    async fn application_view(
        &self,
        id: &ApplicationId,
        stored: StoredApplication,
    ) -> Result<ApplicationView, ApplicationError> {
        let environments = self.store.environments(id).await?;
        let previews = self.store.previews(id).await?;
        let syncs = stored
            .application
            .spec()
            .manifest
            .as_ref()
            .is_some_and(|connection| !connection.sync.is_off());
        let sync_check = self.store.sync_check(id).await?.filter(|_| syncs);
        let repository = self.store.repository_manifest(&stored).await?;
        let declarations = stored
            .application
            .spec()
            .declared_environments()
            .unwrap_or_default();
        Ok(ApplicationView {
            drift: piqueld_core::manifest::EnvironmentChange::between(&declarations, &environments),
            sync_check,
            repository,
            generation: stored.generation,
            spec_hash: stored.application.spec_hash(),
            application: stored.application,
            delete_intent: stored.delete_intent,
            created_at_ms: stored.created_at_ms,
            updated_at_ms: stored.updated_at_ms,
            environments,
            previews,
        })
    }
    /// Reads an environment's metadata.
    /// # Errors
    /// Returns absence or storage errors.
    pub async fn environment(
        &self,
        id: &EnvironmentId,
    ) -> Result<EnvironmentView, ApplicationError> {
        Ok(self.store.get(id).await?.environment)
    }
    /// The application owning an environment, and whether it is a preview,
    /// if the environment exists.
    /// # Errors
    /// Returns storage errors.
    pub async fn environment_owner(
        &self,
        id: &EnvironmentId,
    ) -> Result<Option<piqueld_store::EnvironmentOwner>, ApplicationError> {
        Ok(self.store.environment_owner(id).await?)
    }
    /// Reads persisted deployment progress and runtime health.
    /// # Errors
    /// Returns absence or storage errors.
    pub async fn environment_status(
        &self,
        id: &EnvironmentId,
    ) -> Result<EnvironmentStatusView, ApplicationError> {
        Ok(self.store.status(id).await?.into())
    }
    async fn port_report(
        &self,
        stored: &StoredEnvironment,
        observed: &ObservedApplication,
    ) -> Result<piqueld_core::api::PortsReport, ApplicationError> {
        let id = stored.id();
        let mut ports = piqueld_core::api::PortsReport::new(
            &self.store.granted_ports(id).await?,
            stored.resolved.as_ref(),
        );
        if let Some(ingress) = &self.ingress {
            ingress.report_tcp(id, observed, &mut ports).await;
        }
        Ok(ports)
    }

    /// Lists host sockets and bindings for non-preview environments in scope.
    /// Marks missing socket tables and failed Docker observations in the report.
    pub(crate) async fn host_ports(
        &self,
        readable: &Scope,
    ) -> Result<piqueld_core::api::HostPorts, ApplicationError> {
        use piqueld_core::api::{HostEnvironmentPorts, HostPorts, RESERVED_PORTS};
        let listeners = async |path: &str| {
            let table = tokio::fs::read_to_string(path).await.ok()?;
            let mut sockets =
                piqueld_core::tcp_state::TcpRow::listeners(&table).collect::<Vec<_>>();
            sockets.sort_by_key(std::net::SocketAddr::port);
            Some(sockets.iter().map(ToString::to_string).collect())
        };
        let mut environments = Vec::new();
        let routes = self.store.applied_table().await?;
        let mut private = Vec::new();
        for stored in self.store.every_environment().await? {
            let env = &stored.environment;
            if !readable.contains(&env.application_id) || stored.delete_intent() {
                continue;
            }
            let application = stored.application.application.metadata().name.to_string();
            for route in routes.get(&env.id).into_iter().flatten() {
                let Some(service) = route.target.service() else {
                    continue;
                };
                for endpoint in &route.tcp_ports {
                    let (port, target, proxy_protocol) = endpoint.forwarding();
                    private.push(piqueld_core::api::PrivatePort {
                        application: application.clone(),
                        environment: env.name.to_string(),
                        hostname: route.hostname.clone(),
                        port: port.get(),
                        service: service.clone(),
                        target: target.get(),
                        proxy_protocol,
                    });
                }
            }
            if env.preview().is_some() {
                continue;
            }
            let observed = if self
                .ingress
                .as_ref()
                .is_some_and(|ingress| ingress.has_applied_tcp(&env.id))
            {
                self.runtime.observe(&stored).await.map_err(|error| {
                    log_error!(WARN, error, "port observation failed");
                })
            } else {
                Ok(ObservedApplication::default())
            };
            let available = observed.is_ok();
            let observed = observed.unwrap_or_default();
            let ports = self.port_report(&stored, &observed).await?;
            environments.push(HostEnvironmentPorts {
                id: env.id.clone(),
                application_id: env.application_id.clone(),
                application,
                environment: env.name.to_string(),
                observed: available,
                ports,
            });
        }
        private.sort_by(|a, b| (&a.hostname, a.port).cmp(&(&b.hostname, b.port)));
        Ok(HostPorts {
            private,
            reserved: RESERVED_PORTS.to_vec(),
            ipv4: listeners("/proc/net/tcp").await,
            ipv6: listeners("/proc/net/tcp6").await,
            environments,
        })
    }

    /// Combines saved intent, observed state, history, and bounded diagnostics.
    /// Runtime outages are returned as diagnostics so saved intent remains readable.
    /// Links list only importers of `readable` applications.
    /// # Errors
    /// Returns absence or storage errors.
    pub async fn environment_detail(
        &self,
        id: &EnvironmentId,
        readable: &Scope,
    ) -> Result<EnvironmentDetailView, ApplicationError> {
        let (stored, status) = self.store.get_with_status(id).await?;
        let (observed, observation_error) = if stored.resolved.is_none() {
            (ObservedApplication::default(), None)
        } else {
            match self.runtime.observe(&stored).await {
                Ok(observed) => (observed, None),
                Err(error) => {
                    log_error!(WARN, error, "environment detail observation failed");
                    let diagnostic = DiagnosticView::new(
                        piqueld_core::ApiErrorCode::RuntimeUnavailable,
                        "Runtime observation is unavailable. Saved configuration and deployment history are still available.",
                    );
                    (ObservedApplication::default(), Some(diagnostic))
                }
            }
        };
        let observed_view = observed_view(
            &stored,
            &observed,
            observation_error.is_none() && status.state == piqueld_core::ApplicationState::Ready,
        );
        let status = EnvironmentStatusView::from(status);
        let latest_operation = self.store.latest_operation_for_environment(id).await?;
        let mut diagnostics =
            detail_diagnostics(&status, &observed_view, latest_operation.as_ref());
        diagnostics.extend(observation_error);
        let release = self.store.current_release(id).await?;
        let manifest = match (stored.manifest(), stored.environment.source.promoted_from()) {
            (Some(manifest), _) => Some(manifest.clone()),
            (None, Some(source)) => self.next_promotion_manifest(source).await?,
            (None, None) => None,
        };
        let urls = self.urls(&stored, &observed_view.services).await?;
        let links = self.store.link_report(id, None, readable).await?;
        let volumes = self.store.environment_volumes(id).await?;
        let telemetry = piqueld_core::api::TelemetryReport {
            granted: stored.environment.telemetry,
            receiver: stored
                .resolved
                .as_ref()
                .and_then(piqueld_core::ResolvedApplication::telemetry_receiver)
                .map(|service| service.logical_name.clone()),
            destination: self.telemetry.receiver(id),
        };
        let ports = self.port_report(&stored, &observed).await?;
        let application = self
            .application_view(&stored.environment.application_id, stored.application)
            .await?;
        Ok(EnvironmentDetailView {
            manifest,
            release,
            environment: stored.environment,
            application,
            status,
            observed: observed_view,
            latest_operation,
            diagnostics,
            urls: Some(urls),
            links: Some(links),
            telemetry: Some(telemetry),
            ports: Some(ports),
            volumes: Some(volumes),
        })
    }
    /// The manifest a promotion from `source` would deploy next: that of the
    /// release `source` currently runs, under the application's current
    /// name; `None` before it ran one.
    async fn next_promotion_manifest(
        &self,
        source: &EnvironmentId,
    ) -> Result<Option<ApplicationTemplate>, StoreError> {
        let Some(release) = self.store.current_release(source).await? else {
            return Ok(None);
        };
        let stored = self.store.get(source).await?;
        let release = self
            .store
            .release(&stored.environment.application_id, &release)
            .await?;
        Ok(Some(release.release.template().clone().with_name(
            stored.application.application.metadata().name.clone(),
        )))
    }
    /// The URL of every route the current runtime target renders, with its
    /// state derived from the gateway's acknowledged routes, listener health,
    /// the latest route checks, and `services` as observed.
    async fn urls(
        &self,
        stored: &StoredEnvironment,
        services: &[piqueld_core::api::ObservedServiceView],
    ) -> Result<Vec<RouteUrl>, ApplicationError> {
        let Some(target) = &stored.resolved else {
            return Ok(Vec::new());
        };
        let id = &stored.environment.id;
        let applied = self.store.applied_routes(id).await?;
        let mut ingress = self.ingress_status().await;
        ingress.routes.retain(|status| status.environment_id == *id);
        Ok(target
            .routes
            .iter()
            .filter(|route| route.target.serves_http())
            .map(|route| RouteUrl::derive(route, &applied, &ingress, services))
            .collect())
    }
    /// Checks a preview's preconditions: `grants` may save `current` (or
    /// create it when absent), and the optional `expected` generation and
    /// `expected_id` match it.
    fn check_plan(
        grants: &Grants,
        current: Option<&StoredApplication>,
        expected: Option<u64>,
        expected_id: Option<ApplicationId>,
    ) -> Result<(), ApplicationError> {
        let target = current.map_or(Target::New, |current| {
            Target::Named(current.application.id())
        });
        grants
            .require_change(&[AppPermission::Write], target)
            .map_err(StoreError::Denied)?;
        piqueld_store::Store::check_generation(expected, current.map_or(0, |app| app.generation))?;
        if let Some(expected_id) = expected_id
            && current.is_none_or(|app| *app.application.id() != expected_id)
        {
            return Err(StoreError::IdentityConflict.into());
        }
        Ok(())
    }
    /// Previews validated intent without pulling images or saving configuration.
    ///
    /// Checks the generation and identity preconditions when supplied. Renders the
    /// manifest for `environment` (or the only one) at its branch, bounds a preview
    /// by `previews`, plans it against its observation, and diffs it against its
    /// latest deployment; with several environments and none given, diffs the saved
    /// manifest only. Lists how saving would change the environments.
    /// # Errors
    /// Returns precondition, rendering, `secret_access_denied`, storage, or runtime errors.
    /// # Panics
    /// Panics if the built-in preview application ID is invalid.
    #[expect(
        clippy::expect_used,
        reason = "The placeholder IDs are valid constants."
    )]
    pub async fn plan(
        &self,
        grants: &Grants,
        manifest: ValidatedTemplate,
        expected: Option<u64>,
        expected_id: Option<ApplicationId>,
        environment: Option<&EnvironmentId>,
    ) -> Result<PlanView, ApplicationError> {
        let current = self.store.find_by_name(manifest.name().as_str()).await?;
        Self::check_plan(grants, current.as_ref(), expected, expected_id)?;
        let id = current.as_ref().map_or_else(
            || ApplicationId::parse("preview-application").expect("valid preview ID"),
            |app| app.application.id().clone(),
        );
        let template = manifest.normalize(id.clone());
        let environments = self.store.environments(&id).await?;
        let saved = current.as_ref().map(|current| current.application.spec());
        let declarations = template
            .spec()
            .declared_environments_since(saved)
            .map_err(StoreError::from)?;
        let environment = self
            .plan_environment(environment, current.is_some(), &id, &environments)
            .await?;
        let render = |target: RenderTarget,
                      repository: Option<&RepositoryManifest>|
         -> Result<Rendering, StoreError> {
            let repository = repository.or(template.spec().manifest.as_ref());
            Ok(template.render(&RenderContext::preview(target, repository))?)
        };
        let (operation, identical, changes, rendering, plan) = if let Some(environment) =
            &environment
        {
            let repository = environment.tracking()?.repository();
            let mut rendering = render(environment.environment.target(), repository.as_ref())?;
            let bounds = environment
                .environment
                .kind
                .bound(&mut rendering.application, &self.store.preview_limits());
            let (operation, baseline) = self.latest_deployment(environment.id()).await?;
            let mut plan = self
                .preview_plan(&rendering.application, environment.id(), Some(environment))
                .await?;
            plan.warn(bounds);
            let proposed = rendering.application.spec();
            (
                operation,
                baseline.as_ref().is_some_and(|app| app.spec() == proposed),
                ManifestChange::between(
                    baseline.map(|app| app.spec().to_input()).as_ref(),
                    &proposed.to_input(),
                ),
                Some(rendering),
                Some(plan),
            )
        } else if let Some(current) = &current {
            let saved = current.application.spec();
            (
                None,
                saved == template.spec(),
                ManifestChange::between(Some(saved), template.spec()),
                None,
                None,
            )
        } else {
            let first = Declaration::first_building(&declarations);
            let rendering = render(RenderTarget::Environment(first), None)?;
            let environment = EnvironmentId::parse("preview-environment").expect("valid ID");
            let plan = self
                .preview_plan(&rendering.application, &environment, None)
                .await?;
            let changes = ManifestChange::between(None, &rendering.application.spec().to_input());
            (None, false, changes, Some(rendering), Some(plan))
        };
        let environments = template
            .spec()
            .environment_changes(&declarations, saved, &environments)
            .map_err(StoreError::from)?;
        let runtime_coverage = RuntimeCoverage::of(plan.as_ref());
        let mut plan = plan.unwrap_or_default();
        let rollback = Self::plan_rollback(&template, environment.as_ref(), &declarations);
        let (rollouts, variables) = match rendering {
            Some(rendering) => {
                plan.warn_rollouts(&rendering.application, rollback);
                (
                    ServiceRolloutView::for_application(&rendering.application),
                    rendering.values,
                )
            }
            None => (Vec::new(), std::collections::BTreeMap::new()),
        };
        Ok(PlanView {
            application_id: id.to_string(),
            generation: current.as_ref().map_or(0, |app| app.generation),
            identical,
            operation,
            changes,
            environments,
            plan,
            runtime_coverage,
            rollouts,
            variables,
            release: None,
        })
    }
    /// What happens when a rollout of `template` fails in `environment`, or,
    /// for a new application, in the first environment it deploys, which
    /// `declarations` name.
    fn plan_rollback(
        template: &ApplicationTemplate,
        environment: Option<&StoredEnvironment>,
        declarations: &[Declaration],
    ) -> Rollback {
        match environment {
            Some(environment) => environment.rollback_in(Some(template)),
            None => template
                .spec()
                .rollback(Declaration::first_building(declarations).as_str(), false),
        }
    }

    /// The environment's latest operation and, unless it deletes, the
    /// manifest it rendered.
    async fn latest_deployment(
        &self,
        environment: &EnvironmentId,
    ) -> Result<
        (
            Option<piqueld_core::Operation>,
            Option<NormalizedApplication>,
        ),
        StoreError,
    > {
        let operation = self
            .store
            .latest_operation_for_environment(environment)
            .await?;
        let baseline = match &operation {
            Some(op) if op.kind != piqueld_core::OperationKind::Delete => self
                .store
                .deployment_snapshot(&op.id)
                .await?
                .rendering
                .map(|rendering| rendering.application),
            _ => None,
        };
        Ok((operation, baseline))
    }

    /// The environment a plan compares with: `selected`, which must belong to
    /// application `id`, or its only environment. `None` with several
    /// environments, or for a new application.
    async fn plan_environment(
        &self,
        selected: Option<&EnvironmentId>,
        exists: bool,
        id: &ApplicationId,
        environments: &[EnvironmentView],
    ) -> Result<Option<StoredEnvironment>, ApplicationError> {
        Ok(match (selected, exists) {
            (Some(environment), true) => {
                let environment = self.store.get(environment).await?;
                if environment.environment.application_id != *id {
                    return Err(StoreError::NotFound.into());
                }
                Some(environment)
            }
            (Some(_), false) => return Err(StoreError::NotFound.into()),
            (None, true) => match environments {
                [environment] => Some(self.store.get(&environment.id).await?),
                _ => None,
            },
            (None, false) => None,
        })
    }

    /// Plans the runtime changes for `app` in `environment` against the
    /// current observation of `current`, or of nothing for a new environment.
    ///
    /// Images are not resolved, so the desired state is only compiled when no
    /// references need resolution; otherwise the plan lists them as unresolved.
    /// Jobs are listed where the deployment runs them.
    /// New environments still require a reachable runtime. Configuration values
    /// are redacted from the returned plan. Like a deployment, an existing
    /// environment fails with `secret_access_denied` when `app` mounts a
    /// stored secret it may not use.
    async fn preview_plan(
        &self,
        app: &NormalizedApplication,
        environment: &EnvironmentId,
        current: Option<&StoredEnvironment>,
    ) -> Result<Plan, ApplicationError> {
        let observed = if let Some(current) = current {
            self.store
                .check_secret_access(&current.environment, app)
                .await?;
            self.runtime.observe(current).await?
        } else {
            self.runtime.check_available().await?;
            ObservedApplication::default()
        };
        let granted = self.store.telemetry_granted(environment).await?;
        let ports = self.store.granted_ports(environment).await?;
        let resolutions = ResolutionSet::default();
        let unresolved = app.preview_resolution(&resolutions);
        let desired = if unresolved.is_empty() {
            let mut desired = app
                .compile_application(environment, self.store.instance_id().clone(), &resolutions)
                .map_err(BoundaryError::Compilation)?
                .with_ingress(self.ingress_enabled());
            self.store.bind_existing_volumes(&mut desired).await?;
            let desired = self.store.with_links(desired, &observed).await?;
            Some(self.telemetry.project(desired, granted))
        } else {
            None
        };
        let mut plan = Plan::from_request(
            &PlanRequest::Preview {
                unresolved,
                desired,
            },
            &observed,
        );
        plan.redact_configuration();
        plan.add_jobs(app, environment);
        plan.warn_telemetry(app, granted);
        plan.warn_ports(app, &ports);
        if current.is_some() {
            let spec = app.spec();
            plan.warn_links(
                &self
                    .store
                    .link_report(
                        environment,
                        Some((&spec.exports, &spec.imports)),
                        &Scope::NONE,
                    )
                    .await?,
            );
        }
        Ok(plan)
    }
}
