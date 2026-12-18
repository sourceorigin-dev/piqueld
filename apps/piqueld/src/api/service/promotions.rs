//! Promoting releases into promoted environments, and planning a release
//! for an environment. Neither builds nor fetches: a release's images are
//! deployed as recorded.
use super::{ApplicationError, ApplicationService, Mutation, MutationResponse, PromotionMutation};
use piqueld_core::{
    EnvironmentId, Plan, PlanRequest, ResolvedApplication, ValidationErrors,
    api::{
        AcceptedPromotion, ManifestChange, PlanView, PromotionSelection, ReleasePlan,
        RuntimeCoverage, SecretProblem, ServiceRolloutView,
    },
    manifest::{PREVIEW_DEPLOYMENT_ID, Rendering},
};
use piqueld_store::{Promotion, PromotionCandidate, PromotionError, StoreError, StoredEnvironment};

impl ApplicationService {
    /// Promotes `selection` into the promoted environment `id`, pinning its release
    /// at acceptance. Checks first that a source's current deployment is the
    /// requested one, succeeded and healthy; that the release renders for the
    /// environment (`release_incompatible`); that every secret it mounts exists and
    /// allows it (`secrets_unavailable`); and that its images are present or pulled
    /// by digest. A source that moved on fails with `promotion_source_changed`.
    /// # Errors
    /// Returns those failures, precondition, conflict, runtime, or storage errors.
    pub async fn promote(
        &self,
        author: impl Into<super::Author<'_>>,
        id: &EnvironmentId,
        selection: PromotionSelection,
        expected_generation: Option<u64>,
        force: bool,
        request_id: Option<&str>,
    ) -> Result<AcceptedPromotion, ApplicationError> {
        let author = author.into();
        let request = |promotion| {
            Mutation::Promotion(PromotionMutation::Promote {
                id: id.clone(),
                selection: selection.clone(),
                promotion,
            })
        };
        Self::check_submission(&request(None), expected_generation, force, request_id)?;
        let replayed = self
            .store
            .replay(author.actor, &request(None), force, request_id)
            .await?;
        if let Some(response) = replayed {
            return Self::promotion_response(response);
        }
        let expected = expected_generation.filter(|_| !force);
        let candidate = self
            .store
            .promotion_candidate(id, &selection, expected)
            .await?;
        self.check_source_health(&candidate).await?;
        let (rendering, _, secrets) = self.instantiate(&candidate).await?;
        if !secrets.is_empty() {
            return Err(StoreError::from(PromotionError::Secrets {
                environment: candidate.target.environment.name.clone(),
                secrets,
            })
            .into());
        }
        let _in_use = self
            .runtime
            .reuse_images(candidate.release.sources())
            .await?;
        let generated = self
            .store
            .generated_secrets(id, &rendering.application)
            .await?;
        let promotion = Promotion {
            generated,
            ..candidate.promotion
        };
        let response = Box::pin(self.accept(
            author,
            request(Some(promotion)),
            expected_generation,
            force,
            request_id,
        ))
        .await?;
        Self::promotion_response(response)
    }

    /// The accepted promotion a promotion request responded with.
    fn promotion_response(
        response: MutationResponse,
    ) -> Result<AcceptedPromotion, ApplicationError> {
        match response {
            MutationResponse::Promotion(accepted) => Ok(accepted),
            MutationResponse::Saved(_)
            | MutationResponse::Operation(_)
            | MutationResponse::Environment(_)
            | MutationResponse::Preview(_)
            | MutationResponse::Deleted(_)
            | MutationResponse::Synced(_) => Err(StoreError::Corrupt.into()),
        }
    }

    /// Plans deploying `selection` into environment `id` without changing anything:
    /// the release, its images, the rendered diff against the current deployment,
    /// the runtime plan, new volumes, and every missing or inaccessible secret.
    /// Missing images that can't be pulled again block the plan. The source must be
    /// promotable, as for [`Self::promote`]; an earlier release may be planned for
    /// any environment.
    ///
    /// # Errors
    /// Returns the source, rendering, `release_incompatible`, runtime, or storage
    /// errors of a promotion.
    pub async fn plan_release(
        &self,
        id: &EnvironmentId,
        selection: &PromotionSelection,
    ) -> Result<PlanView, ApplicationError> {
        let candidate = self.store.promotion_candidate(id, selection, None).await?;
        self.check_source_health(&candidate).await?;
        let target = &candidate.target;
        let (rendering, mut desired, secrets) = self.instantiate(&candidate).await?;
        self.store.bind_existing_volumes(&mut desired).await?;
        let app = &rendering.application;
        let observed = self.runtime.observe(target).await?;
        let new_volumes = desired
            .volumes
            .iter()
            .filter(|volume| {
                !observed
                    .volumes
                    .iter()
                    .chain(&observed.other_volumes)
                    .any(|observed| observed.name == volume.name.as_str())
            })
            .map(|volume| volume.logical_name.to_string())
            .collect();
        let granted = self.store.telemetry_granted(target.id()).await?;
        let desired = self
            .store
            .with_links(desired.with_ingress(self.ingress_enabled()), &observed)
            .await?;
        let ports = self.store.granted_ports(target.id()).await?;
        let desired = self
            .telemetry
            .project(desired, granted)
            .with_published_ports(&ports);
        let mut plan = Plan::from_request(
            &PlanRequest::Preview {
                unresolved: Vec::new(),
                desired: Some(desired),
            },
            &observed,
        );
        plan.redact_configuration();
        plan.warn_rollouts(app, target.rollback_in(Some(candidate.release.template())));
        plan.add_jobs(app, target.id());
        plan.warn_telemetry(app, granted);
        plan.warn_ports(app, &ports);
        let spec = app.spec();
        plan.warn_links(
            &self
                .store
                .link_report(
                    target.id(),
                    Some((&spec.exports, &spec.imports)),
                    &piqueld_core::access::Scope::NONE,
                )
                .await?,
        );
        let operation = self
            .store
            .latest_operation_for_environment(target.id())
            .await?;
        let baseline = match self.store.current_deployment(target.id()).await? {
            Some(current) => self
                .store
                .deployment_snapshot(&current.id)
                .await?
                .rendering
                .map(|rendering| rendering.application),
            None => None,
        };
        let application = &target.environment.application_id;
        let mut release = self
            .store
            .release(application, &candidate.promotion.release)
            .await?;
        self.mark_availability([&mut release]).await;
        if let Some(availability) = &release.availability {
            plan.warn(availability.diagnostics());
        }
        let proposed = app.spec();
        Ok(PlanView {
            application_id: application.to_string(),
            generation: target.application.generation,
            identical: baseline.as_ref().is_some_and(|current| {
                current.spec() == proposed && current.files() == app.files()
            }),
            operation,
            changes: ManifestChange::between_applications(baseline.as_ref(), app),
            environments: Vec::new(),
            runtime_coverage: RuntimeCoverage::of(Some(&plan)),
            plan,
            rollouts: ServiceRolloutView::for_application(app),
            variables: rendering.values.clone(),
            release: Some(ReleasePlan {
                release,
                origin: candidate.promotion.origin,
                new_volumes,
                secrets,
            }),
        })
    }

    /// Requires the source of a promotion, when there is one, to run every
    /// service of its current deployment, converged, right now.
    async fn check_source_health(
        &self,
        candidate: &PromotionCandidate,
    ) -> Result<(), ApplicationError> {
        let Some(source) = &candidate.source else {
            return Ok(());
        };
        let observed = self.runtime.observe(source).await?;
        let routes = self.store.applied_routes(source.id()).await?;
        let ports = self.store.granted_ports(source.id()).await?;
        if let Some(target) = &source.resolved
            && self
                .store
                .with_links(
                    target
                        .clone()
                        .with_ingress_routes(self.ingress_enabled(), &routes),
                    &observed,
                )
                .await?
                .with_published_ports(&ports)
                .converged_in(&observed)
        {
            return Ok(());
        }
        Err(StoreError::from(PromotionError::SourceNotReady {
            environment: source.environment.name.clone(),
            reason: "not every service of its current deployment is running and healthy",
        })
        .into())
    }

    /// Instantiates the candidate's release for its target as a plan does,
    /// under the application's current name: renders it with the target's
    /// block and variables from the release's own manifest, compiles it with
    /// the release's images (`release_incompatible` when a build input
    /// renders differently), and lists the secrets it mounts that are
    /// unusable. Nothing is pinned: each secret is compiled with the Swarm
    /// secret of its current version, which acceptance would pin, or by
    /// name when it has none yet.
    async fn instantiate(
        &self,
        candidate: &PromotionCandidate,
    ) -> Result<(Rendering, ResolvedApplication, Vec<SecretProblem>), StoreError> {
        let target: &StoredEnvironment = &candidate.target;
        let rendering = target.render_release(&candidate.release, PREVIEW_DEPLOYMENT_ID.into())?;
        let app = &rendering.application;
        let current = self.store.current_secret_names(target.id()).await?;
        let pins = app
            .spec()
            .mounted_secret_names()
            .into_iter()
            .map(|name| {
                let pinned = current.get(name).map_or(name, String::as_str);
                (name.to_owned(), pinned.to_owned())
            })
            .collect();
        let resolved = app
            .compile_release(
                target.id(),
                self.store.instance_id().clone(),
                &candidate.release,
                pins,
            )
            .map_err(ValidationErrors::from)?;
        let secrets = self.store.secret_problems(&target.environment, app).await?;
        Ok((rendering, resolved, secrets))
    }
}
