//! An in-memory Docker engine for tests and the browser fixture, built with
//! the `fake` feature. It runs every service as declared, healthy and
//! converged, unless a test arms one of its failure knobs. Commands run in a
//! service print nothing and exit with 0.

use super::{
    BollardDocker, DockerApi, DockerError, ImageBuild, ImageSource, JobOutput, JobRuns, JobStatus,
    LocalImage, ResourceKind, SwarmState, resolve_image_digest,
};
use async_trait::async_trait;
use futures_util::StreamExt as _;
use piqueld_core::manifest::ValidatedPublishedPort;
use piqueld_core::resource::{
    APPLICATION_LABEL, Convergence, DesiredService, INSTANCE_LABEL, MANAGED_LABEL, ManagedVolume,
    ObservedApplication, ObservedNetwork, ObservedService, ObservedTask, ObservedVolume, Ownership,
    RuntimeMessage, SERVICE_LABEL, SPEC_HASH_LABEL, TaskState, image_repository, label_flag_set,
};
use piqueld_core::wait;
use piqueld_core::{EnvironmentId, InstanceId, Sha256Digest};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::Mutex;

/// The message of an update `fail_convergence` pauses.
pub const FAILED_UPDATE_MESSAGE: &str = "update paused due to failure or early termination of task";

/// How often a followed fake container writes a log line.
const LOG_INTERVAL: Duration = Duration::from_secs(1);

/// The engine's state, shared by its clones. Each knob is off by default.
#[derive(Clone, Default)]
pub struct FakeDocker {
    /// Every service, network, and volume the engine runs.
    pub observed: Arc<Mutex<ObservedApplication>>,
    /// Where each watcher of container starts hears of one.
    pub starts: Arc<parking_lot::Mutex<Vec<tokio::sync::mpsc::UnboundedSender<String>>>>,
    /// Secrets by Docker secret name.
    pub secrets: Arc<Mutex<BTreeMap<String, Secret>>>,
    /// Fails removing secrets.
    pub fail_secret_removal: Arc<AtomicBool>,
    /// The registry images resolve and pull from.
    pub registry: Arc<Mutex<RegistryState>>,
    /// Refuses removing networks as an ownership conflict.
    pub deny_network_removal: Arc<AtomicBool>,
    /// Refuses this many removals of existing networks with
    /// [`DockerError::NetworkInUse`], as Swarm does for a few seconds after a
    /// container left the network.
    pub releasing_networks: Arc<AtomicUsize>,
    /// Fails application observations and volume measurements as if Docker
    /// were unavailable. Listing volumes still works, so a deployment saves
    /// its target before its planning fails.
    pub fail_observations: Arc<AtomicBool>,
    /// Fails builds as if the build machine were unreachable.
    pub builder_unavailable: Arc<AtomicBool>,
    /// Leaves ensured services updating.
    pub stall_convergence: Arc<AtomicBool>,
    /// Fails ensured services' rollouts, pausing their updates with
    /// [`FAILED_UPDATE_MESSAGE`].
    pub fail_convergence: Arc<AtomicBool>,
    /// Logical services that stay updating, their tasks starting, for this
    /// many observations after an ensure.
    pub slow_services: Arc<Mutex<BTreeMap<String, usize>>>,
    /// Service ensures and convergences as `ensure name` / `converged name`, in order.
    pub rollout: Arc<Mutex<Vec<String>>>,
    /// Reports the Swarm as incompatible.
    pub incompatible_swarm: Arc<AtomicBool>,
    /// Holds resolutions of `/slow:` images until released.
    pub resolution_gate: Option<Arc<Gate>>,
    /// Counts service, network, volume, and job mutations.
    pub mutations: Arc<Probe>,
    /// Counts image resolutions.
    pub images: Arc<Probe>,
    /// Counts observations.
    pub observations: Arc<Probe>,
    /// The exit code job runs report once finished.
    pub job_exit: Arc<AtomicI64>,
    /// Every job started, in start order.
    pub job_starts: Arc<Mutex<Vec<JobStart>>>,
    /// Job runs by Docker service name.
    pub jobs: Arc<Mutex<BTreeMap<String, JobRunState>>>,
    /// Keeps job runs running.
    pub hold_jobs: Arc<AtomicBool>,
    /// Fails status checks of started runs.
    pub fail_job_status: Arc<AtomicBool>,
    /// Fails the next job start after creating the run, like a lost response.
    pub lose_job_start: Arc<AtomicBool>,
    /// Rejects starting the named job as an ownership conflict.
    pub conflicting_job: Arc<Mutex<Option<String>>>,
    /// Fails reading job output.
    pub fail_job_output: Arc<AtomicBool>,
    /// Reports job output as truncated.
    pub truncate_job_output: Arc<AtomicBool>,
    /// Fails removing an operation's own run; stale-run removal still works.
    pub fail_job_cleanup: Arc<AtomicBool>,
    /// Blocks removing an operation's own run while held.
    pub hold_job_cleanup: Arc<Mutex<()>>,
    /// Counts removals of an operation's own run, including held ones.
    pub job_cleanups: Arc<Counter>,
    /// Blocks reading a run's output while held.
    pub hold_job_output: Arc<Mutex<()>>,
    /// Counts reads of a run's output, including held ones.
    pub job_output_reads: Arc<Counter>,
    /// Blocks waiting for removed job runs to stop while held.
    pub hold_job_stop: Arc<Mutex<()>>,
    /// Counts waits for removed job runs to stop, including held ones.
    pub job_stop_waits: Arc<Counter>,
    /// The engine's images; builds and pulls add theirs.
    pub local_images: Arc<Mutex<Vec<LocalImage>>>,
    /// Holds builds once their image exists, until released.
    pub build_gate: Option<Arc<Gate>>,
    /// Pushes builds to this repository by digest, as a build machine does,
    /// instead of keeping them local only.
    pub build_repository: Option<piqueld_core::build_machine::BuildRepository>,
    /// The images builds pushed to `build_repository`'s registry, by tag.
    pub pushed_images: Arc<Mutex<BTreeMap<String, piqueld_core::RepositoryDigest>>>,
    /// Makes the registry unreachable.
    pub registry_unreachable: Arc<AtomicBool>,
    /// The HTTP status the registry refuses to delete each of these images
    /// with.
    pub refused_deletes: Arc<Mutex<BTreeMap<piqueld_core::RepositoryDigest, u16>>>,
}

/// A Docker secret's value and the labels of the environment that owns it.
#[derive(Clone, Debug)]
pub struct Secret {
    /// The value it was created with; secrets are immutable.
    pub value: Vec<u8>,
    /// Ownership labels it was created with.
    labels: BTreeMap<String, String>,
}

/// A job run, as its Swarm job service records it.
#[derive(Clone, Debug)]
pub struct JobRunState {
    /// The operation that started it.
    operation: String,
    /// The exit code it reports once finished.
    exit_code: i64,
    /// When it times out.
    pub deadline: std::time::SystemTime,
    /// The labels of the job service, as the run's `DesiredJobRun` sets them.
    labels: BTreeMap<String, String>,
}

impl JobRunState {
    /// The run of `job` that exits with `exit_code`, started now.
    #[must_use]
    pub fn of(job: &piqueld_core::DesiredJobRun, exit_code: i64) -> Self {
        Self {
            operation: job.operation().into(),
            exit_code,
            deadline: std::time::SystemTime::now()
                + Duration::from_secs(u64::from(job.timeout_seconds)),
            labels: job.container.labels.clone(),
        }
    }
}

/// A started job with the services, networks, and volumes it could see.
#[derive(Debug, PartialEq, Eq)]
pub struct JobStart {
    /// The job's logical name.
    pub job: String,
    /// Services running when it started.
    pub services: usize,
    /// Networks existing when it started.
    pub networks: usize,
    /// Volumes existing when it started.
    pub volumes: usize,
}

/// Holds a fake Docker call once it is entered, until released.
#[derive(Default)]
pub struct Gate {
    /// Notified when a call enters the gate.
    pub entered: tokio::sync::Notify,
    /// Notify to let the waiting call through.
    pub release: tokio::sync::Notify,
}

impl Gate {
    /// Signals `entered`, then waits until `release` is notified.
    async fn pass(&self) {
        self.entered.notify_one();
        self.release.notified().await;
    }
}

/// Counts the concurrent and total calls of one kind of Docker request.
#[derive(Default)]
pub struct Probe {
    /// How many calls run now.
    active: AtomicUsize,
    /// The most calls that ran at once.
    pub maximum: AtomicUsize,
    /// Every call so far.
    pub total: Counter,
    /// Calls that finished, which wake [`Probe::until`].
    finished: Counter,
}

/// One call counted by [`Probe::enter`], until dropped.
struct ProbeGuard<'a>(&'a Probe);

impl Drop for ProbeGuard<'_> {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
        self.0.finished.add();
    }
}

impl Probe {
    /// Counts a call, which stays active until the returned guard is dropped.
    async fn enter(&self) -> ProbeGuard<'_> {
        let guard = ProbeGuard(self);
        self.total.add();
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.maximum.fetch_max(active, Ordering::SeqCst);
        tokio::task::yield_now().await;
        guard
    }

    /// Waits until `ready` holds, checking it again each time a call
    /// finishes, such as a mutation that repairs a service.
    pub async fn until(&self, mut ready: impl AsyncFnMut() -> bool) {
        let mut finished = self.finished.0.subscribe();
        while !ready().await {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "the probe owns the sender, so this ends only with a call"
            )]
            let _ = finished.changed().await;
        }
    }
}

/// A count of calls of one kind, which a test can await, such as calls that
/// then block on a lock the test holds.
pub struct Counter(tokio::sync::watch::Sender<usize>);

impl Default for Counter {
    fn default() -> Self {
        Self(tokio::sync::watch::Sender::new(0))
    }
}

impl Counter {
    /// Counts one more call.
    fn add(&self) {
        self.0.send_modify(|count| *count += 1);
    }

    /// The calls so far.
    #[must_use]
    pub fn get(&self) -> usize {
        *self.0.borrow()
    }

    /// Waits until there were more than `count` calls.
    pub async fn above(&self, count: usize) {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "the counter owns the sender, so this ends only with a call"
        )]
        let _ = self.0.subscribe().wait_for(|calls| *calls > count).await;
    }
}

/// The fake registry. Programmatic hook: the tag is re-pointed after this
/// many remaining pulls of tags; pulls of digest-pinned references never
/// re-point anything.
#[derive(Default)]
pub struct RegistryState {
    /// Pulls so far, by reference.
    pub pulls: BTreeMap<String, u64>,
    /// Digests tags point at by reference, besides the base digest. A
    /// digest-pinned reference always points at its own digest.
    pub digests: BTreeMap<String, String>,
    /// References the registry doesn't have; every other one exists.
    pub missing: BTreeSet<String>,
    /// How many more pulls of an unpinned tag flip its digest.
    flips_remaining: usize,
}

impl RegistryState {
    /// The digest tags point at unless set otherwise.
    fn base_digest() -> String {
        "a".repeat(64)
    }

    /// The digest a flipped tag points at.
    #[must_use]
    pub fn flipped_digest() -> String {
        "b".repeat(64)
    }

    /// The digest `reference` points at: its own when pinned, else the one set for it, else the base digest.
    fn digest(&self, reference: &str) -> String {
        match reference.split_once("@sha256:") {
            Some((_, pinned)) => pinned.to_owned(),
            None => self
                .digests
                .get(reference)
                .cloned()
                .unwrap_or_else(Self::base_digest),
        }
    }

    /// Counts a pull of `reference`; while flips remain, an unpinned tag's digest flips.
    fn pull(&mut self, reference: &str) {
        *self.pulls.entry(reference.to_owned()).or_insert(0) += 1;
        if self.flips_remaining > 0 && !reference.contains('@') {
            self.flips_remaining -= 1;
            let flipped = if self.digest(reference) == Self::base_digest() {
                Self::flipped_digest()
            } else {
                Self::base_digest()
            };
            self.digests.insert(reference.to_owned(), flipped);
        }
    }
}

/// An [`ImageSource`] view over the fake registry, reporting repo digests
/// as the real engine does: by the repository's short name on Docker Hub
/// (`nginx@sha256:…`, `user/app@sha256:…`), by its full name elsewhere.
struct RegistryView {
    /// The registry it reports on.
    registry: Arc<Mutex<RegistryState>>,
}

#[async_trait]
impl ImageSource for RegistryView {
    async fn repo_digests(&self, reference: &str) -> Result<Option<Vec<String>>, DockerError> {
        let state = self.registry.lock().await;
        if state.missing.contains(reference) {
            return Ok(None);
        }
        let repository =
            image_repository(reference).ok_or(DockerError::Request("image reference"))?;
        let repository = repository
            .strip_prefix("docker.io/")
            .map_or(repository.as_str(), |path| {
                path.strip_prefix("library/").unwrap_or(path)
            });
        Ok(Some(vec![format!(
            "{repository}@sha256:{}",
            state.digest(reference)
        )]))
    }

    /// Fails a missing reference as the registry's 404, as the Engine does.
    async fn pull(&self, reference: &str) -> Result<(), DockerError> {
        let mut state = self.registry.lock().await;
        if state.missing.contains(reference) {
            return Err(DockerError::ImageResolutionSource {
                operation: "pull image",
                source: bollard::errors::Error::DockerResponseServerError {
                    status_code: 404,
                    message: format!("manifest for {reference} not found: manifest unknown"),
                },
            });
        }
        state.pull(reference);
        Ok(())
    }
}

impl FakeDocker {
    /// Arms the registry to re-point the tag after each remaining pull.
    pub async fn arm_tag_flips(&self, flips: usize) {
        self.registry.lock().await.flips_remaining = flips;
    }

    /// Fails as the registry client does while `registry_unreachable` is
    /// set, or without a build repository.
    fn reach_registry(&self) -> Result<(), DockerError> {
        let repository = self
            .build_repository
            .as_ref()
            .ok_or(DockerError::Validation(
                "reach a build registry without a build machine",
            ))?;
        if self.registry_unreachable.load(Ordering::SeqCst) {
            return Err(crate::RegistryError::Unreachable {
                registry: repository.registry().to_owned(),
                source: std::io::Error::from(std::io::ErrorKind::ConnectionRefused).into(),
            }
            .into());
        }
        Ok(())
    }

    /// Adds `image`, or merges its repository digests into the image with
    /// its ID, as the Engine lists an image pulled from several
    /// repositories once with each repository's digest.
    async fn add_image(&self, image: LocalImage) {
        let mut images = self.local_images.lock().await;
        match images.iter_mut().find(|existing| existing.id == image.id) {
            Some(existing) => {
                for digest in image.repo_digests {
                    if !existing.repo_digests.contains(&digest) {
                        existing.repo_digests.push(digest);
                    }
                }
            }
            None => images.push(image),
        }
    }

    /// The run of `job` by its operation, if it has one.
    async fn run(&self, job: &piqueld_core::DesiredJobRun) -> Option<JobRunState> {
        self.jobs
            .lock()
            .await
            .get(job.container.name.as_str())
            .filter(|run| run.operation == job.operation())
            .cloned()
    }

    /// Whether any of `services` is attached to the network `name`, as
    /// Docker refuses to remove it then.
    fn attached(services: &[ObservedService], name: &str) -> bool {
        services.iter().any(|service| {
            service
                .networks
                .iter()
                .any(|attachment| attachment.network == name)
        })
    }

    /// Whether `observed` carries every ownership label `expected` has, and a valid spec hash when `expected` names an application.
    fn ownership_matches(
        observed: &BTreeMap<String, String>,
        expected: &BTreeMap<String, String>,
    ) -> bool {
        let labels_match = [
            MANAGED_LABEL,
            INSTANCE_LABEL,
            APPLICATION_LABEL,
            SERVICE_LABEL,
        ]
        .iter()
        .filter_map(|key| expected.get(*key).map(|value| (*key, value)))
        .all(|(key, value)| observed.get(key) == Some(value));
        let spec_hash_valid = !expected.contains_key(APPLICATION_LABEL)
            || observed
                .get(SPEC_HASH_LABEL)
                .is_some_and(|value| Sha256Digest::parse(value.clone()).is_ok());
        labels_match && spec_hash_valid
    }

    /// Whether a secret labelled `observed` belongs to the environment
    /// `expected` names by its managed, instance, and application labels.
    fn scope_matches(
        observed: &BTreeMap<String, String>,
        expected: &BTreeMap<String, String>,
    ) -> bool {
        label_flag_set(expected.get(MANAGED_LABEL).map(String::as_str))
            && [MANAGED_LABEL, INSTANCE_LABEL, APPLICATION_LABEL]
                .iter()
                .all(|key| {
                    expected
                        .get(*key)
                        .is_some_and(|value| observed.get(*key) == Some(value))
                })
    }

    /// Refuses changing or removing a resource labelled `existing`, if it
    /// exists, unless `ownership` owns it.
    fn check_owned(
        existing: Option<&BTreeMap<String, String>>,
        ownership: &BTreeMap<String, String>,
    ) -> Result<(), DockerError> {
        match existing {
            Some(labels) if !Self::ownership_matches(labels, ownership) => {
                Err(DockerError::OwnershipConflict)
            }
            _ => Ok(()),
        }
    }

    /// Refuses reusing a network or volume owned by someone else or labelled
    /// as a service, or one Docker configured differently.
    fn check_reusable(
        labels: &BTreeMap<String, String>,
        runtime_configuration_matches: bool,
        desired: &BTreeMap<String, String>,
    ) -> Result<(), DockerError> {
        if !Self::ownership_matches(labels, desired) || labels.contains_key(SERVICE_LABEL) {
            return Err(DockerError::OwnershipConflict);
        }
        if !runtime_configuration_matches {
            return Err(DockerError::ConfigurationConflict);
        }
        Ok(())
    }
}

/// How Docker reports `desired` once it runs as declared: one running,
/// healthy task per replica.
#[must_use]
pub fn observed_service(desired: &DesiredService) -> ObservedService {
    ObservedService {
        secrets: desired.secrets.clone(),
        files: desired
            .files
            .iter()
            .map(piqueld_core::resource::ObservedFile::from)
            .collect(),
        name: desired.name.to_string(),
        image: desired.image().to_string(),
        replicas: desired.replicas,
        environment: desired.environment.clone(),
        command: desired.command.clone(),
        arguments: desired.arguments.clone(),
        mounts: desired
            .mounts
            .iter()
            .map(piqueld_core::resource::ObservedMount::from)
            .collect(),
        healthcheck: desired.healthcheck.clone(),
        healthcheck_configured: desired.healthcheck.is_some(),
        resources: desired.resources.clone(),
        networks: desired.network_attachments(),
        labels: desired.labels.clone(),
        rollout: Some(desired.rollout_policy()),
        security: desired.security,
        telemetry: desired.telemetry.clone(),
        published: desired.published.clone(),
        runtime_configuration_matches: true,
        tasks: (1..=u64::from(desired.replicas))
            .map(|slot| ObservedTask {
                id: format!("{}.{slot}", desired.name),
                slot: Some(slot),
                current: true,
                state: TaskState::Running,
                healthy: Some(true),
                desired_running: true,
                diagnostic: None,
            })
            .collect(),
        convergence: Convergence::Converged,
        update_message: None,
    }
}

impl FakeDocker {
    /// Fails with [`DockerError::PortTaken`] when `desired`, running any
    /// replica, would publish a host port a service of another environment
    /// among `services` publishes.
    fn port_conflict(
        services: &[ObservedService],
        desired: &DesiredService,
    ) -> Result<(), DockerError> {
        if desired.replicas == 0 {
            return Ok(());
        }
        let holder = services
            .iter()
            .filter(|service| {
                [INSTANCE_LABEL, APPLICATION_LABEL]
                    .iter()
                    .any(|key| service.labels.get(*key) != desired.labels.get(*key))
            })
            .find_map(|service| {
                desired
                    .published
                    .iter()
                    .find(|port| {
                        service
                            .published
                            .iter()
                            .any(|held| held.published == port.published)
                    })
                    .map(|port| (service.name.clone(), port.published.get()))
            });
        match holder {
            Some((holder, port)) => Err(DockerError::PortTaken {
                port,
                holder: format!("service {holder}"),
            }),
            None => Ok(()),
        }
    }

    /// Tells every watcher of container starts that container `id` started,
    /// forgetting those that stopped watching.
    fn started(&self, id: &str) {
        self.starts
            .lock()
            .retain(|watcher| watcher.send(id.to_owned()).is_ok());
    }
}

#[async_trait]
impl DockerApi for FakeDocker {
    async fn ensure_secret(
        &self,
        name: &str,
        value: &[u8],
        ownership: &BTreeMap<String, String>,
    ) -> Result<(), DockerError> {
        let mut secrets = self.secrets.lock().await;
        if let Some(existing) = secrets.get(name) {
            return if Self::scope_matches(&existing.labels, ownership) {
                Ok(())
            } else {
                Err(DockerError::OwnershipConflict)
            };
        }
        secrets.insert(
            name.to_owned(),
            Secret {
                value: value.to_vec(),
                labels: ownership.clone(),
            },
        );
        Ok(())
    }

    async fn remove_secrets(
        &self,
        names: &[String],
        ownership: &BTreeMap<String, String>,
    ) -> Result<(), DockerError> {
        if self.fail_secret_removal.load(Ordering::SeqCst) {
            return Err(DockerError::Request("remove secrets"));
        }
        let mut secrets = self.secrets.lock().await;
        for name in names {
            if let Some(secret) = secrets.get(name) {
                if !Self::scope_matches(&secret.labels, ownership) {
                    return Err(DockerError::OwnershipConflict);
                }
                secrets.remove(name);
            }
        }
        Ok(())
    }

    /// Skips the secrets an observed service mounts, as Swarm refuses to
    /// remove those, and removes the rest like `remove_secrets`.
    async fn remove_unused_secrets(
        &self,
        names: &[String],
        ownership: &BTreeMap<String, String>,
    ) -> Result<Vec<String>, DockerError> {
        let mounted = self
            .observed
            .lock()
            .await
            .services
            .iter()
            .flat_map(|service| &service.secrets)
            .map(|secret| secret.secret_name.clone())
            .collect::<BTreeSet<_>>();
        let unused = names
            .iter()
            .filter(|name| !mounted.contains(*name))
            .cloned()
            .collect::<Vec<_>>();
        self.remove_secrets(&unused, ownership).await?;
        Ok(unused)
    }

    async fn application_logs(
        &self,
        _instance: &InstanceId,
        _application: &EnvironmentId,
        _service: Option<&str>,
        _tail: u16,
        _since: u32,
        _stream: Option<piqueld_core::api::LogStream>,
    ) -> Result<piqueld_core::api::ApplicationLogs, DockerError> {
        Ok(piqueld_core::api::ApplicationLogs::default())
    }

    /// Each running task of an ensured service runs in a container named
    /// after the task.
    async fn managed_containers(
        &self,
        _instance: &InstanceId,
    ) -> Result<Vec<super::ManagedContainer>, DockerError> {
        let observed = self.observed.lock().await;
        Ok(observed
            .services
            .iter()
            .flat_map(|service| {
                let label = |label| service.labels.get(label);
                let workload = label(APPLICATION_LABEL)
                    .and_then(|id| EnvironmentId::parse(id).ok())
                    .zip(label(SERVICE_LABEL))
                    .map(|(environment, name)| super::Workload::Service {
                        environment,
                        name: name.clone(),
                    });
                service
                    .tasks
                    .iter()
                    .filter(|task| task.state == TaskState::Running)
                    .filter_map(move |task| {
                        Some(super::ManagedContainer {
                            id: task.id.clone(),
                            name: task.id.clone(),
                            state: super::ContainerState::Running,
                            created: 0,
                            task: Some(task.id.clone()),
                            workload: workload.clone()?,
                            receiver: false,
                        })
                    })
            })
            .collect())
    }

    async fn container_usage(
        &self,
        _id: &str,
    ) -> Result<Option<super::ContainerUsage>, DockerError> {
        Ok(None)
    }

    /// Each container writes `<id> served request <n>` to stdout every
    /// second, as long as it is followed.
    fn container_logs(&self, id: &str, _since: i32) -> super::ContainerLogs {
        let id = id.to_owned();
        futures_util::stream::unfold(0_u64, move |request| {
            let line = format!("{id} served request {request}");
            async move {
                wait::pause(LOG_INTERVAL).await;
                let lines = super::LogLines {
                    stream: Some(piqueld_core::api::LogStream::Stdout),
                    lines: vec![(super::now_ns(), line)],
                };
                Some((Ok(lines), request + 1))
            }
        })
        .boxed()
    }

    /// Reports the containers of the tasks ensured services start from now.
    fn container_starts(&self, _since: i64) -> super::ContainerStarts {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        self.starts.lock().push(sender);
        futures_util::stream::unfold(receiver, async |mut receiver| {
            Some((Ok(Some(receiver.recv().await?)), receiver))
        })
        .boxed()
    }

    async fn ping(&self) -> Result<(), DockerError> {
        Ok(())
    }

    async fn ensure_swarm(&self, _auto_initialize: bool) -> Result<SwarmState, DockerError> {
        if self.incompatible_swarm.load(Ordering::SeqCst) {
            return Err(DockerError::IncompatibleSwarm);
        }
        Ok(SwarmState::Ready)
    }

    /// Builds image `b`s for `linux/amd64` from `node:22-alpine` at digest
    /// `a`s, unless the Dockerfile says `build-fails`, and pushes it under a
    /// new tag with a build repository, built on
    /// `tls://build.example.ts.net:1234`. Build output is not recorded.
    async fn build_image(
        &self,
        build: &ImageBuild<'_>,
        _log: Option<&dyn crate::command::OutputLog>,
    ) -> Result<crate::Built, DockerError> {
        if !build.context.is_dir() {
            return Err(DockerError::Validation("find the build context"));
        }
        if self.builder_unavailable.load(Ordering::SeqCst) {
            return Err(crate::BuilderUnavailable {
                part: crate::builder::BuildPart::BuildKit,
                address: "build.example.ts.net:1234".into(),
                source: std::io::ErrorKind::ConnectionRefused.into(),
            }
            .into());
        }
        let contents = tokio::fs::read_to_string(&build.dockerfile)
            .await
            .map_err(|source| DockerError::request("read the Dockerfile", source))?;
        if contents.contains("build-fails") {
            return Err(DockerError::Request("build Docker image"));
        }
        self.registry.lock().await.pull("git-build");
        let id = Sha256Digest::parse(format!("sha256:{}", "b".repeat(64)))
            .map_err(|source| DockerError::request("name the built image", source))?;
        let pushed = self
            .build_repository
            .as_ref()
            .map(|repository| repository.image(&id));
        self.add_image(LocalImage {
            id: id.clone(),
            repo_digests: pushed.iter().cloned().collect(),
            labels: BTreeMap::from([
                (MANAGED_LABEL.into(), "true".into()),
                (INSTANCE_LABEL.into(), build.owner.to_string()),
            ]),
            size: 100,
            used: false,
        })
        .await;
        if let Some(pushed) = &pushed {
            self.pushed_images
                .lock()
                .await
                .insert(crate::BuildRegistry::new_tag(build.owner), pushed.clone());
        }
        if let Some(gate) = &self.build_gate {
            gate.pass().await;
        }
        let base = piqueld_core::RepositoryDigest::parse(format!(
            "node:22-alpine@sha256:{}",
            "a".repeat(64)
        ))
        .map_err(|source| DockerError::request("name the base image", source))?;
        let builder = pushed
            .is_some()
            .then(|| {
                piqueld_core::build_machine::BuilderEndpoint::try_from(
                    "tls://build.example.ts.net:1234".to_owned(),
                )
            })
            .transpose()
            .map_err(|source| DockerError::request("name the build machine", source))?;
        Ok(crate::Built {
            provenance: piqueld_core::api::BuildProvenance {
                platform: "linux/amd64".into(),
                builder,
                base_images: vec![base],
            },
            image: pushed.map_or_else(|| id.into(), piqueld_core::BuiltImage::Pushed),
        })
    }
    /// Creates `request` in a task of its service, picked as the adapter
    /// picks one: the managed service of `instance`'s `environment` with
    /// that name, then its running task before a starting one. Returns
    /// `None` when there is no such service, or it has no such task.
    async fn create_exec(
        &self,
        instance: &InstanceId,
        environment: &EnvironmentId,
        request: &piqueld_core::exec::ExecRequest,
    ) -> Result<Option<super::Exec>, DockerError> {
        let owner = Ownership::scope(instance, environment);
        let observed = self.observed.lock().await;
        let Some(service) = observed.services.iter().find(|service| {
            owner
                .iter()
                .all(|(label, value)| service.labels.get(label) == Some(value))
                && service.labels.get(SERVICE_LABEL).map(String::as_str)
                    == Some(request.service.as_str())
        }) else {
            return Ok(None);
        };
        Ok(service
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, task)| task.desired_running)
            .filter_map(|(slot, task)| Some((BollardDocker::exec_rank(task.state)?, slot)))
            .min()
            .map(|(_, slot)| super::Exec {
                id: format!("exec-{}", service.name),
                task: format!("{}.{}", request.service, slot + 1),
                tty: request.tty.is_some(),
            }))
    }

    /// Runs nothing: every command prints nothing and exits with 0.
    async fn run_exec(&self, _exec: &super::Exec, _io: super::ExecIo) -> Result<i64, DockerError> {
        Ok(0)
    }

    async fn resolve_image(&self, reference: &str) -> Result<String, DockerError> {
        let _probe = self.images.enter().await;
        if reference.contains("/slow:")
            && let Some(gate) = &self.resolution_gate
        {
            gate.pass().await;
        }
        let digest = resolve_image_digest(
            &RegistryView {
                registry: Arc::clone(&self.registry),
            },
            reference,
        )
        .await?;
        let parse =
            |source: crate::RequestCause| DockerError::request("record the pulled image", source);
        let (_, id) = digest
            .split_once('@')
            .ok_or(DockerError::ImageResolution("split the repository digest"))?;
        self.add_image(LocalImage {
            id: Sha256Digest::parse(id).map_err(|error| parse(error.into()))?,
            repo_digests: vec![
                piqueld_core::RepositoryDigest::parse(digest.clone())
                    .map_err(|error| parse(error.into()))?,
            ],
            labels: BTreeMap::new(),
            size: 50,
            used: false,
        })
        .await;
        Ok(digest)
    }

    async fn images(&self) -> Result<Vec<LocalImage>, DockerError> {
        Ok(self.local_images.lock().await.clone())
    }

    fn build_repository(&self) -> Option<&piqueld_core::build_machine::BuildRepository> {
        self.build_repository.as_ref()
    }

    /// The images of `owner`'s tags, as the real registry client finds them.
    async fn pushed_images(
        &self,
        owner: &InstanceId,
    ) -> Result<BTreeSet<piqueld_core::RepositoryDigest>, DockerError> {
        self.reach_registry()?;
        let prefix = format!("{owner}.");
        Ok(self
            .pushed_images
            .lock()
            .await
            .iter()
            .filter(|(tag, _)| tag.starts_with(&prefix))
            .map(|(_, image)| image.clone())
            .collect())
    }

    /// Deletes `image` and every tag naming it, as the registry does; one of
    /// another repository is refused, as by the real registry client.
    async fn delete_pushed_image(
        &self,
        image: &piqueld_core::RepositoryDigest,
    ) -> Result<(), DockerError> {
        self.reach_registry()?;
        if self
            .build_repository
            .as_ref()
            .and_then(|repository| repository.digest_of(image))
            .is_none()
        {
            return Err(crate::RegistryError::NotPushed(image.clone()).into());
        }
        if let Some(&status) = self.refused_deletes.lock().await.get(image) {
            return Err(crate::RegistryError::Refused {
                image: image.clone(),
                status: reqwest::StatusCode::from_u16(status).map_err(|source| {
                    DockerError::request("refuse with a valid HTTP status", source)
                })?,
                message: String::new(),
            }
            .into());
        }
        self.pushed_images
            .lock()
            .await
            .retain(|_, pushed| pushed != image);
        Ok(())
    }
    async fn prune_health_probes(&self, _instance: &InstanceId) -> Result<(), DockerError> {
        Ok(())
    }

    async fn prune_files(&self, _ownership: &BTreeMap<String, String>) -> Result<(), DockerError> {
        Ok(())
    }

    async fn remove_image(
        &self,
        instance: &InstanceId,
        id: &Sha256Digest,
    ) -> Result<(), DockerError> {
        let mut images = self.local_images.lock().await;
        if images
            .iter()
            .any(|image| image.id == *id && !image.built_by(instance))
        {
            return Err(DockerError::OwnershipConflict);
        }
        images.retain(|image| image.id != *id);
        Ok(())
    }

    async fn observe(
        &self,
        application: &EnvironmentId,
    ) -> Result<ObservedApplication, DockerError> {
        let _probe = self.observations.enter().await;
        if self.fail_observations.load(Ordering::SeqCst) {
            return Err(DockerError::Unavailable("observing application"));
        }
        let mut observed = self.observed.lock().await;
        let mut slow = self.slow_services.lock().await;
        for service in &mut observed.services {
            let Some(name) = service.labels.get(SERVICE_LABEL) else {
                continue;
            };
            if let Some(remaining) = slow.get_mut(name)
                && service.convergence == Convergence::Updating
            {
                *remaining = remaining.saturating_sub(1);
                if *remaining == 0 {
                    service.convergence = Convergence::Converged;
                    for task in &mut service.tasks {
                        task.state = TaskState::Running;
                        task.healthy = Some(true);
                        self.started(&task.id);
                    }
                    self.rollout.lock().await.push(format!("converged {name}"));
                }
            }
        }
        drop(slow);
        let mut observed = observed.clone();
        for network in &mut observed.networks {
            network.in_use = Self::attached(&observed.services, &network.name);
        }
        let relevant = |name: &str, labels: &BTreeMap<String, String>| {
            BollardDocker::relevant(name, labels, application)
        };
        observed
            .services
            .retain(|service| relevant(&service.name, &service.labels));
        (observed.volumes, observed.other_volumes) = observed
            .volumes
            .into_iter()
            .filter(|volume| {
                relevant(&volume.name, &volume.labels)
                    || label_flag_set(volume.labels.get(MANAGED_LABEL).map(String::as_str))
            })
            .partition(|volume| relevant(&volume.name, &volume.labels));
        (observed.networks, observed.linked_networks) = observed
            .networks
            .into_iter()
            .filter(|network| {
                relevant(&network.name, &network.labels)
                    || BollardDocker::linked(&network.labels, application)
            })
            .partition(|network| relevant(&network.name, &network.labels));
        observed.sort_by_name();
        Ok(observed)
    }

    async fn ensure_network(
        &self,
        desired: &piqueld_core::resource::DesiredNetwork,
    ) -> Result<(), DockerError> {
        let _probe = self.mutations.enter().await;
        let mut observed = self.observed.lock().await;
        if let Some(existing) = observed
            .networks
            .iter()
            .find(|network| network.name == desired.name.as_str())
        {
            return Self::check_reusable(
                &existing.labels,
                existing.runtime_configuration_matches,
                &desired.labels,
            );
        }
        observed.networks.push(ObservedNetwork {
            name: desired.name.to_string(),
            runtime_configuration_matches: true,
            labels: desired.labels.clone(),
            in_use: false,
        });
        Ok(())
    }

    async fn ensure_volume(
        &self,
        desired: &piqueld_core::resource::DesiredVolume,
    ) -> Result<(), DockerError> {
        let _probe = self.mutations.enter().await;
        let mut observed = self.observed.lock().await;
        if let Some(existing) = observed
            .volumes
            .iter()
            .find(|volume| volume.name == desired.name.as_str())
        {
            return Self::check_reusable(
                &existing.labels,
                existing.runtime_configuration_matches,
                &desired.labels,
            );
        }
        observed.volumes.push(ObservedVolume {
            name: desired.name.to_string(),
            runtime_configuration_matches: true,
            labels: desired.labels.clone(),
        });
        Ok(())
    }

    async fn check_ports(
        &self,
        desired: &DesiredService,
        _held: &[ValidatedPublishedPort],
    ) -> Result<(), DockerError> {
        Self::port_conflict(&self.observed.lock().await.services, desired)
    }

    async fn ensure_service(&self, desired: &DesiredService) -> Result<(), DockerError> {
        let _probe = self.mutations.enter().await;
        let mut observed = self.observed.lock().await;
        let existing = observed
            .services
            .iter()
            .find(|service| service.name == desired.name.as_str());
        Self::check_owned(existing.map(|service| &service.labels), &desired.labels)?;
        Self::port_conflict(&observed.services, desired)?;
        observed
            .services
            .retain(|service| service.name != desired.name.as_str());
        let mut service = observed_service(desired);
        let logical = desired.logical_name.to_string();
        if self.fail_convergence.load(Ordering::SeqCst) {
            service.convergence = Convergence::Failed;
            service.update_message = RuntimeMessage::new(FAILED_UPDATE_MESSAGE);
        } else if self.stall_convergence.load(Ordering::SeqCst)
            || self.slow_services.lock().await.get(&logical) > Some(&0)
        {
            service.convergence = Convergence::Updating;
            for task in &mut service.tasks {
                task.state = TaskState::Starting;
                task.healthy = None;
            }
        }
        let running = service
            .tasks
            .iter()
            .filter(|task| task.state == TaskState::Running);
        for task in running {
            self.started(&task.id);
        }
        observed.services.push(service);
        self.rollout.lock().await.push(format!("ensure {logical}"));
        Ok(())
    }

    async fn remove_service(
        &self,
        name: &str,
        ownership: &BTreeMap<String, String>,
    ) -> Result<(), DockerError> {
        let _probe = self.mutations.enter().await;
        let mut observed = self.observed.lock().await;
        let existing = observed
            .services
            .iter()
            .find(|service| service.name == name);
        Self::check_owned(existing.map(|service| &service.labels), ownership)?;
        observed.services.retain(|service| service.name != name);
        Ok(())
    }

    async fn detach_network(
        &self,
        service: &str,
        network: &str,
        ownership: &BTreeMap<String, String>,
    ) -> Result<(), DockerError> {
        let _probe = self.mutations.enter().await;
        let mut observed = self.observed.lock().await;
        let Some(existing) = observed
            .services
            .iter_mut()
            .find(|existing| existing.name == service)
        else {
            return Ok(());
        };
        Self::check_owned(Some(&existing.labels), ownership)?;
        existing
            .networks
            .retain(|attachment| attachment.network != network);
        Ok(())
    }

    async fn withdraw_ports(
        &self,
        service: &str,
        keep: &BTreeSet<u16>,
        ownership: &BTreeMap<String, String>,
    ) -> Result<(), DockerError> {
        let _probe = self.mutations.enter().await;
        let mut observed = self.observed.lock().await;
        let Some(existing) = observed
            .services
            .iter_mut()
            .find(|existing| existing.name == service)
        else {
            return Ok(());
        };
        Self::check_owned(Some(&existing.labels), ownership)?;
        existing
            .published
            .retain(|port| keep.contains(&port.published.get()));
        Ok(())
    }

    async fn start_job(&self, job: &piqueld_core::DesiredJobRun) -> Result<(), DockerError> {
        let _probe = self.mutations.enter().await;
        if self.conflicting_job.lock().await.as_deref() == Some(job.logical_name.as_str()) {
            return Err(DockerError::OwnershipConflict);
        }
        let observed = self.observed.lock().await;
        self.job_starts.lock().await.push(JobStart {
            job: job.logical_name.to_string(),
            services: observed
                .services
                .iter()
                .filter(|service| service.replicas > 0)
                .count(),
            networks: observed.networks.len(),
            volumes: observed.volumes.len(),
        });
        self.rollout
            .lock()
            .await
            .push(format!("job {}", job.logical_name));
        self.jobs.lock().await.insert(
            job.container.name.to_string(),
            JobRunState::of(job, self.job_exit.load(Ordering::SeqCst)),
        );
        if self.lose_job_start.swap(false, Ordering::SeqCst) {
            return Err(DockerError::Request("start job"));
        }
        Ok(())
    }

    async fn job_status(
        &self,
        job: &piqueld_core::DesiredJobRun,
    ) -> Result<JobStatus, DockerError> {
        let Some(JobRunState {
            exit_code,
            deadline,
            ..
        }) = self.run(job).await
        else {
            return Ok(JobStatus::Missing);
        };
        if self.fail_job_status.load(Ordering::SeqCst) {
            return Err(DockerError::Request("inspect job"));
        }
        if self.hold_jobs.load(Ordering::SeqCst) {
            return Ok(JobStatus::Running {
                deadline: Some(deadline),
            });
        }
        Ok(JobStatus::Finished {
            exit_code: Some(exit_code),
            error: (exit_code != 0).then(|| format!("task: non-zero exit ({exit_code})")),
        })
    }

    /// Every run prints `migrated`; an operation without a run has no output.
    async fn job_output(
        &self,
        job: &piqueld_core::DesiredJobRun,
    ) -> Result<JobOutput, DockerError> {
        self.job_output_reads.add();
        drop(self.hold_job_output.lock().await);
        if self.fail_job_output.load(Ordering::SeqCst) {
            return Err(DockerError::Request("read job output"));
        }
        if self.run(job).await.is_none() {
            return Ok(JobOutput::default());
        }
        Ok(JobOutput {
            chunks: vec![(piqueld_core::api::LogStream::Stdout, b"migrated\n".to_vec())],
            truncated: self.truncate_job_output.load(Ordering::SeqCst),
        })
    }

    /// Removes the selected runs `ownership`'s environment owns, by the
    /// adapter's job ownership check; other runs are left alone.
    async fn remove_jobs(
        &self,
        ownership: &BTreeMap<String, String>,
        runs: JobRuns<'_>,
    ) -> Result<(), DockerError> {
        if matches!(runs, JobRuns::Of(_)) {
            self.job_cleanups.add();
            let _held = self.hold_job_cleanup.lock().await;
            if self.fail_job_cleanup.load(Ordering::SeqCst) {
                return Err(DockerError::Request("remove jobs"));
            }
        }
        self.jobs.lock().await.retain(|name, run| {
            !(runs.selects(Some(&run.operation))
                && BollardDocker::check_ownership(
                    run.labels.clone().into_iter().collect(),
                    ownership,
                    ResourceKind::Job,
                    name,
                )
                .is_ok())
        });
        Ok(())
    }

    async fn wait_jobs_stopped(
        &self,
        _ownership: &BTreeMap<String, String>,
        _runs: JobRuns<'_>,
    ) -> Result<(), DockerError> {
        self.job_stop_waits.add();
        let _held = self.hold_job_stop.lock().await;
        Ok(())
    }

    async fn wait_services_stopped(
        &self,
        _job: &piqueld_core::DesiredJobRun,
    ) -> Result<(), DockerError> {
        Ok(())
    }

    async fn remove_network(
        &self,
        name: &str,
        ownership: &BTreeMap<String, String>,
    ) -> Result<(), DockerError> {
        if self.deny_network_removal.load(Ordering::Relaxed) {
            return Err(DockerError::OwnershipConflict);
        }
        let _probe = self.mutations.enter().await;
        let mut observed = self.observed.lock().await;
        let existing = observed
            .networks
            .iter()
            .find(|network| network.name == name);
        Self::check_owned(existing.map(|network| &network.labels), ownership)?;
        if Self::attached(&observed.services, name) {
            return Err(DockerError::Request("remove a network in use"));
        }
        if existing.is_some()
            && self
                .releasing_networks
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                })
                .is_ok()
        {
            return Err(DockerError::NetworkInUse(
                bollard::errors::Error::DockerResponseServerError {
                    status_code: 400,
                    message: format!("network {name} is in use by task"),
                },
            ));
        }
        observed.networks.retain(|network| network.name != name);
        Ok(())
    }

    async fn volumes(&self, instance: &InstanceId) -> Result<Vec<ManagedVolume>, DockerError> {
        let _probe = self.observations.enter().await;
        Ok(self
            .observed
            .lock()
            .await
            .volumes
            .iter()
            .filter_map(|volume| ManagedVolume::of(&volume.name, &volume.labels, instance))
            .collect())
    }

    /// Every volume uses no space.
    async fn volume_sizes(&self) -> Result<BTreeMap<String, u64>, DockerError> {
        let _probe = self.observations.enter().await;
        if self.fail_observations.load(Ordering::SeqCst) {
            return Err(DockerError::Unavailable("measuring volumes"));
        }
        Ok(self
            .observed
            .lock()
            .await
            .volumes
            .iter()
            .map(|volume| (volume.name.clone(), 0))
            .collect())
    }

    async fn remove_volume(
        &self,
        name: &str,
        ownership: &BTreeMap<String, String>,
    ) -> Result<(), DockerError> {
        let _probe = self.mutations.enter().await;
        let mut observed = self.observed.lock().await;
        let existing = observed.volumes.iter().find(|volume| volume.name == name);
        Self::check_owned(existing.map(|volume| &volume.labels), ownership)?;
        observed.volumes.retain(|volume| volume.name != name);
        Ok(())
    }
}
