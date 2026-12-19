//! Environments of one application, and the networks and sockets that link applications together.

use super::*;
use piqueld_core::wait::poll_until;

/// Two independently deployed environments exercising the shared Docker backend.
struct EnvironmentHarness {
    harness: ControllerHarness,
    applications: TestApplications,
    production: EnvironmentId,
    staging: EnvironmentId,
    generation: u64,
}

impl EnvironmentHarness {
    async fn new() -> Self {
        use piqueld::api::{Mutation, MutationResponse};
        use piqueld_core::EnvironmentName;
        let mut harness = ControllerHarness::new().await;
        harness.application = with_token(harness.application.to_manifest())
            .validate()
            .expect("the value validates")
            .normalize(harness.application.id().clone());
        let store = &harness.store;
        let applications = harness.applications();
        let saved = store
            .save_application(&ApplicationTemplate::from(&harness.application), None, None)
            .await
            .expect("the application saves");
        let production = harness.environment().await;
        let MutationResponse::Environment(staging) = Box::pin(applications.accept(
            Daemon,
            Mutation::CreateEnvironment {
                application: harness.application.id().clone(),
                name: EnvironmentName::parse("staging").expect("the environment name parses"),
                source: None,
            },
            Some(saved.generation),
            false,
            None,
        ))
        .await
        .expect("creating qa succeeds") else {
            panic!("created staging")
        };
        let generation = saved.generation + 1;
        harness.store_token(&production, 0, b"shared token").await;
        for id in [&production, &staging.id] {
            applications
                .deploy(id, Some(generation))
                .await
                .expect("deploy succeeds");
        }
        harness.scan().await;
        Self {
            harness,
            applications,
            production,
            staging: staging.id,
            generation,
        }
    }

    async fn delete_staging(&self) {
        use piqueld::api::Mutation;
        self.applications
            .accept(
                Daemon,
                Mutation::Delete {
                    id: self.staging.clone(),
                },
                Some(self.generation),
                false,
                None,
            )
            .await
            .expect("the connection is accepted");
        self.harness.scan().await;
    }
}

#[tokio::test]
async fn deleting_staging_preserves_production_runtime_secrets_and_history() {
    let fixture = Box::pin(EnvironmentHarness::new()).await;
    let harness = &fixture.harness;
    let store = &harness.store;
    let production = &fixture.production;
    let staging = &fixture.staging;
    let production_runtime = harness.observe(production).await;
    let staging_runtime = harness.observe(staging).await;
    assert_eq!(production_runtime.services.len(), 1);
    assert_eq!(staging_runtime.services.len(), 1);
    assert_ne!(
        production_runtime.services[0].name,
        staging_runtime.services[0].name
    );
    assert_ne!(
        production_runtime.volumes[0].name,
        staging_runtime.volumes[0].name
    );
    let production_history = harness.deployments(production).await;
    let production_events = harness.events(production).await;
    assert!(!production_history.is_empty());
    assert_eq!(harness.deployments(staging).await.len(), 1);
    assert_eq!(harness.docker.secrets.lock().await.len(), 2);

    fixture.delete_staging().await;

    assert!(matches!(
        store.get(staging).await,
        Err(piqueld_store::StoreError::NotFound)
    ));
    let remaining = harness.observe(staging).await;
    assert_eq!(remaining.services, [] as [ObservedService; 0]);
    assert_eq!(remaining.networks, [] as [ObservedNetwork; 0]);
    assert_eq!(
        remaining.volumes, staging_runtime.volumes,
        "staging volume data is retained"
    );
    assert_eq!(harness.observe(production).await, production_runtime);
    assert_eq!(
        store
            .status(production)
            .await
            .expect("status succeeds")
            .state,
        piqueld_store::ApplicationState::Ready
    );
    let history = harness.deployments(production).await;
    assert_eq!(
        history
            .iter()
            .map(|item| (&item.operation.id, &item.application))
            .collect::<Vec<_>>(),
        production_history
            .iter()
            .map(|item| (&item.operation.id, &item.application))
            .collect::<Vec<_>>()
    );
    let events = harness.events(production).await;
    assert!(
        production_events
            .iter()
            .all(|old| events.iter().any(|event| event.id == old.id))
    );
    assert!(
        harness
            .events(staging)
            .await
            .iter()
            .any(|event| event.environment_id.as_ref() == Some(staging))
    );
    let stored = store
        .stored_secrets(harness.application.id())
        .await
        .expect("the stored secrets list");
    assert_eq!(stored[0].metadata.generation, 1);
    let values = harness.docker.secrets.lock().await;
    assert_eq!(values.len(), 1, "only staging's copy is removed");
    assert_eq!(
        values
            .values()
            .next()
            .expect("the stream yields an item")
            .value,
        b"shared token"
    );
    let environments = store.environments(harness.application.id()).await;
    assert_eq!(environments.expect("the environments are present").len(), 1);
    assert_eq!(
        store
            .application(harness.application.id())
            .await
            .expect("the application loads")
            .generation,
        fixture.generation + 1,
        "deleting staging bumps the generation once"
    );
}

/// Deploys `auth`, whose `web` service is exported to `notes` beside an
/// unexported `worker`, and `notes`, which imports it, then scans until they
/// are linked. Returns the harness and both environments.
async fn linked_harness() -> (ControllerHarness, EnvironmentId, EnvironmentId) {
    let harness = ControllerHarness::new().await;
    let auth = harness
        .deploy_application("auth", |manifest| {
            manifest.spec.exports.push(piqueld_core::manifest::Export {
                service: "web".into(),
                applications: vec!["notes".into()],
                previews: false,
            });
            let mut worker = manifest.spec.services[0].clone();
            worker.name = "worker".into();
            manifest.spec.services.push(worker);
        })
        .await;
    let notes = harness
        .deploy_application("notes", |manifest| {
            manifest.spec.imports.push(piqueld_core::manifest::Import {
                application: "auth".into(),
                service: "web".into(),
                environment: None,
            });
        })
        .await;
    for _ in 0..3 {
        harness.scan().await;
    }

    (harness, auth, notes)
}

/// Two applications linked by an export and an import connect once both
/// deploy: the importer creates the link network, and the exporter's service
/// joins it on its next scan under `<service>.<application>`.
#[tokio::test]
async fn linked_applications_join_the_importers_network() {
    use piqueld_core::links::ImportState;
    let (harness, auth, notes) = linked_harness().await;
    let network = piqueld_core::DockerNetworkName::for_link(&notes, &auth);
    let importer = harness.observe(&notes).await;
    assert!(
        importer
            .networks
            .iter()
            .any(|observed| observed.name == network.as_str())
    );
    assert!(importer.services[0].networks.iter().any(|attachment| {
        attachment.network == network.as_str() && attachment.aliases.is_empty()
    }));
    let exporter = harness.observe(&auth).await;
    assert!(
        web(&exporter)
            .networks
            .contains(&piqueld_core::resource::NetworkAttachment {
                network: network.to_string(),
                aliases: vec!["web.auth".into()],
            })
    );
    assert!(
        exporter
            .services
            .iter()
            .filter(|service| service.name != web(&exporter).name)
            .all(|service| service
                .networks
                .iter()
                .all(|attachment| attachment.network != network.as_str())),
        "only the exported service joins"
    );
    let report = harness
        .store
        .link_report(&notes, None, &piqueld_core::access::Scope::All)
        .await
        .expect("link report succeeds");
    assert_eq!(report.imports[0].state, ImportState::Connected);
    let report = harness
        .store
        .link_report(&auth, None, &piqueld_core::access::Scope::All)
        .await
        .expect("link report succeeds");
    assert_eq!(report.importers[0].application.as_str(), "notes");
}

/// auth's worker fails, which blocks its plan. Deleting notes neither waits
/// for auth nor leaves web attached: web leaves the link network, which is
/// removed once nothing uses it.
#[tokio::test]
async fn revoked_links_close_while_the_exporters_plan_is_blocked() {
    let (harness, auth, notes) = linked_harness().await;
    let network = piqueld_core::DockerNetworkName::for_link(&notes, &auth);
    for service in &mut harness.docker.observed.lock().await.services {
        if service.labels.get(SERVICE_LABEL).map(String::as_str) == Some("worker") {
            service.convergence = Convergence::Failed;
        }
    }
    harness
        .store
        .request_delete(&notes)
        .await
        .expect("request delete succeeds");
    for _ in 0..3 {
        harness.scan().await;
    }
    assert!(matches!(
        harness.store.get(&notes).await,
        Err(piqueld_store::StoreError::NotFound)
    ));
    let exporter = harness.observe(&auth).await;
    assert!(
        web(&exporter)
            .networks
            .iter()
            .all(|attachment| attachment.network != network.as_str())
    );
    assert_eq!(exporter.linked_networks, []);
    assert!(
        exporter
            .services
            .iter()
            .any(|service| service.convergence == Convergence::Failed),
        "auth's plan stayed blocked"
    );
}

#[tokio::test]
async fn deleting_an_exporter_removes_networks_its_deleted_importers_left() {
    let (harness, auth, notes) = linked_harness().await;
    let network = piqueld_core::DockerNetworkName::for_link(&notes, &auth);
    let scan = || async {
        for _ in 0..3 {
            harness.scan().await;
        }
    };
    let leftover = harness
        .docker
        .observed
        .lock()
        .await
        .networks
        .iter()
        .find(|observed| observed.name == network.as_str())
        .cloned()
        .expect("cloned succeeds");
    harness
        .store
        .request_delete(&notes)
        .await
        .expect("request delete succeeds");
    scan().await;
    harness.docker.observed.lock().await.networks.push(leftover);
    harness
        .store
        .request_delete(&auth)
        .await
        .expect("request delete succeeds");
    scan().await;
    assert!(matches!(
        harness.store.get(&auth).await,
        Err(piqueld_store::StoreError::NotFound)
    ));
    assert!(
        harness
            .docker
            .observed
            .lock()
            .await
            .networks
            .iter()
            .all(|observed| observed.name != network.as_str())
    );
}

/// A granted environment's receiver gets its socket directory mounted, as
/// the daemon's user, on the next scan without a deployment. A renamed
/// receiver gets a directory of its own, and the old one's is removed with
/// its service. Revoking the grant unmounts it and removes the directories.
#[tokio::test]
async fn telemetry_sockets_are_mounted_while_the_environment_is_granted() {
    let mut harness = ControllerHarness::new().await;
    let data = tempfile::tempdir().expect("the temporary directory is created");
    harness.controller = harness
        .new_controller()
        .with_telemetry(Some(piqueld::telemetry::Sockets::new(data.path())));
    let mut manifest = harness.application.to_manifest();
    manifest.spec.services[0].receives_telemetry = true;
    let id = harness.application.id().clone();
    harness.set_application(
        manifest
            .clone()
            .validate()
            .expect("the value validates")
            .normalize(id.clone()),
    );
    let created = harness.create().await;
    harness.finish(&created).await;
    let environment = harness.environment().await;
    let mounted = async |harness: &ControllerHarness| {
        harness.observe(&environment).await.services[0]
            .telemetry
            .clone()
    };
    assert_eq!(mounted(&harness).await, None, "not granted yet");

    let grant = |harness: &ControllerHarness, granted| {
        let mutation = piqueld::api::Mutation::SetTelemetry {
            id: environment.clone(),
            granted,
        };
        let applications = harness.applications();
        async move {
            Box::pin(applications.accept(Daemon, mutation, None, false, None))
                .await
                .expect("the telemetry grant is accepted");
        }
    };
    grant(&harness, true).await;
    harness.scan().await;
    let sockets = data.path().join("telemetry").join(environment.as_str());
    let directory = sockets.join(manifest.spec.services[0].name.as_str());
    let mount = mounted(&harness)
        .await
        .expect("granted receivers mount their socket");
    assert_eq!(mount.source, directory.display().to_string());
    assert_ne!(mount.user, "");
    assert!(directory.is_dir());

    manifest.spec.services[0].name = "otel".into();
    harness.set_application(
        manifest
            .validate()
            .expect("the value validates")
            .normalize(id),
    );
    let renamed = harness.create().await;
    harness.finish(&renamed).await;
    harness.scan().await;
    let mount = mounted(&harness)
        .await
        .expect("the renamed receiver mounts its own");
    assert_eq!(mount.source, sockets.join("otel").display().to_string());
    assert!(
        !directory.exists(),
        "the old receiver's directory is removed"
    );

    harness.scan().await;
    grant(&harness, false).await;
    harness.scan().await;
    assert_eq!(mounted(&harness).await, None, "revoking unmounts it");
    harness.scan().await;
    assert!(!sockets.exists(), "and removes the directories");
}

/// A declared port is published on the next scan after its environment is
/// granted it, without a deployment, and withdrawn once revoked; one the
/// environment isn't granted is never published.
#[tokio::test]
async fn declared_ports_are_published_only_while_granted() {
    let mut harness = ControllerHarness::new().await;
    let mut manifest = harness.application.to_manifest();
    manifest.spec.services[0].ports = ["2525:25", "4650:465"]
        .into_iter()
        .map(|port| port.parse().expect("the port parses"))
        .collect();
    let id = harness.application.id().clone();
    harness.set_application(
        manifest
            .validate()
            .expect("the value validates")
            .normalize(id),
    );
    let created = harness.create().await;
    harness.finish(&created).await;
    let environment = harness.environment().await;
    let published = async |harness: &ControllerHarness| {
        harness.observe(&environment).await.services[0]
            .published
            .iter()
            .map(|port| (port.published.get(), port.target.get()))
            .collect::<Vec<_>>()
    };
    assert_eq!(published(&harness).await, [], "not granted yet");

    let grant = |harness: &ControllerHarness, ports: &[u16]| {
        let mutation = piqueld::api::Mutation::SetPorts {
            id: environment.clone(),
            ports: ports
                .iter()
                .copied()
                .filter_map(std::num::NonZeroU16::new)
                .collect(),
        };
        let applications = harness.applications();
        async move {
            Box::pin(applications.accept(Daemon, mutation, None, false, None))
                .await
                .expect("the port grant is accepted");
        }
    };
    grant(&harness, &[2525, 993]).await;
    harness.scan().await;
    assert_eq!(published(&harness).await, [(2525, 25)]);
    grant(&harness, &[]).await;
    harness.scan().await;
    assert_eq!(published(&harness).await, [], "revoking withdraws it");
}

/// A renamed service takes its port over. A rename that would also publish
/// a port another environment holds fails before the hand-off, so the
/// service keeps the port it had until a revocation withdraws it.
#[tokio::test]
async fn a_port_moves_with_its_service_and_closes_when_revoked() {
    let harness = ControllerHarness::new().await;
    let mut manifest = manifest();
    manifest.spec.services[0].ports = vec!["2525:25".parse().expect("the port parses")];
    let first = harness.apply(manifest.clone(), None).await;
    harness.finish(&first).await;
    let id = first.environment_id;
    let grant = async |ports: &[u16]| {
        let mutation = piqueld::api::Mutation::SetPorts {
            id: id.clone(),
            ports: ports
                .iter()
                .copied()
                .filter_map(std::num::NonZeroU16::new)
                .collect(),
        };
        Box::pin(
            harness
                .applications()
                .accept(Daemon, mutation, None, false, None),
        )
        .await
        .expect("the port grant is accepted");
    };
    let published = async || {
        harness
            .observe(&id)
            .await
            .services
            .iter()
            .flat_map(|service| {
                service
                    .published
                    .iter()
                    .map(|port| (service.labels[SERVICE_LABEL].clone(), port.published.get()))
            })
            .collect::<Vec<_>>()
    };
    grant(&[2525, 2526]).await;
    harness.scan().await;

    manifest.spec.services[0].name = "renamed".into();
    let renamed = harness.apply(manifest.clone(), None).await;
    assert_eq!(
        harness.scan_result(&renamed).await.0,
        OperationState::Succeeded
    );
    assert_eq!(published().await, [("renamed".to_owned(), 2525)]);

    let mut holder = harness.observe(&id).await.services[0].clone();
    holder.name = "elsewhere".into();
    holder.labels.clear();
    holder.published[0].published = std::num::NonZeroU16::new(2526).expect("the port is nonzero");
    harness.docker.observed.lock().await.services.push(holder);
    manifest.spec.services[0].name = "moved".into();
    manifest.spec.services[0].ports = ["2525:25", "2526:26"]
        .into_iter()
        .map(|port| port.parse().expect("the port parses"))
        .collect();
    let conflicting = harness.apply(manifest, None).await;
    assert_eq!(
        harness.scan_result(&conflicting).await,
        (OperationState::Failed, Some("port_in_use".to_owned()))
    );
    assert_eq!(published().await, [("renamed".to_owned(), 2525)]);

    grant(&[]).await;
    harness.scan().await;
    assert_eq!(published().await, [], "revoking withdraws it");
}

/// Stopping scales every service to zero and reports the runtime stopped:
/// the deployment that rolled out runs again with no replicas, and after a
/// later one failed before rolling out, repair stops what runs. Starting
/// runs them again, and so does deploying.
#[tokio::test]
async fn stopped_environments_run_no_replicas_until_started_or_deployed() {
    let harness = ControllerHarness::new().await;
    let applications = harness.applications();
    let first = harness.apply(manifest(), None).await;
    harness.finish(&first).await;
    let id = first.environment_id.clone();
    let health = async || {
        harness
            .store
            .status(&id)
            .await
            .expect("status succeeds")
            .runtime_health
    };
    let replicas = async || harness.replicas_of(&id).await;

    let stopped = applications.stop(&id).await.expect("stop succeeds");
    assert_eq!(stopped.id, first.id, "the rolled out deployment runs again");
    harness.finish(&stopped).await;
    assert_eq!(replicas().await, 0);
    assert_eq!(health().await.as_deref(), Some("stopped"));
    harness.scan().await;
    assert_eq!(replicas().await, 0, "repair keeps it stopped");

    let started = applications
        .reconcile(&id, None)
        .await
        .expect("reconcile succeeds");
    harness.finish(&started).await;
    assert_eq!(replicas().await, 1);
    assert_eq!(health().await.as_deref(), Some("ready"));

    let mut unstable = manifest();
    unstable.spec.services[0].source = piqueld_core::Source::Image {
        image: "ghcr.io/example/unstable:1".into(),
    };
    harness.docker.arm_tag_flips(100).await;
    let failed = harness.apply(unstable, None).await;
    harness.scan().await;
    assert_eq!(
        harness.operation(&failed.id).await.state,
        OperationState::Failed
    );
    let stopped = applications.stop(&id).await.expect("stop succeeds");
    assert_eq!(
        (stopped.id.as_str(), stopped.state),
        (failed.id.as_str(), OperationState::Failed),
        "a deployment that never rolled out is not retried"
    );
    harness.scan().await;
    assert_eq!(replicas().await, 0, "repair stops the active target");

    harness.docker.arm_tag_flips(0).await;
    let deployed = harness.apply(manifest(), None).await;
    harness.finish(&deployed).await;
    assert_eq!(replicas().await, 1);
    assert!(
        !harness
            .store
            .get(&id)
            .await
            .expect("the environment exists")
            .environment
            .stopped()
    );
}

#[tokio::test]
async fn a_deleted_environments_volume_attached_elsewhere_mounts_with_its_labels() {
    use piqueld::api::{Mutation, MutationResponse};
    use piqueld_core::EnvironmentName;
    let fixture = Box::pin(EnvironmentHarness::new()).await;
    let harness = &fixture.harness;
    let store = &harness.store;
    let name = harness.application.spec().volumes[0].name.clone();
    let [old] = store
        .environment_volumes(&fixture.staging)
        .await
        .expect("environment volumes succeeds")
        .try_into()
        .expect("exactly one volume");
    fixture.delete_staging().await;
    let MutationResponse::Environment(qa) = Box::pin(fixture.applications.accept(
        Daemon,
        Mutation::CreateEnvironment {
            application: harness.application.id().clone(),
            name: EnvironmentName::parse("qa").expect("the value parses"),
            source: None,
        },
        None,
        true,
        None,
    ))
    .await
    .expect("creating qa succeeds") else {
        panic!("created qa")
    };
    store
        .attach_volume(Daemon, &qa.id, &name, &old.id)
        .await
        .expect("attach volume succeeds");

    fixture
        .applications
        .deploy(&qa.id, None)
        .await
        .expect("deploy succeeds");
    harness.scan().await;
    let operation = store
        .latest_operation_for_environment(&qa.id)
        .await
        .expect("latest operation for environment succeeds")
        .expect("qa has an operation");
    assert_eq!(operation.state, OperationState::Succeeded);
    let observed = harness.observe(&qa.id).await;
    assert!(
        observed
            .other_volumes
            .iter()
            .any(|volume| volume.name == old.docker_name.as_str()),
        "the volume keeps staging's labels"
    );
    assert_eq!(
        observed.services[0].mounts[0].volume_name,
        old.docker_name.as_str()
    );

    harness
        .controller
        .survey_volumes(true)
        .await
        .expect("survey volumes succeeds");
    assert_eq!(
        store
            .volume(&old.id)
            .await
            .expect("volume succeeds")
            .size_bytes,
        Some(0)
    );
}

/// Removing a detached volume from Docker and then failing to forget it
/// still closes the `remove_volumes` action, as failed.
#[tokio::test]
async fn a_volume_removal_that_cannot_be_recorded_closes_its_action() {
    use piqueld::api::ApplicationError;
    use piqueld::application::BoundaryError;
    let fixture = Box::pin(EnvironmentHarness::new()).await;
    let harness = &fixture.harness;
    let [volume] = harness
        .store
        .environment_volumes(&fixture.staging)
        .await
        .expect("environment volumes succeeds")
        .try_into()
        .expect("exactly one volume");
    fixture.delete_staging().await;
    let mut connection = harness.database().await;
    sqlx::query("CREATE TRIGGER reject_volume_removal BEFORE DELETE ON volumes BEGIN SELECT RAISE(FAIL,'volumes unavailable'); END")
        .execute(&mut connection)
        .await
        .expect("the statement executes");
    assert!(matches!(
        fixture.applications.delete_volume(Daemon, &volume.id).await,
        Err(ApplicationError::Runtime(BoundaryError::Store(_)))
    ));
    assert!(
        !harness
            .docker
            .observed
            .lock()
            .await
            .volumes
            .iter()
            .any(|observed| observed.name == volume.docker_name.as_str()),
        "Docker removed the volume"
    );
    assert_eq!(harness.open_actions().await, 0);
    let failed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM events WHERE kind='action_failed' AND phase='remove_volumes'",
    )
    .fetch_one(&mut connection)
    .await
    .expect("the row exists");
    assert_eq!(failed, 1);
}

/// A volume removal Docker refuses, whose failed action can't be recorded
/// either, answers with Docker's error rather than the journal's.
#[tokio::test]
async fn a_failed_volume_removal_that_cannot_be_recorded_keeps_dockers_error() {
    use piqueld::api::ApplicationError;
    use piqueld::application::BoundaryError;
    use piqueld_docker::DockerError;
    let fixture = Box::pin(EnvironmentHarness::new()).await;
    let harness = &fixture.harness;
    let [volume] = harness
        .store
        .environment_volumes(&fixture.staging)
        .await
        .expect("environment volumes succeeds")
        .try_into()
        .expect("exactly one volume");
    fixture.delete_staging().await;
    harness
        .docker
        .observed
        .lock()
        .await
        .volumes
        .iter_mut()
        .filter(|observed| observed.name == volume.docker_name.as_str())
        .for_each(|observed| observed.labels.clear());
    sqlx::query("CREATE TRIGGER reject_removal_outcome BEFORE INSERT ON events WHEN NEW.phase='remove_volumes' AND NEW.kind='action_failed' BEGIN SELECT RAISE(FAIL,'journal unavailable'); END")
        .execute(&mut harness.database().await)
        .await
        .expect("the statement executes");
    let removal = fixture.applications.delete_volume(Daemon, &volume.id).await;
    assert!(
        matches!(
            removal,
            Err(ApplicationError::Runtime(BoundaryError::Runtime(
                DockerError::OwnershipConflict
            )))
        ),
        "{removal:?}"
    );
}

/// A rollout planned while a port is granted can wait behind the mutation
/// lock while the grant moves to a port another service holds. It then
/// publishes the revoked port before its next plan fails with
/// `port_in_use`, and the full scan the grant change asks for withdraws it.
#[tokio::test]
async fn a_port_revoked_while_its_rollout_waits_is_withdrawn_once_it_ends() {
    let harness = ControllerHarness::new().await;
    let mut manifest = manifest();
    manifest.spec.services[0].ports = ["2525", "2526"]
        .into_iter()
        .map(|port| port.parse().expect("the port parses"))
        .collect();
    let first = harness.apply(manifest, None).await;
    harness.finish(&first).await;
    let id = first.environment_id;
    let held = std::num::NonZeroU16::new(2526).expect("the port is nonzero");
    let mut holder = harness.observe(&id).await.services[0].clone();
    holder.name = "elsewhere".into();
    holder.labels.clear();
    holder.published = vec![piqueld_core::manifest::ValidatedPublishedPort {
        published: held,
        target: held,
    }];
    harness.docker.observed.lock().await.services.push(holder);
    let grant = async |port: u16| {
        let mutation = piqueld::api::Mutation::SetPorts {
            id: id.clone(),
            ports: std::num::NonZeroU16::new(port).into_iter().collect(),
        };
        Box::pin(
            harness
                .applications()
                .accept(Daemon, mutation, None, false, None),
        )
        .await
        .expect("the port grant is accepted");
    };
    let published = async || {
        harness.observe(&id).await.services[0]
            .published
            .iter()
            .map(|port| port.published.get())
            .collect::<Vec<_>>()
    };
    let plans = async || {
        harness
            .operation_events(&first.id)
            .await
            .iter()
            .filter(|event| event.kind == "plan_recorded")
            .count()
    };
    let token = CancellationToken::new();
    let run = harness.controller.run(Arc::default(), None, token.clone());
    let control = async {
        let mutations = harness.controller.runtime(Arc::default());
        let lock = mutations.lock_mutations().await;
        let planned = plans().await;
        grant(2525).await;
        poll_until(EVENTUALLY, Duration::from_millis(15), async || {
            (plans().await != planned).then_some(())
        })
        .await
        .expect("the grant replans the rollout");
        let observations = harness.docker.observations.total.get();
        grant(2526).await;
        tokio::time::timeout(
            EVENTUALLY,
            harness.docker.observations.total.above(observations),
        )
        .await
        .expect("the revocation scans the environment");
        drop(lock);
        poll_until(EVENTUALLY, Duration::from_millis(15), async || {
            (harness.operation(&first.id).await.error_code.as_deref() == Some("port_in_use"))
                .then_some(())
        })
        .await
        .expect("the rollout fails on the held port");
        poll_until(EVENTUALLY, Duration::from_millis(15), async || {
            published().await.is_empty().then_some(())
        })
        .await
        .expect("the revoked port is withdrawn");
        token.cancel();
    };
    let (result, ()) = tokio::join!(Box::pin(run), Box::pin(control));
    result.expect("the controller stops cleanly");
}
