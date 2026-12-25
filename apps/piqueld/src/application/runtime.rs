//! Resolves accepted manifest inputs during operation execution.

use super::{BoundaryError, GitBuildError, RuntimeBoundary};
use crate::git::DeploymentSources;
use crate::reconcile::ImagesInUse;
use async_trait::async_trait;
use futures_util::{StreamExt, TryStreamExt, stream};
use piqueld_core::timeline::{PlanCoverage, StepKey, WaitReason};
use piqueld_core::{
    EnvironmentId, EnvironmentKind, GitCommit, InstanceId, NormalizedApplication, ResolutionSet,
    manifest::{SourceRepository, ValidatedSource as Source},
    resource::{GitSource, ResolvedSource},
};
use piqueld_docker::{BuildPriority, DockerApi, DockerError, DockerTimeout};
use piqueld_store::{JournalAction, StoredEnvironment};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// Bounds an application log read, which serves an interactive API request.
const LOG_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Bounds the Engine ping of a readiness check.
const DOCKER_PING_TIMEOUT: Duration = Duration::from_secs(2);
/// Bounds the Swarm probe of a readiness check.
const SWARM_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Journal and deadline of an operation preparing its sources.
struct Preparation {
    /// Where the actions and their build records are written.
    store: Arc<piqueld_store::Store>,
    /// Operation preparing the deployment.
    operation: String,
    /// When the controller's preparation budget expires.
    deadline: Option<std::time::SystemTime>,
}

/// Application runtime orchestration backed by Docker.
pub struct ApplicationRuntime<D> {
    /// Docker boundary the application's services run on.
    docker: Arc<D>,
    /// Instance whose ownership labels scope every Docker lookup and mutation.
    instance_id: InstanceId,
    /// Shared with the reconciler loop so mutations can request an immediate scan.
    wake: Arc<Notify>,
    /// Shared with the reconciler loop so mutations can request a full scan.
    rescan: Arc<Notify>,
    /// Upper bound for resolving every source and compiling one
    /// application, when fixed; otherwise
    /// `reconciliation.prepare_timeout_seconds` (see [`Self::prepare_timeout`]).
    prepare_timeout: Option<Duration>,
    /// The daemon settings, which set `prepare_timeout` unless fixed.
    settings: tokio::sync::watch::Receiver<piqueld_store::SettingsState>,
    /// Set only for execution, never API previews. Records the source-preparation
    /// phase and service names, and journals each source-preparation action.
    progress: Option<Preparation>,
    /// The build queue its Git sources wait in.
    priority: BuildPriority,
    /// Whether Git sources build even when an earlier build's image could
    /// be reused.
    rebuild: bool,
    /// Revisions and local snapshot shared with the deployment's manifest.
    sources: Option<DeploymentSources>,
    /// The lock image cleanup takes exclusively; see `ImagesInUse`.
    images: Arc<tokio::sync::RwLock<()>>,
    /// The controller's lock around Docker mutations; see `lock_mutations`.
    mutations: Arc<tokio::sync::Mutex<()>>,
    /// Admission for the checkouts Git sources build in.
    checkouts: Arc<crate::git::Checkouts>,
}

impl<D> ApplicationRuntime<D> {
    /// Creates application runtime orchestration for `store`'s instance with
    /// the supplied preparation budget, or the one its settings set when
    /// `None`, sharing `images`, the lock image cleanup takes,
    /// `mutations`, the controller's lock around Docker mutations, and
    /// the checkout admission of `sources`.
    #[must_use]
    pub fn new(
        docker: Arc<D>,
        store: &piqueld_store::Store,
        sources: &crate::git::Sources,
        wake: Arc<Notify>,
        prepare_timeout: Option<Duration>,
        images: Arc<tokio::sync::RwLock<()>>,
        mutations: Arc<tokio::sync::Mutex<()>>,
    ) -> Self {
        Self {
            docker,
            instance_id: store.instance_id().clone(),
            wake,
            rescan: Arc::new(Notify::new()),
            prepare_timeout,
            settings: store.settings_changes(),
            progress: None,
            priority: BuildPriority::Environment,
            rebuild: false,
            sources: None,
            images,
            mutations,
            checkouts: Arc::clone(sources.checkouts()),
        }
    }
    /// The preparation budget in effect now.
    fn prepare_timeout(&self) -> Duration {
        self.prepare_timeout.unwrap_or_else(|| {
            self.settings
                .borrow()
                .effective()
                .reconciliation
                .prepare_timeout()
        })
    }

    /// Requests full scans through `rescan`, shared with the reconciler.
    #[must_use]
    pub(crate) fn with_rescan(mut self, rescan: Arc<Notify>) -> Self {
        self.rescan = rescan;
        self
    }

    /// Associates source preparation with the operation whose status is reported.
    pub(crate) fn with_progress(
        mut self,
        store: Arc<piqueld_store::Store>,
        operation: String,
        deadline: Option<std::time::SystemTime>,
    ) -> Self {
        self.progress = Some(Preparation {
            store,
            operation,
            deadline,
        });
        self
    }

    /// Queues Git source builds as `kind`'s, so environments build before
    /// previews.
    #[must_use]
    pub(crate) fn with_build_priority(mut self, kind: &EnvironmentKind) -> Self {
        self.priority = kind.into();
        self
    }

    /// Builds every Git source when `rebuild` is set, instead of reusing the
    /// image of an earlier build with the same commit and build settings.
    #[must_use]
    pub(crate) const fn with_rebuild(mut self, rebuild: bool) -> Self {
        self.rebuild = rebuild;
        self
    }

    /// Shares the manifest's repository inputs with service builds.
    #[must_use]
    pub(crate) fn with_sources(mut self, sources: DeploymentSources) -> Self {
        self.sources = Some(sources);
        self
    }
}

#[async_trait]
impl<D: DockerApi> RuntimeBoundary for ApplicationRuntime<D> {
    async fn logs(
        &self,
        id: &EnvironmentId,
        service: Option<&str>,
        tail: u16,
        since: u32,
        stream: Option<piqueld_core::api::LogStream>,
    ) -> Result<piqueld_core::api::ApplicationLogs, BoundaryError> {
        tokio::time::timeout(
            LOG_READ_TIMEOUT,
            self.docker
                .application_logs(&self.instance_id, id, service, tail, since, stream),
        )
        .await
        .map_err(|_| DockerError::Unavailable("read application logs"))?
        .map_err(BoundaryError::from)
    }

    /// Pings the Engine first and only probes Swarm when the Engine answered.
    async fn readiness(&self) -> (bool, bool) {
        let docker = tokio::time::timeout(DOCKER_PING_TIMEOUT, self.docker.ping())
            .await
            .is_ok_and(|r| r.is_ok());
        let swarm = docker
            && tokio::time::timeout(SWARM_PROBE_TIMEOUT, self.docker.ensure_swarm(false))
                .await
                .is_ok_and(|r| r.is_ok());
        (docker, swarm)
    }

    async fn lock_mutations(&self) -> tokio::sync::OwnedMutexGuard<()> {
        Arc::clone(&self.mutations).lock_owned().await
    }

    /// Removes secrets only when they carry this instance's and application's
    /// ownership labels, so foreign Docker secrets are never deleted.
    async fn remove_secrets(
        &self,
        application: &EnvironmentId,
        names: &[String],
    ) -> Result<(), BoundaryError> {
        let ownership = piqueld_core::resource::Ownership::scope(&self.instance_id, application);
        DockerTimeout::Request
            .run(
                "remove secrets",
                self.docker.remove_secrets(names, &ownership),
            )
            .await?;
        Ok(())
    }
    async fn remove_volume(
        &self,
        volume: &piqueld_store::DockerVolume,
    ) -> Result<(), BoundaryError> {
        let ownership = piqueld_core::resource::Ownership::scope(&self.instance_id, &volume.owner);
        DockerTimeout::Request
            .run(
                "remove volume",
                self.docker
                    .remove_volume(volume.docker_name.as_str(), &ownership),
            )
            .await?;
        Ok(())
    }
    async fn create_exec(
        &self,
        environment: &EnvironmentId,
        request: &piqueld_core::exec::ExecRequest,
    ) -> Result<Option<piqueld_docker::Exec>, BoundaryError> {
        Ok(self
            .docker
            .create_exec(&self.instance_id, environment, request)
            .await?)
    }
    async fn run_exec(
        &self,
        exec: &piqueld_docker::Exec,
        io: piqueld_docker::ExecIo,
    ) -> Result<i64, BoundaryError> {
        Ok(self.docker.run_exec(exec, io).await?)
    }
    fn trigger_reconciliation(&self) {
        self.wake.notify_one();
    }
    fn trigger_full_scan(&self) {
        self.rescan.notify_one();
    }

    /// Resolves every service source not already present in `reusable`, then
    /// compiles the application for `environment` against the merged resolutions.
    ///
    /// 1. Collects services lacking a reusable resolution and, during execution,
    ///    records them as the operation's preparation plan.
    /// 2. Resolves up to four sources concurrently, each a journaled action, so
    ///    a failure's action names the failing service and its phase.
    /// 3. Compiles the application with the combined resolution set.
    ///
    /// The controller bounds the whole operation's preparation. Standalone
    /// calls get a fresh preparation budget.
    async fn prepare(
        &self,
        environment: &EnvironmentId,
        application: &NormalizedApplication,
        reusable: &ResolutionSet,
    ) -> Result<piqueld_core::ResolvedApplication, BoundaryError> {
        let prepare = async {
            let pending = application
                .spec()
                .services
                .iter()
                .filter(|service| !reusable.sources.contains_key(&service.name))
                .map(|service| (service.name.clone(), service.source.clone()))
                .collect::<Vec<_>>();
            if let Some(progress) = &self.progress {
                let steps = pending
                    .iter()
                    .map(|(name, source)| StepKey {
                        phase: source.phase(),
                        resource: Some(name.to_string()),
                    })
                    .collect();
                progress
                    .store
                    .record_plan(&progress.operation, steps, PlanCoverage::Preparation, None)
                    .await?;
            }
            let fresh = DeploymentSources::default();
            let repositories = self.sources.as_ref().unwrap_or(&fresh);
            let sources = stream::iter(pending.into_iter().map(|(name, source)| {
                self.prepare_source(repositories, environment, name, source)
            }))
            .buffer_unordered(4)
            .try_collect::<Vec<_>>()
            .await;
            let sources = sources?;
            let mut resolutions = reusable.clone();
            resolutions.sources.extend(sources);
            let resolved = application
                .compile_application(environment, self.instance_id.clone(), &resolutions)
                .map_err(BoundaryError::Compilation)?;
            Ok(resolved)
        };
        if self.progress.is_some() {
            return prepare.await;
        }
        tokio::time::timeout(self.prepare_timeout(), prepare)
            .await
            .map_err(|source| {
                BoundaryError::Runtime(DockerError::unavailable("prepare application", source))
            })?
    }

    async fn local_images(&self) -> Result<piqueld_core::LocalImages, BoundaryError> {
        let images = DockerTimeout::Request
            .run("list images", self.docker.images())
            .await?;
        Ok(piqueld_docker::LocalImage::present(&images))
    }

    async fn reuse_images(
        &self,
        sources: &std::collections::BTreeMap<piqueld_core::ServiceName, ResolvedSource>,
    ) -> Result<ImagesInUse, BoundaryError> {
        let in_use = ImagesInUse::hold(Arc::clone(&self.images)).await;
        tokio::time::timeout(
            self.prepare_timeout(),
            in_use.ensure(&*self.docker, sources),
        )
        .await
        .map_err(|source| {
            BoundaryError::Runtime(DockerError::unavailable("reuse release images", source))
        })?
        .map_err(|error| match error {
            crate::operations::OperationError::Docker(error) => BoundaryError::Runtime(error),
            error => BoundaryError::ImageUnavailable(Box::new(error)),
        })?;
        Ok(in_use)
    }

    async fn check_available(&self) -> Result<(), BoundaryError> {
        DockerTimeout::Request
            .run("check Docker availability", self.docker.ensure_swarm(false))
            .await?;
        Ok(())
    }

    async fn check_registry_login(
        &self,
        host: &piqueld_core::api::RegistryHost,
        login: &piqueld_core::RegistryLogin,
    ) -> Result<(), BoundaryError> {
        DockerTimeout::Request
            .run(
                "check registry login",
                self.docker.check_registry_login(host, login),
            )
            .await?;
        Ok(())
    }

    async fn observe(
        &self,
        application: &StoredEnvironment,
    ) -> Result<piqueld_core::ObservedApplication, BoundaryError> {
        DockerTimeout::Request
            .run("observe application", self.docker.observe(application.id()))
            .await
            .map_err(BoundaryError::from)
    }

    async fn containers(&self) -> Result<Vec<piqueld_docker::ManagedContainer>, BoundaryError> {
        Ok(self.docker.managed_containers(&self.instance_id).await?)
    }

    async fn container_usage(
        &self,
        id: &str,
    ) -> Result<Option<piqueld_docker::ContainerUsage>, BoundaryError> {
        Ok(self.docker.container_usage(id).await?)
    }

    fn container_logs(&self, id: &str, since: i32) -> piqueld_docker::ContainerLogs {
        self.docker.container_logs(id, since)
    }

    fn container_starts(&self, since: i64) -> piqueld_docker::ContainerStarts {
        self.docker.container_starts(since)
    }
}

impl<D: DockerApi> ApplicationRuntime<D> {
    /// Resolves one service source, journaling it as an action when progress is
    /// attached; a failure's action names the service and phase. Journal
    /// failures are reported the same way as resolution failures.
    async fn prepare_source(
        &self,
        repositories: &DeploymentSources,
        environment: &EnvironmentId,
        name: piqueld_core::ServiceName,
        source: Source,
    ) -> Result<(piqueld_core::ServiceName, ResolvedSource), BoundaryError> {
        let result = if let Some(progress) = &self.progress {
            let action = progress
                .store
                .begin_action(
                    Some(&progress.operation),
                    source.phase(),
                    Some(name.as_str()),
                )
                .await?;
            let result = async {
                let (reason, deadline) = match &source {
                    Source::Image { .. } => {
                        let pull = std::time::SystemTime::now()
                            + DockerTimeout::ImageResolution.duration();
                        let deadline = progress.deadline.map_or(pull, |end| end.min(pull));
                        (WaitReason::ImageResolution, Some(deadline))
                    }
                    Source::Git { .. } => (WaitReason::Source, progress.deadline),
                };
                progress
                    .store
                    .action_wait(&action, reason, deadline)
                    .await?;
                self.resolve_source(
                    repositories,
                    environment,
                    name.as_str(),
                    source,
                    Some(&action),
                )
                .await
            }
            .await;
            progress
                .store
                .end_action(&action, result, BoundaryError::diagnostic)
                .await
        } else {
            self.resolve_source(repositories, environment, name.as_str(), source, None)
                .await
        };
        result.map(|source| (name, source))
    }

    /// Pins an image reference to its registry digest, or checks out and builds a
    /// Git source into a local image.
    async fn resolve_source(
        &self,
        repositories: &DeploymentSources,
        environment: &EnvironmentId,
        name: &str,
        source: Source,
        journal: Option<&JournalAction>,
    ) -> Result<ResolvedSource, BoundaryError> {
        match &source {
            Source::Image { image } => {
                let digest = DockerTimeout::ImageResolution
                    .run("resolve image", self.docker.resolve_image(image.as_str()))
                    .await?;
                ResolvedSource::parse_image(image.clone(), digest).map_err(|source| {
                    BoundaryError::Runtime(DockerError::RequestSource {
                        operation: "validate resolved image",
                        source: Box::new(source.into()),
                    })
                })
            }
            Source::Git { repository, build } => {
                let SourceRepository::Git(repository) = repository else {
                    return Err(BoundaryError::GitBuild(GitBuildError::NoFetchedCommit));
                };
                let (commit, image_id) = self
                    .prepare_git(
                        repositories,
                        (environment, name),
                        &source,
                        repository,
                        build,
                        journal,
                    )
                    .await
                    .map_err(|error| match error {
                        GitBuildError::Tree(crate::repository::TreeError::Build(
                            docker @ DockerError::BuilderUnavailable(_),
                        )) => BoundaryError::Runtime(docker),
                        error @ (GitBuildError::Git(_)
                        | GitBuildError::Tree(_)
                        | GitBuildError::Store(_)
                        | GitBuildError::Docker(_)
                        | GitBuildError::NoFetchedCommit) => BoundaryError::GitBuild(error),
                    })?;
                Ok(ResolvedSource::Git {
                    requested: GitSource {
                        repository: repository.clone(),
                        build: build.clone(),
                    },
                    commit,
                    image_id,
                })
            }
        }
    }

    /// Checks out a Git source and builds it, or reuses the image an earlier
    /// build produced from the same commit and build settings, returning the
    /// commit and image ID.
    ///
    /// During execution the build is recorded as a `BuildAttempt`: output is streamed
    /// into its log, a failure message is appended on error, and the attempt is
    /// finished as succeeded, naming the build it reused, or failed. Without
    /// progress the build runs unrecorded, and reuses nothing.
    async fn prepare_git(
        &self,
        repositories: &DeploymentSources,
        (environment, service): (&EnvironmentId, &str),
        source: &Source,
        repository: &piqueld_core::manifest::GitRepository,
        build: &piqueld_core::manifest::ValidatedBuild,
        journal: Option<&JournalAction>,
    ) -> Result<(GitCommit, piqueld_core::BuiltImage), GitBuildError> {
        let docker = self.docker.as_ref();
        let unavailable = self.settings.borrow().effective().build.unavailable;
        let owner = (&self.instance_id, self.priority, unavailable);
        let Some((
            Preparation {
                store, operation, ..
            },
            journal,
        )) = self.progress.as_ref().zip(journal)
        else {
            let checkout = repositories
                .checkout(&self.checkouts, repository, None)
                .await?;
            let image = checkout.build(build, owner, docker, None).await?;
            return Ok((checkout.revision, image.image));
        };
        let attempt = crate::build::BuildAttempt::start(
            Arc::clone(store),
            environment,
            operation,
            service,
            source,
            None,
            journal,
        )
        .await?;
        let log = &attempt.log;
        let result = async {
            let checkout = repositories
                .checkout(&self.checkouts, repository, Some(log))
                .await?;
            log.commit(checkout.revision.as_str()).await?;
            let image = match self
                .reusable_build(store, environment, source, &checkout.revision)
                .await?
            {
                Some(earlier) => GitImage::Reused(earlier),
                None => GitImage::Built(checkout.build(build, owner, docker, Some(log)).await?),
            };
            Ok::<_, GitBuildError>((checkout.revision, image))
        }
        .await;
        match result {
            Ok((commit, GitImage::Built(image))) => {
                attempt.built(&image).await?;
                Ok((commit, image.image))
            }
            Ok((commit, GitImage::Reused(earlier))) => {
                attempt.reuse(&earlier).await?;
                Ok((commit, earlier.image))
            }
            Err(error) => {
                if !matches!(
                    error,
                    GitBuildError::Tree(crate::repository::TreeError::Build(
                        DockerError::BuilderUnavailable(_)
                    ))
                ) {
                    attempt
                        .log
                        .append(
                            format!("\nERROR Build failed: {error}\n").as_bytes(),
                            piqueld_core::api::LogStream::Stderr,
                        )
                        .await?;
                }
                attempt
                    .finish(piqueld_core::api::BuildState::Failed, None)
                    .await?;
                Err(error)
            }
        }
    }

    /// The newest earlier build whose image a build of `source` at `commit`
    /// can use instead of building: one of the same application with the
    /// same commit and build settings, whose image the engine still has.
    /// None when the deployment asked for a rebuild.
    async fn reusable_build(
        &self,
        store: &piqueld_store::Store,
        environment: &EnvironmentId,
        source: &Source,
        commit: &GitCommit,
    ) -> Result<Option<piqueld_store::ReusableBuild>, GitBuildError> {
        if self.rebuild {
            return Ok(None);
        }
        let earlier = store.reusable_builds(environment, source, commit).await?;
        if earlier.is_empty() {
            return Ok(None);
        }
        let images = DockerTimeout::Request
            .run("list images", self.docker.images())
            .await?;
        let present = piqueld_docker::LocalImage::present(&images);
        Ok(earlier
            .into_iter()
            .find(|build| present.contains(&build.image.clone().into())))
    }
}

/// Where the image of a Git source came from.
enum GitImage {
    /// Built from the checkout.
    Built(piqueld_docker::Built),
    /// Reused from an earlier build of the same commit and build settings.
    Reused(piqueld_store::ReusableBuild),
}
