//! Scenarios every [`DockerApi`] adapter passes, so `FakeDocker`, which the
//! controller tests run against, behaves like the real Engine where the
//! controller relies on it. `fake_docker/main.rs` runs them against the fake
//! and `docker_integration.rs` against an isolated Engine: each declares one
//! test per scenario through [`scenarios`].

use crate::poll::eventually;
use piqueld::operations::OperationError;
use piqueld_core::api::LogStream;
use piqueld_core::exec::{ExecCommand, ExecRequest};
use piqueld_core::manifest::{JobVolumeAccess, ValidatedHealthCheck};
use piqueld_core::observability::DiagnosticCode;
use piqueld_core::resource::{
    Convergence, DesiredNetwork, DesiredService, DesiredVolume, JOB_LABEL, ObservedApplication,
    ObservedService, Ownership, ResolvedSource, SERVICE_LABEL, TaskState,
};
use piqueld_core::{EnvironmentId, InstanceId, ResourceKind};
use piqueld_docker::{DockerApi, DockerError, Exec, ExecIo, JobOutput, JobRuns, JobStatus};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

/// The image every service and job runs.
pub(crate) const IMAGE: &str = "alpine:3.20";
/// A tag of [`IMAGE`]'s repository that doesn't exist.
pub(crate) const MISSING_IMAGE: &str = "alpine:piqueld-missing";
/// [`IMAGE`]'s repository, named by Docker Hub's registry endpoint. Docker
/// doesn't normalize this name to [`IMAGE`]'s, so it is another repository
/// serving the same images, from Docker Hub.
pub(crate) const HUB_ALIAS: &str = "registry-1.docker.io/library/alpine";

/// How long a scenario waits for the Engine to apply a change; the fake
/// applies each at once.
const CONVERGENCE: Duration = Duration::from_mins(2);
/// How often a scenario checks whether a change was applied.
const POLL: Duration = Duration::from_millis(250);

/// Calls `$test!(scenario)` for every scenario of [`Contract`], so each test
/// binary declares the same tests.
macro_rules! scenarios {
    ($test:ident) => {
        $test!(ensured_resources_are_observed_and_ensuring_again_changes_nothing);
        $test!(service_updates_are_observed);
        $test!(hardened_services_are_observed);
        $test!(detaching_a_network_changes_only_the_service_networks);
        $test!(published_ports_move_between_services_until_withdrawn);
        $test!(removing_services_and_networks_is_idempotent);
        $test!(secrets_are_only_changed_by_their_owner);
        $test!(missing_images_are_rejected);
        $test!(pinned_references_resolve_to_their_digest);
        $test!(an_image_in_two_repositories_lists_both_digests);
        $test!(job_runs_report_their_status_and_output_per_operation);
        $test!(observations_report_only_their_environment);
        $test!(observations_report_volumes_named_like_their_environment);
        $test!(observations_list_resources_in_name_order);
        $test!(removing_job_runs_removes_only_the_selected_runs_of_their_environment);
        $test!(commands_run_in_a_running_task_of_their_own_service);
        $test!(commands_need_a_running_task);
    };
}
pub(crate) use scenarios;

/// One environment of the `integration-instance` installation, and the
/// resources piqueld desires for it.
pub(crate) struct Environment {
    /// Its ID, unique to this run.
    pub app: EnvironmentId,
    /// Ownership labels of its networks, volumes, and jobs.
    pub labels: BTreeMap<String, String>,
    /// [`IMAGE`], resolved to a repository digest.
    pub image: String,
}

impl Environment {
    /// A new environment whose services run [`IMAGE`] as `docker` resolves it.
    pub(crate) async fn new(docker: &impl DockerApi) -> Self {
        Self::named(docker, format!("app-{}", uuid::Uuid::now_v7().simple())).await
    }

    /// A new environment whose ID starts with this one's, so its resources'
    /// names start with this one's readable name prefix.
    pub(crate) async fn look_alike(&self, docker: &impl DockerApi) -> Self {
        Self::named(docker, format!("{}-look-alike", self.app)).await
    }

    /// The environment `app`, whose services run [`IMAGE`] as `docker`
    /// resolves it.
    async fn named(docker: &impl DockerApi, app: String) -> Self {
        let app = EnvironmentId::parse(app).expect("the environment id parses");
        let mut labels = Ownership::scope(
            &InstanceId::parse("integration-instance").expect("the instance id parses"),
            &app,
        );
        labels.insert(
            piqueld_core::resource::SPEC_HASH_LABEL.into(),
            format!("sha256:{}", "a".repeat(64)),
        );
        Self {
            image: docker
                .resolve_image(IMAGE)
                .await
                .expect("resolve image succeeds"),
            app,
            labels,
        }
    }

    /// The installation that owns its resources.
    pub(crate) fn instance(&self) -> InstanceId {
        InstanceId::parse(&self.labels[piqueld_core::resource::INSTANCE_LABEL])
            .expect("the instance id parses")
    }

    /// The labels secrets of the environment carry.
    pub(crate) fn secret_labels(&self) -> BTreeMap<String, String> {
        Ownership::scope(&self.instance(), &self.app)
    }

    /// The name of its secret.
    pub(crate) fn secret_name(&self) -> String {
        format!("piqueld-secret-{}", self.app)
    }

    /// Its private network.
    pub(crate) fn network(&self) -> DesiredNetwork {
        DesiredNetwork {
            name: piqueld_core::DockerNetworkName::parse(
                self.app.docker_resource_name(ResourceKind::Network, None),
            )
            .expect("the docker network name parses"),
            labels: self.labels.clone(),
        }
    }

    /// Its `data` volume.
    pub(crate) fn volume(&self) -> DesiredVolume {
        self.named_volume("data")
    }

    /// Its volume `name`.
    pub(crate) fn named_volume(&self, name: &str) -> DesiredVolume {
        DesiredVolume {
            logical_name: piqueld_core::VolumeName::parse(name).expect("the volume name parses"),
            name: piqueld_core::DockerVolumeName::parse(
                self.app
                    .docker_resource_name(ResourceKind::Volume, Some(name)),
            )
            .expect("the docker volume name parses"),
            labels: self.labels.clone(),
        }
    }

    /// Its `data` volume, mounted writable at `/data`.
    pub(crate) fn data_mount(&self) -> piqueld_core::DesiredMount {
        piqueld_core::DesiredMount {
            volume_name: self.volume().name,
            target: "/data".into(),
            read_only: false,
        }
    }

    /// Its service `name`: one healthy replica of [`IMAGE`] that sleeps,
    /// attached to its network.
    pub(crate) fn service(&self, name: &str) -> DesiredService {
        let mut labels = self.labels.clone();
        labels.insert(SERVICE_LABEL.into(), name.into());
        DesiredService {
            link_aliases: BTreeMap::new(),
            secrets: Vec::new(),
            files: Vec::new(),
            logical_name: piqueld_core::ServiceName::parse(name).expect("the service name parses"),
            name: piqueld_core::DockerServiceName::parse(
                self.app
                    .docker_resource_name(ResourceKind::Service, Some(name)),
            )
            .expect("the docker service name parses"),
            source: ResolvedSource::parse_image(IMAGE, self.image.clone())
                .expect("the image source parses"),
            replicas: 1,
            environment: BTreeMap::new(),
            command: vec!["/bin/sh".into()],
            arguments: vec!["-c".into(), "while true; do sleep 1; done".into()],
            mounts: Vec::new(),
            healthcheck: Some(Self::passing_healthcheck()),
            resources: None,
            networks: vec![self.network().name],
            labels,
            depends_on: Vec::new(),
            rollout: piqueld_core::manifest::ValidatedRollout::default(),
            receives_telemetry: false,
            telemetry: None,
            ports: Vec::new(),
            published: Vec::new(),
            security: piqueld_core::manifest::ServiceSecurity::default(),
        }
    }

    /// A command health check that passes every second.
    pub(crate) fn passing_healthcheck() -> ValidatedHealthCheck {
        ValidatedHealthCheck::Command {
            command: vec!["true".into()],
            interval_seconds: 1,
            timeout_seconds: 1,
            start_period_seconds: 0,
            retries: 3,
        }
    }

    /// The `migrate` job's run by `operation`, derived from `service` as
    /// piqueld derives jobs, running `script` with `volume_access` to the
    /// `data` volume, mounted writable at `/data`, and stopping `service`
    /// first when `stop_service` is set.
    pub(crate) fn job(
        &self,
        service: &DesiredService,
        operation: &str,
        script: &str,
        volume_access: JobVolumeAccess,
        stop_service: bool,
    ) -> piqueld_core::DesiredJobRun {
        let name = piqueld_core::JobName::parse("migrate").expect("the job name parses");
        let mut container = service.clone();
        container.mounts = vec![self.data_mount()];
        container.name = piqueld_core::DockerServiceName::for_job(&self.app, &name);
        container.command = vec!["/bin/sh".into(), "-c".into(), script.into()];
        container.arguments.clear();
        container.healthcheck = None;
        container.labels = self.labels.clone();
        container.labels.insert(JOB_LABEL.into(), name.to_string());
        piqueld_core::DesiredJob {
            logical_name: name,
            run: piqueld_core::manifest::JobRun::BeforeRollout,
            timeout_seconds: 60,
            volume_access,
            stop_service,
            container,
        }
        .for_operation(operation)
    }

    /// The `migrate` job's run by `operation`, which prints `migrated`.
    pub(crate) fn migration(&self, operation: &str) -> piqueld_core::DesiredJobRun {
        self.job(
            &self.service("web"),
            operation,
            "echo migrated",
            JobVolumeAccess::ReadOnly,
            false,
        )
    }
}

/// An adapter and the environment a scenario changes through it.
pub(crate) struct Contract<D> {
    docker: D,
    environment: Environment,
}

impl<D: DockerApi> Contract<D> {
    /// A scenario of a new environment in `docker`.
    pub(crate) async fn new(docker: D) -> Self {
        let environment = Environment::new(&docker).await;
        Self {
            docker,
            environment,
        }
    }

    /// Ensured resources are observed as desired, with their labels, and the
    /// service converged with healthy running tasks; ensuring them again
    /// changes nothing Docker reports.
    pub(crate) async fn ensured_resources_are_observed_and_ensuring_again_changes_nothing(&self) {
        let service = self.ensure_web(&self.environment).await;
        let observed = self.converged(&service).await;
        let network = self.environment.network();
        let volume = self.environment.volume();
        assert!(observed.networks.iter().any(|observed| {
            observed.name == network.name.as_str()
                && observed.labels == network.labels
                && observed.runtime_configuration_matches
        }));
        assert!(observed.volumes.iter().any(|observed| {
            observed.name == volume.name.as_str()
                && observed.labels == volume.labels
                && observed.runtime_configuration_matches
        }));
        let sizes = self
            .docker
            .volume_sizes()
            .await
            .expect("measuring volumes succeeds");
        assert!(sizes.contains_key(volume.name.as_str()));

        self.docker
            .ensure_network(&network)
            .await
            .expect("ensure network succeeds");
        self.docker
            .ensure_volume(&volume)
            .await
            .expect("ensure volume succeeds");
        self.docker
            .ensure_service(&service)
            .await
            .expect("ensure service succeeds");
        assert_eq!(self.observe().await, observed);
    }

    /// An updated service is observed with the change once it converged.
    pub(crate) async fn service_updates_are_observed(&self) {
        let service = self.ensure_web(&self.environment).await;
        self.converged(&service).await;
        let mut updated = service.clone();
        updated.replicas = 2;
        updated.environment = BTreeMap::from([("MODE".into(), "updated".into())]);
        self.docker
            .ensure_service(&updated)
            .await
            .expect("ensure service succeeds");
        let observed = self.converged(&updated).await;
        assert_eq!(
            Self::service(&observed, &updated).drift(&service),
            ["replicas", "environment"]
        );
    }

    /// A service with every security setting on converges, healthy, and is
    /// observed with them; without them, it is `security` drift.
    pub(crate) async fn hardened_services_are_observed(&self) {
        let plain = self.ensure_web(&self.environment).await;
        let hardened = DesiredService {
            security: piqueld_core::manifest::ServiceSecurity {
                user: Some("65534:65534".parse().expect("the value parses")),
                read_only_root: true,
                drop_capabilities: true,
                no_new_privileges: true,
            },
            ..plain.clone()
        };
        self.docker
            .ensure_service(&hardened)
            .await
            .expect("ensure service succeeds");
        let observed = self.converged(&hardened).await;
        assert_eq!(
            Self::service(&observed, &hardened).drift(&plain),
            ["security"]
        );
    }

    /// Detaching a network changes only the service's networks. A missing
    /// service or network, or one already detached, counts as detached.
    pub(crate) async fn detaching_a_network_changes_only_the_service_networks(&self) {
        let service = self.ensure_web(&self.environment).await;
        self.converged(&service).await;
        let network = self.environment.network();
        let detach = async |service: &str, network: &str| {
            self.docker
                .detach_network(service, network, &self.environment.labels)
                .await
                .expect("detach network succeeds");
        };
        let drift = async || {
            let observed = self.observe().await;
            Self::service(&observed, &service).drift(&service)
        };
        detach(service.name.as_str(), network.name.as_str()).await;
        assert_eq!(drift().await, ["networks"]);
        detach(service.name.as_str(), network.name.as_str()).await;
        detach(service.name.as_str(), "piqueld-missing-network").await;
        detach(
            self.environment.service("missing").name.as_str(),
            network.name.as_str(),
        )
        .await;
        assert_eq!(drift().await, ["networks"]);
    }

    /// A service publishing a host port converges and is observed as desired.
    /// Once it is updated to publish none, or removed, another service of its
    /// environment passes the port check and takes the port at once, while
    /// the first one's task may still be stopping, and converges. Withdrawing
    /// the port leaves it publishing none, which is `ports` drift, and
    /// withdrawing it again changes nothing.
    pub(crate) async fn published_ports_move_between_services_until_withdrawn(&self) {
        self.ensure_storage(&self.environment).await;
        let port = |value: u16| std::num::NonZeroU16::new(value).expect("the port is nonzero");
        let published = 30_000
            + u16::try_from(uuid::Uuid::now_v7().as_u128() % 20_000).expect("the offset fits");
        let take = async |name: &str| {
            let service = DesiredService {
                published: vec![piqueld_core::manifest::ValidatedPublishedPort {
                    published: port(published),
                    target: port(8080),
                }],
                ..self.environment.service(name)
            };
            self.docker
                .check_ports(&service, &[])
                .await
                .expect("a port its environment releases is free");
            self.docker
                .ensure_service(&service)
                .await
                .expect("ensure service succeeds");
            self.converged(&service).await;
            service
        };
        let web = take("web").await;
        self.docker
            .ensure_service(&self.environment.service("web"))
            .await
            .expect("ensure service succeeds");
        let mail = take("mail").await;
        self.docker
            .remove_service(mail.name.as_str(), &self.environment.labels)
            .await
            .expect("remove service succeeds");
        let service = take("smtp").await;
        assert_eq!(Self::service(&self.observe().await, &web).published, []);
        let withdraw = async || {
            self.docker
                .withdraw_ports(
                    service.name.as_str(),
                    &BTreeSet::new(),
                    &self.environment.labels,
                )
                .await
                .expect("withdraw ports succeeds");
        };
        withdraw().await;
        withdraw().await;
        let observed = self.observe().await;
        assert_eq!(Self::service(&observed, &service).published, []);
        assert_eq!(
            Self::service(&observed, &service).drift(&service),
            ["ports"]
        );
    }

    /// A network fails removal, as a retryable request, while a service is
    /// attached to it. Once removed, services and networks are no longer
    /// observed, and removing them again succeeds. While Swarm still
    /// releases the network, removing it fails with an error the controller
    /// retries for longer (see [`DockerError::releases_network`]); once that
    /// succeeds after the network was deleted, it is no longer observed.
    pub(crate) async fn removing_services_and_networks_is_idempotent(&self) {
        let service = self.ensure_web(&self.environment).await;
        self.converged(&service).await;
        let network = self.environment.network();
        let labels = &self.environment.labels;
        let in_use = self
            .docker
            .remove_network(network.name.as_str(), labels)
            .await
            .expect_err("a network services are attached to stays");
        assert!(!in_use.releases_network(), "{in_use:?}");
        assert_eq!(
            Self::diagnostic(in_use),
            DiagnosticCode::DockerRequestFailed
        );

        self.docker
            .remove_service(service.name.as_str(), labels)
            .await
            .expect("remove service succeeds");
        self.docker
            .remove_service(service.name.as_str(), labels)
            .await
            .expect("remove service succeeds");
        let remove = async |expected: &str| {
            self.until(expected, async || {
                match self
                    .docker
                    .remove_network(network.name.as_str(), labels)
                    .await
                {
                    Ok(()) => Some(()),
                    Err(error) if error.releases_network() => {
                        assert_eq!(Self::diagnostic(error), DiagnosticCode::DockerRequestFailed);
                        None
                    }
                    Err(error) => panic!("removing the network failed: {error:?}"),
                }
            })
            .await;
        };
        remove("the network is removed").await;
        remove("the network is gone").await;
        let observed = self.observe().await;
        assert!(
            observed.services.is_empty() && observed.networks.is_empty(),
            "{observed:?}"
        );
        self.docker
            .remove_network(network.name.as_str(), labels)
            .await
            .expect("remove network succeeds");
    }

    /// A secret keeps its owner: another environment can neither take it
    /// over nor remove it, and its owner can remove it once, after which its
    /// name is free.
    pub(crate) async fn secrets_are_only_changed_by_their_owner(&self) {
        let name = self.environment.secret_name();
        let names = std::slice::from_ref(&name);
        let owner = self.environment.secret_labels();
        let foreign = Ownership::scope(
            &InstanceId::parse("another-instance").expect("the instance id parses"),
            &self.environment.app,
        );
        self.docker
            .ensure_secret(&name, b"one", &owner)
            .await
            .expect("ensure secret succeeds");
        self.docker
            .ensure_secret(&name, b"two", &owner)
            .await
            .expect("ensure secret succeeds");
        assert!(matches!(
            self.docker.ensure_secret(&name, b"one", &foreign).await,
            Err(DockerError::OwnershipConflict)
        ));
        assert!(matches!(
            self.docker.remove_secrets(names, &foreign).await,
            Err(DockerError::OwnershipConflict)
        ));
        self.docker
            .remove_secrets(names, &owner)
            .await
            .expect("remove secrets succeeds");
        self.docker
            .remove_secrets(names, &owner)
            .await
            .expect("remove secrets succeeds");
        self.docker
            .ensure_secret(&name, b"one", &foreign)
            .await
            .expect("ensure secret succeeds");
        self.docker
            .remove_secrets(names, &foreign)
            .await
            .expect("remove secrets succeeds");
    }

    /// Resolving a tag the registry doesn't have is rejected, so the
    /// controller doesn't retry it.
    pub(crate) async fn missing_images_are_rejected(&self) {
        let error = self
            .docker
            .resolve_image(MISSING_IMAGE)
            .await
            .expect_err("a missing tag doesn't resolve");
        assert_eq!(
            Self::diagnostic(error),
            DiagnosticCode::ImageResolutionRejected
        );
    }

    /// A digest-pinned reference resolves to that digest, in [`IMAGE`]'s
    /// repository as in another one serving the image, as the controller
    /// pulls a stored digest again.
    pub(crate) async fn pinned_references_resolve_to_their_digest(&self) {
        let image = &self.environment.image;
        assert_eq!(
            self.docker
                .resolve_image(image)
                .await
                .expect("resolve image succeeds"),
            *image
        );
        let aliased = self.aliased();
        assert_eq!(
            self.docker
                .resolve_image(&aliased)
                .await
                .expect("resolve image succeeds"),
            aliased
        );
    }

    /// An image pulled from two repositories is listed once, with both
    /// repositories' digests, from either image store.
    pub(crate) async fn an_image_in_two_repositories_lists_both_digests(&self) {
        let aliased = self
            .docker
            .resolve_image(&self.aliased())
            .await
            .expect("resolve image succeeds");
        let resolved = [self.environment.image.as_str(), aliased.as_str()];
        let images = self.docker.images().await.expect("images succeeds");
        let listed = images
            .iter()
            .map(|image| {
                image
                    .repo_digests
                    .iter()
                    .map(piqueld_core::RepositoryDigest::as_str)
                    .filter(|digest| resolved.contains(digest))
                    .collect::<Vec<_>>()
            })
            .filter(|digests| !digests.is_empty())
            .collect::<Vec<_>>();
        assert_eq!(listed, [resolved]);
    }

    /// A job's run is missing, without output, until its operation starts
    /// it, then finishes with its exit code and output. Another operation's
    /// run replaces it, and removing every run leaves none.
    pub(crate) async fn job_runs_report_their_status_and_output_per_operation(&self) {
        self.ensure_storage(&self.environment).await;
        let first = self.environment.migration("operation-1");
        let second = self.environment.migration("operation-2");
        self.missing(&first).await;

        self.docker
            .start_job(&first)
            .await
            .expect("start job succeeds");
        self.succeeded(&first).await;

        self.docker
            .start_job(&second)
            .await
            .expect("start job succeeds");
        self.missing(&first).await;
        self.succeeded(&second).await;
        self.docker
            .remove_jobs(&self.environment.labels, JobRuns::All)
            .await
            .expect("remove jobs succeeds");
        self.missing(&second).await;
    }

    /// Removing job runs removes only the selected runs of the environment
    /// the ownership labels name, so other environments keep theirs.
    pub(crate) async fn removing_job_runs_removes_only_the_selected_runs_of_their_environment(
        &self,
    ) {
        let other = Environment::new(&self.docker).await;
        let ours = self.environment.migration("operation-1");
        let theirs = other.migration("operation-1");
        for (environment, run) in [(&self.environment, &ours), (&other, &theirs)] {
            self.ensure_storage(environment).await;
            self.docker
                .start_job(run)
                .await
                .expect("start job succeeds");
        }
        let labels = &self.environment.labels;
        for unselected in [JobRuns::Of("operation-2"), JobRuns::Except("operation-1")] {
            self.docker
                .remove_jobs(labels, unselected)
                .await
                .expect("remove jobs succeeds");
            self.succeeded(&ours).await;
        }
        self.docker
            .remove_jobs(labels, JobRuns::All)
            .await
            .expect("remove jobs succeeds");
        self.missing(&ours).await;
        self.succeeded(&theirs).await;
    }

    /// Observing an environment reports none of another's resources.
    pub(crate) async fn observations_report_only_their_environment(&self) {
        let other = Environment::new(&self.docker).await;
        assert_ne!(other.app, self.environment.app);
        let service = self.ensure_web(&self.environment).await;
        self.ensure_web(&other).await;
        assert_eq!(
            Self::names(&self.observe().await),
            [
                service.name.to_string(),
                self.environment.network().name.to_string(),
                self.environment.volume().name.to_string()
            ]
        );
    }

    /// Observing an environment also reports another's volume whose name
    /// starts with its readable name prefix: a volume name doesn't say whose
    /// it is, so observation doesn't trust its labels alone to drop it, and
    /// planning sees the foreign volume (and ignores it, as its name isn't
    /// one this environment wants). That environment's network and service,
    /// named for their owner, aren't reported.
    pub(crate) async fn observations_report_volumes_named_like_their_environment(&self) {
        let look_alike = self.environment.look_alike(&self.docker).await;
        self.ensure_web(&look_alike).await;
        assert_eq!(
            Self::names(&self.observe().await),
            [look_alike.volume().name.to_string()]
        );
    }

    /// An observation lists each kind of resource in name order, whatever
    /// order they were created and Docker lists them in, so observing an
    /// unchanged environment twice gives equal observations. Other
    /// environments' volumes are among them, in name order too.
    pub(crate) async fn observations_list_resources_in_name_order(&self) {
        let other = Environment::new(&self.docker).await;
        let mut networks = [
            self.environment.network(),
            DesiredNetwork {
                name: piqueld_core::DockerNetworkName::for_ingress(&self.environment.app),
                ..self.environment.network()
            },
        ];
        let mut volumes = ["alpha", "data", "zeta"].map(|name| self.environment.named_volume(name));
        let mut other_volumes = ["alpha", "data", "zeta"].map(|name| other.named_volume(name));
        let mut services = ["alpha", "zeta"].map(|name| self.environment.service(name));
        networks.sort_by(|a, b| b.name.cmp(&a.name));
        volumes.sort_by(|a, b| b.name.cmp(&a.name));
        other_volumes.sort_by(|a, b| b.name.cmp(&a.name));
        services.sort_by(|a, b| b.name.cmp(&a.name));
        for network in &networks {
            self.docker
                .ensure_network(network)
                .await
                .expect("ensure network succeeds");
        }
        for volume in volumes.iter().chain(&other_volumes) {
            self.docker
                .ensure_volume(volume)
                .await
                .expect("ensure volume succeeds");
        }
        for service in &services {
            self.docker
                .ensure_service(service)
                .await
                .expect("ensure service succeeds");
        }
        let observed = self.observe().await;
        assert_eq!(
            Self::names(&observed),
            services
                .iter()
                .rev()
                .map(|service| service.name.to_string())
                .chain(
                    networks
                        .iter()
                        .rev()
                        .map(|network| network.name.to_string())
                )
                .chain(volumes.iter().rev().map(|volume| volume.name.to_string()))
                .collect::<Vec<_>>()
        );
        let other_names = other_volumes
            .iter()
            .rev()
            .map(|volume| volume.name.to_string())
            .collect::<Vec<_>>();
        assert_eq!(
            observed
                .other_volumes
                .iter()
                .map(|volume| volume.name.clone())
                .filter(|name| other_names.contains(name))
                .collect::<Vec<_>>(),
            other_names
        );
        assert!(
            observed
                .other_volumes
                .is_sorted_by_key(|volume| &volume.name)
        );
    }

    /// A command runs in its service's running task: `true` prints nothing
    /// and exits with 0. A service the environment doesn't have, or that
    /// another installation owns, has no task to run one in.
    pub(crate) async fn commands_run_in_a_running_task_of_their_own_service(&self) {
        let service = self.ensure_web(&self.environment).await;
        self.converged(&service).await;
        let instance = self.environment.instance();
        let exec = self
            .create_exec(&instance, "web")
            .await
            .expect("web runs a task");
        let (_, input) = tokio::sync::mpsc::channel(1);
        let (output, mut printed) = tokio::sync::mpsc::channel(16);
        let io = ExecIo {
            input,
            output,
            stop: tokio_util::sync::CancellationToken::new(),
        };
        assert_eq!(
            self.docker
                .run_exec(&exec, io)
                .await
                .expect("run exec succeeds"),
            0
        );
        assert!(printed.recv().await.is_none(), "true prints nothing");
        assert!(self.create_exec(&instance, "missing").await.is_none());
        let other = InstanceId::parse("another-instance").expect("the instance id parses");
        assert!(self.create_exec(&other, "web").await.is_none());
    }

    /// A service with no running task, once scaled to zero replicas, has no
    /// task to run a command in.
    pub(crate) async fn commands_need_a_running_task(&self) {
        let mut service = self.ensure_web(&self.environment).await;
        self.converged(&service).await;
        service.replicas = 0;
        self.docker
            .ensure_service(&service)
            .await
            .expect("ensure service succeeds");
        let instance = self.environment.instance();
        self.until("web has no running task", async || {
            self.create_exec(&instance, "web")
                .await
                .is_none()
                .then_some(())
        })
        .await;
    }

    /// The command `true`, created in the environment's service `service` as
    /// installation `instance` runs it.
    async fn create_exec(&self, instance: &InstanceId, service: &str) -> Option<Exec> {
        let request = ExecRequest {
            service: piqueld_core::ServiceName::parse(service).expect("the service name parses"),
            command: ExecCommand::parse(vec!["true".into()]).expect("the exec command parses"),
            stdin: false,
            tty: None,
        };
        self.docker
            .create_exec(instance, &self.environment.app, &request)
            .await
            .expect("create exec succeeds")
    }

    /// Ensures the network and volume of `environment`.
    async fn ensure_storage(&self, environment: &Environment) {
        self.docker
            .ensure_network(&environment.network())
            .await
            .expect("ensure network succeeds");
        self.docker
            .ensure_volume(&environment.volume())
            .await
            .expect("ensure volume succeeds");
    }

    /// Ensures the network, volume, and `web` service of `environment`.
    async fn ensure_web(&self, environment: &Environment) -> DesiredService {
        let service = environment.service("web");
        self.ensure_storage(environment).await;
        self.docker
            .ensure_service(&service)
            .await
            .expect("ensure service succeeds");
        service
    }

    /// Waits until `service` is observed as desired and converged, with its
    /// replicas running healthy, and returns the observation.
    async fn converged(&self, service: &DesiredService) -> ObservedApplication {
        self.until("the service converges", async || {
            let observed = self.observe().await;
            let current = observed
                .services
                .iter()
                .find(|observed| observed.name == service.name.as_str())?;
            let running = current
                .tasks
                .iter()
                .filter(|task| task.desired_running)
                .collect::<Vec<_>>();
            (current.matches(service)
                && current.convergence == Convergence::Converged
                && running.len() == usize::from(service.replicas)
                && running
                    .iter()
                    .all(|task| task.state == TaskState::Running && task.healthy == Some(true)))
            .then_some(observed)
        })
        .await
    }

    /// Waits until `job` stopped, and checks that it succeeded and printed
    /// `migrated`.
    async fn succeeded(&self, job: &piqueld_core::DesiredJobRun) {
        let status = self
            .until("the job finishes", async || {
                match self
                    .docker
                    .job_status(job)
                    .await
                    .expect("job status succeeds")
                {
                    JobStatus::Running { .. } => None,
                    JobStatus::Missing => panic!("{} has no run", job.operation()),
                    status @ JobStatus::Finished { .. } => Some(status),
                }
            })
            .await;
        assert_eq!(
            status,
            JobStatus::Finished {
                exit_code: Some(0),
                error: None
            }
        );
        assert_eq!(
            self.docker
                .job_output(job)
                .await
                .expect("job output succeeds"),
            JobOutput {
                chunks: vec![(LogStream::Stdout, b"migrated\n".to_vec())],
                truncated: false,
            }
        );
    }

    /// Checks that `job` has no run, and so no output.
    async fn missing(&self, job: &piqueld_core::DesiredJobRun) {
        assert_eq!(
            self.docker
                .job_status(job)
                .await
                .expect("job status succeeds"),
            JobStatus::Missing
        );
        assert_eq!(
            self.docker
                .job_output(job)
                .await
                .expect("job output succeeds"),
            JobOutput::default()
        );
    }

    /// Checks `check` until it returns `Some`, within [`CONVERGENCE`], and
    /// fails as not reaching `expected` otherwise. Each adapter changes
    /// Docker through this, the Engine eventually and the fake at once.
    async fn until<T>(&self, expected: &str, check: impl AsyncFnMut() -> Option<T>) -> T {
        eventually(CONVERGENCE, POLL, check)
            .await
            .unwrap_or_else(|| panic!("timed out waiting until {expected}"))
    }

    /// The environment's image, pinned in [`HUB_ALIAS`].
    fn aliased(&self) -> String {
        let (_, digest) = self
            .environment
            .image
            .split_once('@')
            .expect("the separator is present");
        format!("{HUB_ALIAS}@{digest}")
    }

    /// The environment as Docker reports it.
    async fn observe(&self) -> ObservedApplication {
        self.docker
            .observe(&self.environment.app)
            .await
            .expect("observe succeeds")
    }

    /// The names of the services, networks, and volumes in `observed`.
    fn names(observed: &ObservedApplication) -> Vec<String> {
        observed
            .services
            .iter()
            .map(|service| service.name.clone())
            .chain(observed.networks.iter().map(|network| network.name.clone()))
            .chain(observed.volumes.iter().map(|volume| volume.name.clone()))
            .collect()
    }

    /// `service` in `observed`.
    fn service<'a>(
        observed: &'a ObservedApplication,
        service: &DesiredService,
    ) -> &'a ObservedService {
        observed
            .services
            .iter()
            .find(|observed| observed.name == service.name.as_str())
            .unwrap_or_else(|| panic!("{} is observed", service.name))
    }

    /// How the controller classifies `error`.
    fn diagnostic(error: DockerError) -> DiagnosticCode {
        OperationError::from(error).diagnostic_code()
    }
}
