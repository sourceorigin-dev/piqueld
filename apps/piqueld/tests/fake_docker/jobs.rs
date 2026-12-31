//! Deployment jobs: dependencies, the services they stop, timeouts, cleanup and recovery across restarts.

use super::*;

/// A migration whose database depends on storage, plus an unrelated service.
pub(super) fn manifest_with_job_dependencies() -> ApplicationManifest {
    let mut input = migration();
    input.spec.services[0].depends_on = vec!["db".into()];
    for (name, dependencies) in [
        ("db", vec!["storage".into()]),
        ("storage", vec![]),
        ("other", vec![]),
    ] {
        let mut service = input.spec.services[0].clone();
        service.name = name.into();
        service.depends_on = dependencies;
        service.mounts.clear();
        service.healthcheck = Some(piqueld_core::manifest::HealthCheck::Command {
            command: vec!["ready".into()],
            interval_seconds: 1.into(),
            timeout_seconds: 1.into(),
            start_period_seconds: 0.into(),
            retries: 3.into(),
        });
        input.spec.services.push(service);
    }
    input
}

/// The fixture with one exclusive migration of `web`, which mounts `data`.
fn manifest_with_exclusive_job() -> ApplicationManifest {
    let mut input = migration();
    input.spec.jobs[0].volume_access = piqueld_core::manifest::JobVolumeAccess::Exclusive;
    input
}

/// The fixture with one migration of `web` that stops `web` before it runs,
/// once as an exclusive job and once by stopping its own service.
fn manifests_with_web_stopping_job() -> [ApplicationManifest; 2] {
    let mut own = migration();
    own.spec.jobs[0].stop_service = true;
    [manifest_with_exclusive_job(), own]
}

#[tokio::test]
async fn job_dependencies_converge_before_migration_and_other_services() {
    let mut harness = ControllerHarness::new().await;
    harness.set_convergence_timeout(EVENTUALLY);
    harness
        .docker
        .slow_services
        .lock()
        .await
        .extend([("storage".into(), 5), ("db".into(), 5)]);
    let mut input = manifest_with_job_dependencies();
    let mut storage_job = input.spec.jobs[0].clone();
    storage_job.name = "initialize-storage".into();
    storage_job.service = "storage".into();
    input.spec.jobs.insert(0, storage_job);
    let operation = harness.apply(input, None).await;
    harness.finish(&operation).await;
    assert_eq!(
        *harness.docker.job_starts.lock().await,
        [
            JobStart {
                job: "initialize-storage".into(),
                services: 0,
                networks: 1,
                volumes: 1
            },
            JobStart {
                job: "migrate".into(),
                services: 2,
                networks: 1,
                volumes: 1
            },
        ]
    );
    let rollout = harness.docker.rollout.lock().await;
    assert_eq!(
        &rollout[..6],
        [
            "job initialize-storage",
            "ensure storage",
            "converged storage",
            "ensure db",
            "converged db",
            "job migrate"
        ]
    );
    assert!(rollout[6..].contains(&"ensure web".to_owned()));
    assert!(rollout[6..].contains(&"ensure other".to_owned()));
}

#[tokio::test]
async fn jobs_of_a_deployment_stopped_before_them_still_reach_their_dependencies() {
    let harness = ControllerHarness::new().await;
    let operation = harness.apply(manifest_with_job_dependencies(), None).await;
    let id = &operation.environment_id;
    harness
        .applications()
        .stop(id)
        .await
        .expect("stop succeeds");
    harness.finish(&operation).await;
    assert_eq!(
        harness.docker.job_starts.lock().await[0].services,
        2,
        "the migration's dependencies run"
    );
    let observed = harness.observe(id).await;
    assert!(
        observed
            .services
            .iter()
            .all(|service| service.replicas == 0)
    );
}

#[tokio::test]
async fn failed_or_timed_out_job_dependencies_prevent_jobs_and_other_services() {
    for failed in [false, true] {
        let mut harness = ControllerHarness::new().await;
        harness.set_convergence_timeout(Duration::from_secs(3));
        harness
            .docker
            .stall_convergence
            .store(!failed, Ordering::SeqCst);
        harness
            .docker
            .fail_convergence
            .store(failed, Ordering::SeqCst);
        let operation = harness.apply(manifest_with_job_dependencies(), None).await;
        assert_eq!(
            harness.scan_result(&operation).await,
            (
                OperationState::Failed,
                Some(
                    if failed {
                        "service_update_failed"
                    } else {
                        "convergence_timeout"
                    }
                    .into()
                )
            )
        );
        assert_eq!(harness.started_jobs().await, [] as [String; 0]);
        assert_eq!(*harness.docker.rollout.lock().await, ["ensure storage"]);
        assert!(
            harness
                .store
                .get(&operation.environment_id)
                .await
                .expect("the environment exists")
                .resolved
                .is_none()
        );
    }
}

#[tokio::test]
async fn stopped_blocked_deployment_waits_for_start_without_running_prerequisites() {
    for deployed in [true, false] {
        let harness = ControllerHarness::new().await;
        if deployed {
            let mut initial = manifest_with_job_dependencies();
            initial.spec.jobs.clear();
            let first = harness.apply(initial, None).await;
            harness.finish(&first).await;
        }
        *harness.docker.conflicting_job.lock().await = Some("migrate".into());
        let mut replacement = manifest_with_job_dependencies();
        replacement.spec.jobs[0].stop_service = true;
        let mut upgrade = replacement.spec.jobs[0].clone();
        upgrade.name = "upgrade-db".into();
        upgrade.service = "db".into();
        replacement.spec.jobs.insert(0, upgrade);
        let blocked = harness.apply(replacement, None).await;
        assert_eq!(
            harness.scan_result(&blocked).await,
            (OperationState::Failed, Some("ownership_conflict".into()))
        );
        assert_eq!(harness.started_jobs().await, ["upgrade-db"]);
        let id = &blocked.environment_id;
        harness
            .docker
            .stall_convergence
            .store(true, Ordering::SeqCst);
        harness
            .applications()
            .stop(id)
            .await
            .expect("stop succeeds");
        for _ in 0..3 {
            harness.scan().await;
            let replicas: Vec<_> = harness
                .observe(id)
                .await
                .services
                .iter()
                .map(|service| service.replicas)
                .collect();
            assert_eq!(
                (harness.operation(&blocked.id).await.attempt, replicas),
                (1, vec![0; if deployed { 2 } else { 0 }])
            );
        }
        harness
            .store
            .record_health(&blocked.id, &harness.observe(id).await)
            .await
            .expect("record health");
        let status = harness.store.status(id).await.expect("status");
        assert_eq!(status.runtime_health.as_deref(), Some("stopped"));
        harness
            .docker
            .stall_convergence
            .store(false, Ordering::SeqCst);
        *harness.docker.conflicting_job.lock().await = None;
        harness.scan().await;
        assert_eq!(harness.operation(&blocked.id).await.attempt, 1);
        harness
            .applications()
            .reconcile(id, None)
            .await
            .expect("reconcile starts the environment");
        harness.finish(&blocked).await;
        assert_eq!(harness.started_jobs().await, ["upgrade-db", "migrate"]);
    }
}

#[tokio::test]
async fn failed_migration_rolls_back_prerequisites_and_repairs_active_services() {
    for existing_dependencies in [false, true] {
        let harness = ControllerHarness::new().await;
        let mut initial = manifest_with_job_dependencies();
        initial.spec.jobs.clear();
        if !existing_dependencies {
            initial.spec.services[0].depends_on.clear();
            initial
                .spec
                .services
                .retain(|service| matches!(service.name.as_str(), "web" | "other"));
        }
        let first = harness.apply(initial, None).await;
        harness.finish(&first).await;
        let mut replacement = manifest_with_job_dependencies();
        for service in &mut replacement.spec.services {
            if matches!(service.name.as_str(), "web" | "db") {
                service.replicas = 2.into();
            }
        }
        harness.docker.job_exit.store(3, Ordering::SeqCst);
        let operation = harness.apply(replacement, None).await;
        assert_eq!(
            harness.scan_result(&operation).await,
            (OperationState::Failed, Some("job_failed".into()))
        );
        let replicas = |observed: &ObservedApplication, name: &str| {
            observed
                .services
                .iter()
                .find(|service| service.labels[SERVICE_LABEL] == name)
                .map(|service| service.replicas)
        };
        assert_eq!(
            replicas(&*harness.docker.observed.lock().await, "db"),
            Some(2)
        );
        {
            let mut observed = harness.docker.observed.lock().await;
            for service in &mut observed.services {
                if matches!(service.labels[SERVICE_LABEL].as_str(), "web" | "other") {
                    service.replicas = 9;
                }
            }
        }
        for _ in 0..8 {
            assert_eq!(
                harness.scan_result(&operation).await,
                (OperationState::Failed, Some("job_failed".into()))
            );
        }
        let observed = harness.docker.observed.lock().await;
        let previous = existing_dependencies.then_some(1);
        assert_eq!(replicas(&observed, "db"), previous);
        assert_eq!(replicas(&observed, "storage"), previous);
        assert_eq!(replicas(&observed, "web"), Some(1));
        assert_eq!(replicas(&observed, "other"), Some(1));
        assert_eq!(harness.started_jobs().await, ["migrate"]);
        assert_eq!(
            harness
                .store
                .get(&operation.environment_id)
                .await
                .expect("the environment exists")
                .environment
                .resolved_generation,
            Some(1)
        );
    }
}

/// A deployment whose own plan a conflict blocks has ended until an
/// operator resolves it, so repair returns its job prerequisites to the
/// active target. A conflict planning can't see is retried at once instead,
/// so its prerequisites stay rather than being rolled back and forth.
#[tokio::test]
async fn a_deployment_blocked_by_a_conflict_rolls_back_its_job_prerequisites() {
    let harness = ControllerHarness::new().await;
    let mut initial = manifest_with_job_dependencies();
    initial.spec.jobs.clear();
    initial.spec.services[0].depends_on.clear();
    initial
        .spec
        .services
        .retain(|service| matches!(service.name.as_str(), "web" | "other"));
    let first = harness.apply(initial, None).await;
    harness.finish(&first).await;
    let mut replacement = manifest_with_job_dependencies();
    let mut extra = replacement.spec.services[3].clone();
    extra.name = "extra".into();
    replacement.spec.services.push(extra);
    *harness.docker.conflicting_job.lock().await = Some("migrate".into());
    let operation = harness.apply(replacement, None).await;
    for _ in 0..3 {
        assert_eq!(
            harness.scan_result(&operation).await,
            (OperationState::Failed, Some("ownership_conflict".into()))
        );
        assert_eq!(
            harness.owned_services().await,
            ["db", "other", "storage", "web"]
        );
    }

    let foreign = harness.add_foreign_service(&operation, "extra").await;
    for _ in 0..8 {
        harness.scan().await;
    }
    assert_eq!(harness.owned_services().await, ["other", "web"]);
    assert_eq!(harness.started_jobs().await, [] as [String; 0]);

    harness.remove_foreign_service(&foreign).await;
    *harness.docker.conflicting_job.lock().await = None;
    harness.finish(&operation).await;
    assert_eq!(
        harness.owned_services().await,
        ["db", "extra", "other", "storage", "web"]
    );
    assert_eq!(harness.started_jobs().await, ["migrate"]);
}

/// A deployment adding an import keeps the link network its job
/// prerequisites created while repair maintains the active target, which
/// links nothing: creating it asks for a scan, and removing it would fail
/// the next service joining it.
#[tokio::test]
async fn job_prerequisites_keep_the_link_network_of_a_new_import() {
    let harness = ControllerHarness::new().await;
    let first = harness.apply(manifest(), None).await;
    harness.finish(&first).await;
    let auth = harness
        .deploy_application("auth", |manifest| {
            manifest.spec.exports.push(piqueld_core::manifest::Export {
                service: "web".into(),
                applications: vec!["notes".into()],
                previews: false,
            });
        })
        .await;
    harness.scan().await;
    let mut replacement = migration();
    replacement
        .spec
        .imports
        .push(piqueld_core::manifest::Import {
            application: "auth".into(),
            service: "web".into(),
            environment: None,
        });
    *harness.docker.conflicting_job.lock().await = Some("migrate".into());
    let operation = harness.apply(replacement, None).await;
    let network = piqueld_core::DockerNetworkName::for_link(&operation.environment_id, &auth);
    for _ in 0..3 {
        assert_eq!(
            harness.scan_result(&operation).await,
            (OperationState::Failed, Some("ownership_conflict".into()))
        );
    }
    assert!(
        !harness
            .operation_events(&operation.id)
            .await
            .iter()
            .any(
                |event| event.phase.map(piqueld_core::Phase::as_str) == Some("remove_network")
                    && event.resource.as_deref() == Some(network.as_str())
            ),
        "repair removed the link network"
    );
    *harness.docker.conflicting_job.lock().await = None;
    harness.finish(&operation).await;
}

/// A conflict blocking a deployment after a job that stops services
/// succeeded keeps them stopped, as they would run against data in the new
/// format. The deployment continues once the conflict is resolved.
#[tokio::test]
async fn a_conflict_after_a_job_stopping_services_succeeded_keeps_them_stopped() {
    for replacement in manifests_with_web_stopping_job() {
        let harness = ControllerHarness::new().await;
        let operation = blocked_after_migration(&harness, replacement).await;
        harness.finish(&operation).await;
        assert_eq!(harness.owned_services().await, ["extra", "web"]);
        assert_eq!(harness.started_jobs().await, ["migrate"]);
    }
}

/// Blocks rollout after `replacement` migrates `web`, then clears the conflict.
async fn blocked_after_migration(
    harness: &ControllerHarness,
    mut replacement: ApplicationManifest,
) -> Operation {
    let first = harness.apply(manifest(), None).await;
    harness.finish(&first).await;
    let mut extra = replacement.spec.services[0].clone();
    extra.name = "extra".into();
    extra.mounts.clear();
    replacement.spec.services.push(extra);
    harness.docker.hold_jobs.store(true, Ordering::SeqCst);
    let operation = harness.apply(replacement, None).await;
    let conflict = async {
        harness.wait_for_job_starts(1).await;
        let foreign = harness.add_foreign_service(&operation, "extra").await;
        harness.docker.hold_jobs.store(false, Ordering::SeqCst);
        foreign
    };
    let ((), foreign) = tokio::join!(harness.scan(), conflict);
    for _ in 0..3 {
        assert_eq!(
            harness.scan_result(&operation).await,
            (OperationState::Failed, Some("ownership_conflict".into()))
        );
        assert!(
            harness
                .owned_services()
                .await
                .iter()
                .all(|name| name != "web")
        );
    }
    assert_eq!(harness.owned_services().await, [] as [String; 0]);

    harness.remove_foreign_service(&foreign).await;
    operation
}

#[tokio::test]
async fn redeploy_after_migration_keeps_the_old_service_down_until_promotion() {
    let gate = Arc::new(Gate::default());
    let mut harness = ControllerHarness::with_docker(FakeDocker {
        resolution_gate: Some(Arc::clone(&gate)),
        ..FakeDocker::default()
    })
    .await;
    let mut upgrade = manifest_with_job_dependencies();
    upgrade.spec.jobs[0].stop_service = true;
    blocked_after_migration(&harness, upgrade).await;
    harness.apply(manifest(), None).await;
    harness.reopen().await;
    let mut replacement = manifest();
    replacement.spec.services[0].source = piqueld_core::Source::Image {
        image: "ghcr.io/example/slow:1".into(),
    };
    let next = harness.apply(replacement, None).await;
    let during_pull = async {
        tokio::time::timeout(EVENTUALLY, gate.entered.notified())
            .await
            .expect("the replacement starts preparing");
        assert_eq!(harness.owned_services().await, [] as [String; 0]);
        gate.release.notify_one();
    };
    tokio::join!(harness.finish(&next), during_pull);
    assert_eq!(harness.owned_services().await, ["web"]);
}

#[tokio::test]
async fn jobs_run_while_the_services_they_stop_are_stopped() {
    for replacement in manifests_with_web_stopping_job() {
        let harness = ControllerHarness::new().await;
        let first = harness.apply(manifest(), None).await;
        harness.finish(&first).await;
        let operation = harness.apply(replacement, None).await;
        harness.finish(&operation).await;
        assert_eq!(
            *harness.docker.job_starts.lock().await,
            [JobStart {
                job: "migrate".into(),
                services: 0,
                networks: 1,
                volumes: 1
            }]
        );
        assert_eq!(harness.docker.observed.lock().await.services.len(), 1);
    }
}

#[tokio::test]
async fn failed_jobs_restart_the_services_they_stopped_once_their_run_stopped() {
    for replacement in manifests_with_web_stopping_job() {
        a_failed_job_restarts_web_once_its_run_stopped(replacement).await;
    }
}

/// Deploys `replacement`, whose job stops `web`, with a failing job whose
/// cleanup fails at first.
async fn a_failed_job_restarts_web_once_its_run_stopped(replacement: ApplicationManifest) {
    let harness = ControllerHarness::new().await;
    let mut initial = manifest();
    let mut other = initial.spec.services[0].clone();
    other.name = "other".into();
    other.mounts.clear();
    initial.spec.services.push(other);
    let first = harness.apply(initial, None).await;
    harness.finish(&first).await;
    harness.docker.job_exit.store(3, Ordering::SeqCst);
    harness
        .docker
        .fail_job_cleanup
        .store(true, Ordering::SeqCst);
    let operation = harness.apply(replacement, None).await;
    for _ in 0..3 {
        assert_eq!(
            harness.scan_result(&operation).await,
            (OperationState::Failed, Some("job_failed".into()))
        );
        assert_eq!(harness.owned_services().await, ["other"]);
        harness.docker.observed.lock().await.services.clear();
    }
    harness.scan().await;
    assert_eq!(harness.owned_services().await, ["other"]);
    harness
        .docker
        .fail_job_cleanup
        .store(false, Ordering::SeqCst);
    harness.scan_result(&operation).await;
    assert!(harness.docker.jobs.lock().await.is_empty());
    assert_eq!(harness.owned_services().await, ["other", "web"]);
}

#[tokio::test]
async fn a_restore_keeps_prerequisites_until_the_superseded_job_stops() {
    let harness = ControllerHarness::new().await;
    let first = harness.apply(manifest(), None).await;
    harness.finish(&first).await;
    let mut next = manifest_with_job_dependencies();
    next.spec.jobs[0].timeout_seconds = 1;
    next.spec.jobs[0].stop_service = true;
    harness.docker.hold_jobs.store(true, Ordering::SeqCst);
    harness
        .docker
        .fail_job_cleanup
        .store(true, Ordering::SeqCst);
    let migration = harness.apply(next, None).await;
    assert_eq!(
        harness.scan_result(&migration).await,
        (OperationState::Failed, Some("job_timeout".into()))
    );

    let restore = harness.restore(&first).await;
    harness
        .applications()
        .stop(&first.environment_id)
        .await
        .expect("stop succeeds");
    let held = harness.docker.hold_job_stop.lock().await;
    let waits = harness.docker.job_stop_waits.get();
    let during_cleanup = async {
        tokio::time::timeout(EVENTUALLY, harness.docker.job_stop_waits.above(waits))
            .await
            .expect("the restore waits for the migration to stop");
        assert_eq!(harness.owned_services().await, ["db", "storage"]);
        drop(held);
    };
    tokio::join!(harness.finish(&restore), during_cleanup);
    assert_eq!(harness.owned_services().await, ["web"]);
}

#[tokio::test]
async fn resumed_job_keeps_the_deadline_of_its_start() {
    let mut harness = ControllerHarness::new().await;
    harness.docker.hold_jobs.store(true, Ordering::SeqCst);
    let operation = harness.apply(migration(), None).await;
    let shutdown = CancellationToken::new();
    let (scanned, ()) = tokio::join!(harness.controller.scan(&shutdown), async {
        harness.wait_for_job_starts(1).await;
        shutdown.cancel();
    });
    scanned.expect("the scan succeeds");
    for run in harness.docker.jobs.lock().await.values_mut() {
        run.deadline = std::time::SystemTime::now() - Duration::from_secs(1);
    }
    harness.reopen().await;
    let result = tokio::time::timeout(EVENTUALLY, harness.scan_result(&operation))
        .await
        .expect("the resumed run times out at its original deadline");
    assert_eq!(result, (OperationState::Failed, Some("job_timeout".into())));
    assert_eq!(harness.started_jobs().await, ["migrate"]);
}

#[tokio::test]
async fn before_rollout_jobs_gate_service_changes_and_record_output() {
    let harness = ControllerHarness::new().await;
    let mut input = migration();
    let first = harness.apply(input.clone(), None).await;
    let stored = harness
        .store
        .get(&first.environment_id)
        .await
        .expect("the environment exists");
    let earlier = manifest_with_jobs(&["seed"], 300)
        .validate()
        .expect("the value validates")
        .normalize(stored.application.application.id().clone());
    let leftover = prebuilt::resolve(&earlier, &first.environment_id, harness.store.instance_id())
        .jobs[0]
        .for_operation("earlier-operation");
    harness.docker.jobs.lock().await.insert(
        leftover.container.name.to_string(),
        JobRunState::of(&leftover, 0),
    );
    harness.finish(&first).await;
    assert_eq!(
        *harness.docker.job_starts.lock().await,
        [JobStart {
            job: "migrate".into(),
            services: 0,
            networks: 1,
            volumes: 1,
        }]
    );
    assert!(harness.docker.jobs.lock().await.is_empty());
    let (run, output) = harness.latest_run(&first.environment_id).await;
    assert_eq!(
        (run.job.as_deref(), run.exit_code, run.state),
        (
            Some("migrate"),
            Some(0),
            piqueld_core::api::BuildState::Succeeded
        )
    );
    assert_eq!(output, "migrated\n");

    assert!(!run.log_truncated);

    harness.docker.job_exit.store(3, Ordering::SeqCst);
    harness
        .docker
        .truncate_job_output
        .store(true, Ordering::SeqCst);
    input.spec.services[0].replicas = 2.into();
    let failed = harness.apply(input, None).await;
    assert_eq!(
        harness.scan_result(&failed).await,
        (OperationState::Failed, Some("job_failed".into()))
    );
    assert_eq!(harness.docker.observed.lock().await.services[0].replicas, 1);
    assert_eq!(
        harness
            .store
            .get(&first.environment_id)
            .await
            .expect("the environment exists")
            .environment
            .resolved_generation,
        Some(1)
    );
    let (run, output) = harness.latest_run(&first.environment_id).await;
    assert_eq!(
        (run.exit_code, run.state),
        (Some(3), piqueld_core::api::BuildState::Failed)
    );
    assert!(run.log_truncated);
    assert_eq!(output, "migrated\npiqueld: task: non-zero exit (3)\n");
    assert!(harness.docker.jobs.lock().await.is_empty());
}

#[tokio::test]
async fn a_secret_only_a_job_mounts_is_generated_for_the_job_alone() {
    use piqueld_core::manifest::{SecretDeclaration, SecretEncoding, SecretGenerator, SecretMount};
    let harness = ControllerHarness::new().await;
    let mut input = migration();
    input.spec.secrets.push(SecretDeclaration {
        name: "owner-password".into(),
        generate: SecretGenerator::Random {
            bytes: 16,
            encoding: SecretEncoding::Hex,
        },
    });
    input.spec.jobs[0].secrets.push(SecretMount {
        name: "owner-password".into(),
        target: "/run/secrets/owner-password".into(),
    });
    let deployment = harness.apply(input, None).await;
    harness.finish(&deployment).await;
    let target = harness.target(&deployment.environment_id).await;
    let pinned = &target.secret_names["owner-password"];
    assert!(harness.docker.secrets.lock().await.contains_key(pinned));
    assert_eq!(target.services[0].secrets, []);
    assert_eq!(
        target.jobs[0].container.secrets,
        [piqueld_core::resource::SecretFile {
            secret_name: pinned.clone(),
            target: "/run/secrets/owner-password".into(),
        }]
    );
}

#[tokio::test]
async fn failed_job_keeps_an_unchanged_application_degraded() {
    let harness = ControllerHarness::new().await;
    let applications = harness.applications();
    let first = harness.apply(migration(), None).await;
    harness.finish(&first).await;
    harness.docker.job_exit.store(3, Ordering::SeqCst);
    let redeploy = applications
        .deploy(&first.environment_id, None)
        .await
        .expect("deploy succeeds");
    assert_eq!(
        harness.scan_result(&redeploy).await,
        (OperationState::Failed, Some("job_failed".into()))
    );
    harness.scan_result(&redeploy).await;
    let status = harness
        .store
        .status(&first.environment_id)
        .await
        .expect("status succeeds");
    assert_eq!(status.state, piqueld_store::ApplicationState::Degraded);
    assert_eq!(harness.started_jobs().await, ["migrate", "migrate"]);
}

#[tokio::test]
async fn retried_operation_skips_jobs_that_already_succeeded() {
    let harness = ControllerHarness::new().await;
    *harness.docker.conflicting_job.lock().await = Some("seed".into());
    let operation = harness
        .apply(manifest_with_jobs(&["migrate", "seed"], 300), None)
        .await;
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("ownership_conflict".into()))
    );
    *harness.docker.conflicting_job.lock().await = None;
    harness.finish(&operation).await;
    assert_eq!(harness.started_jobs().await, ["migrate", "seed"]);
}

/// Waiting for removed job runs to stop leaves the Docker mutation lock
/// free, so other environments' changes and secret deletion carry on.
#[tokio::test]
async fn waiting_for_job_runs_to_stop_leaves_docker_mutations_free() {
    let harness = ControllerHarness::new().await;
    let operation = harness.apply(migration(), None).await;
    let held = harness.docker.hold_job_stop.lock().await;
    let shutdown = CancellationToken::new();
    let scan = harness.controller.scan(&shutdown);
    tokio::pin!(scan);
    tokio::select! {
        result = &mut scan => panic!("scan finished while job runs were stopping: {result:?}"),
        waiting = tokio::time::timeout(EVENTUALLY, harness.docker.job_stop_waits.above(0)) => waiting.expect("the deployment waits for earlier job runs to stop"),
    }
    let runtime = harness.controller.runtime(Arc::default());
    drop(
        tokio::time::timeout(EVENTUALLY, runtime.lock_mutations())
            .await
            .expect("the mutation lock is free while job runs stop"),
    );
    drop(held);
    scan.await.expect("the scan succeeds");
    assert_eq!(
        harness.operation(&operation.id).await.state,
        OperationState::Succeeded
    );
}

/// Shutdown lets a deployment waiting for its job record that the run was
/// interrupted, instead of dropping it mid-way.
#[tokio::test]
async fn shutdown_lets_a_running_job_record_its_interruption() {
    let harness = ControllerHarness::new().await;
    harness.docker.hold_jobs.store(true, Ordering::SeqCst);
    let operation = harness.apply(migration(), None).await;
    let shutdown = CancellationToken::new();
    let run = harness.controller.run(
        Arc::default(),
        Some(Duration::from_mins(1)),
        shutdown.clone(),
    );
    let stop = async {
        harness.wait_for_job_starts(1).await;
        shutdown.cancel();
    };
    let (result, ()) =
        tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(run, stop) })
            .await
            .expect("shutdown finishes within its grace period");
    result.expect("the result is present");
    let (run, _) = harness.latest_run(&operation.environment_id).await;
    assert_eq!(run.state, piqueld_core::api::BuildState::Interrupted);
    assert_eq!(harness.docker.jobs.lock().await.len(), 1);
}

/// A failed migration fails its deployment as soon as its run finished,
/// before its output is read and its run cleaned up. Dropping the deployment
/// there, as a shutdown past its grace or a crash does, keeps the failure,
/// and a restart doesn't run the migration again.
#[tokio::test]
async fn a_failed_job_keeps_its_failure_when_its_deployment_is_dropped() {
    let mut harness = ControllerHarness::new().await;
    harness.docker.job_exit.store(3, Ordering::SeqCst);
    let operation = harness.apply(migration(), None).await;
    let held = harness.docker.hold_job_output.lock().await;
    let shutdown = CancellationToken::new();
    tokio::select! {
        result = harness.controller.scan(&shutdown) => {
            panic!("scan finished while the output read was held: {result:?}");
        }
        reading = tokio::time::timeout(EVENTUALLY, harness.docker.job_output_reads.above(0)) => reading.expect("the failed run's output is read"),
    }
    drop(held);
    harness.reopen().await;
    harness.scan().await;
    let failed = harness.operation(&operation.id).await;
    assert_eq!(failed.state, OperationState::Failed);
    assert_eq!(failed.error_code.as_deref(), Some("job_failed"));
    assert_eq!(harness.started_jobs().await, ["migrate"]);
}

#[tokio::test]
async fn job_run_accepted_before_a_lost_response_is_not_started_again() {
    let harness = ControllerHarness::new().await;
    harness.docker.lose_job_start.store(true, Ordering::SeqCst);
    let operation = harness.apply(migration(), None).await;
    harness.finish(&operation).await;
    assert_eq!(harness.started_jobs().await, ["migrate"]);
}

#[tokio::test]
async fn restarted_daemon_resumes_a_running_job() {
    let mut harness = ControllerHarness::new().await;
    harness.docker.hold_jobs.store(true, Ordering::SeqCst);
    let operation = harness.apply(migration(), None).await;
    let shutdown = CancellationToken::new();
    let (scanned, ()) = tokio::join!(harness.controller.scan(&shutdown), async {
        harness.wait_for_job_starts(1).await;
        shutdown.cancel();
    });
    scanned.expect("the scan succeeds");
    assert_eq!(harness.docker.jobs.lock().await.len(), 1);

    harness.reopen().await;
    harness.docker.hold_jobs.store(false, Ordering::SeqCst);
    harness.finish(&operation).await;
    assert_eq!(harness.started_jobs().await, ["migrate"]);
    assert!(harness.docker.jobs.lock().await.is_empty());
    let (run, output) = harness.latest_run(&operation.environment_id).await;
    assert_eq!(run.state, piqueld_core::api::BuildState::Succeeded);
    assert_eq!(output, "migrated\n");
}

#[tokio::test]
async fn superseded_job_run_is_stopped() {
    use piqueld_core::api::BuildState;
    for finished in [false, true] {
        let harness = ControllerHarness::new().await;
        harness.docker.hold_jobs.store(true, Ordering::SeqCst);
        let first = harness.apply(manifest_with_exclusive_job(), None).await;
        let cancellation = CancellationToken::new();
        let (scanned, second) = tokio::join!(harness.controller.scan(&cancellation), async {
            harness.wait_for_job_starts(1).await;
            let second = harness.apply(manifest(), None).await;
            harness.docker.hold_jobs.store(!finished, Ordering::SeqCst);
            cancellation.cancel();
            second
        });
        scanned.expect("the scan succeeds");
        assert!(harness.docker.jobs.lock().await.is_empty());
        let (run, _) = harness.latest_run(&first.environment_id).await;
        let expected = if finished {
            (BuildState::Succeeded, Some(0))
        } else {
            (BuildState::Interrupted, None)
        };
        assert_eq!((run.state, run.exit_code), expected);
        harness.finish(&second).await;
        assert_eq!(harness.started_jobs().await, ["migrate"]);
    }
}

/// Image cleanup waits while an operation runs: once superseded, it is no
/// retention root, but its job may still be starting on its image.
#[tokio::test]
async fn image_cleanup_waits_for_a_running_operation() {
    let harness = ControllerHarness::new().await;
    harness.docker.hold_jobs.store(true, Ordering::SeqCst);
    harness.apply(migration(), None).await;
    let cancellation = CancellationToken::new();
    let (scanned, ()) = tokio::join!(harness.controller.scan(&cancellation), async {
        harness.wait_for_job_starts(1).await;
        assert!(
            !harness
                .controller
                .clean_images()
                .await
                .expect("clean images succeeds")
        );
        harness.apply(manifest(), None).await;
    });
    scanned.expect("the scan succeeds");
    assert!(
        harness
            .controller
            .clean_images()
            .await
            .expect("clean images succeeds")
    );
}

#[tokio::test]
async fn job_timeout_keeps_output_and_stops_the_run() {
    let harness = ControllerHarness::new().await;
    harness.docker.hold_jobs.store(true, Ordering::SeqCst);
    let operation = harness
        .apply(manifest_with_jobs(&["migrate"], 1), None)
        .await;
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("job_timeout".into()))
    );
    let (run, output) = harness.latest_run(&operation.environment_id).await;
    assert_eq!(run.state, piqueld_core::api::BuildState::Failed);
    let timeline = harness
        .applications()
        .timeline(&operation.id)
        .await
        .expect("timeline loads");
    let step = timeline
        .steps
        .iter()
        .find(|step| step.build_id == Some(run.id))
        .expect("timed out job");
    assert_eq!(step.state, piqueld_core::timeline::StepState::Failed);
    assert!(step.deadline_at_ms.is_some());
    assert_eq!(step.wait_reason, None);
    assert_eq!(timeline.retry_at_ms, None);
    assert_eq!(output, "migrated\n");
    assert!(harness.docker.jobs.lock().await.is_empty());
    assert_eq!(
        harness.docker.observed.lock().await.services,
        [] as [ObservedService; 0]
    );
}

#[tokio::test]
async fn timed_out_job_cleanup_retries_after_restart_without_rerunning() {
    let mut harness = ControllerHarness::new().await;
    harness.docker.hold_jobs.store(true, Ordering::SeqCst);
    harness
        .docker
        .fail_job_cleanup
        .store(true, Ordering::SeqCst);
    let operation = harness
        .apply(manifest_with_jobs(&["migrate"], 1), None)
        .await;
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("job_timeout".into()))
    );
    let failed = harness.operation(&operation.id).await;
    harness.scan().await;
    assert_eq!(harness.docker.jobs.lock().await.len(), 1);
    assert_eq!(harness.operation(&operation.id).await, failed);

    harness.reopen().await;
    harness
        .docker
        .fail_job_cleanup
        .store(false, Ordering::SeqCst);
    harness.scan().await;
    assert!(harness.docker.jobs.lock().await.is_empty());
    assert_eq!(harness.started_jobs().await, ["migrate"]);
    assert_eq!(harness.operation(&operation.id).await, failed);
    assert!(
        harness
            .store
            .get(&operation.environment_id)
            .await
            .expect("the environment exists")
            .resolved
            .is_none()
    );
    let (run, output) = harness.latest_run(&operation.environment_id).await;
    assert_eq!(run.state, piqueld_core::api::BuildState::Failed);
    assert_eq!(output, "migrated\n");
}

#[tokio::test]
async fn job_cleanup_still_runs_when_outcome_recording_fails() {
    for trigger in [
        "CREATE TRIGGER reject_job_outcome BEFORE UPDATE OF state ON builds WHEN NEW.job IS NOT NULL AND NEW.state='failed' BEGIN SELECT RAISE(FAIL,'build history unavailable'); END",
        "CREATE TRIGGER reject_job_outcome BEFORE INSERT ON events WHEN NEW.phase='run_job' AND NEW.kind='action_failed' BEGIN SELECT RAISE(FAIL,'journal unavailable'); END",
    ] {
        let harness = ControllerHarness::new().await;
        let mut connection = harness.database().await;
        sqlx::query(trigger)
            .execute(&mut connection)
            .await
            .expect("the statement executes");
        harness.docker.hold_jobs.store(true, Ordering::SeqCst);
        let operation = harness
            .apply(manifest_with_jobs(&["migrate"], 1), None)
            .await;
        assert_eq!(
            harness.scan_result(&operation).await,
            (OperationState::Failed, Some("job_timeout".into()))
        );
        assert!(harness.docker.jobs.lock().await.is_empty());
        sqlx::query("DROP TRIGGER reject_job_outcome")
            .execute(&mut connection)
            .await
            .expect("the statement executes");
        harness.scan().await;
        assert_eq!(harness.started_jobs().await, ["migrate"]);
    }
}

#[tokio::test]
async fn pending_cleanup_blocks_the_next_job() {
    let harness = ControllerHarness::new().await;
    harness
        .docker
        .fail_job_cleanup
        .store(true, Ordering::SeqCst);
    let operation = harness
        .apply(manifest_with_jobs(&["migrate", "seed"], 300), None)
        .await;
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("docker_request_failed".into()))
    );
    assert_eq!(harness.started_jobs().await, ["migrate"]);
    assert_eq!(harness.docker.jobs.lock().await.len(), 1);
    harness.expire_backoff(&operation).await;
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("docker_request_failed".into()))
    );
    assert_eq!(
        harness.operation(&operation.id).await.consecutive_failures,
        2
    );
    assert_eq!(harness.started_jobs().await, ["migrate"]);
    harness
        .docker
        .fail_job_cleanup
        .store(false, Ordering::SeqCst);
    harness.expire_backoff(&operation).await;
    harness.finish(&operation).await;
    assert_eq!(harness.started_jobs().await, ["migrate", "seed"]);
    assert!(harness.docker.jobs.lock().await.is_empty());
}

#[tokio::test]
async fn unknown_job_status_keeps_the_run_for_a_retry() {
    let harness = ControllerHarness::new().await;
    harness.docker.hold_jobs.store(true, Ordering::SeqCst);
    harness.docker.fail_job_status.store(true, Ordering::SeqCst);
    let operation = harness
        .apply(manifest_with_jobs(&["migrate"], 1), None)
        .await;
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("docker_request_failed".into()))
    );
    let (run, _) = harness.latest_run(&operation.environment_id).await;
    assert_eq!(run.state, piqueld_core::api::BuildState::Interrupted);
    assert_eq!(harness.docker.jobs.lock().await.len(), 1);

    harness
        .docker
        .fail_job_status
        .store(false, Ordering::SeqCst);
    harness.docker.hold_jobs.store(false, Ordering::SeqCst);
    harness.expire_backoff(&operation).await;
    harness.finish(&operation).await;
    assert_eq!(harness.started_jobs().await, ["migrate"]);
    let (run, _) = harness.latest_run(&operation.environment_id).await;
    assert_eq!(run.state, piqueld_core::api::BuildState::Succeeded);
    assert!(harness.docker.jobs.lock().await.is_empty());
}

#[tokio::test]
async fn restart_cleans_a_completed_migration_before_resuming_the_next_job() {
    let mut harness = ControllerHarness::new().await;
    let mut input = manifest_with_jobs(&["migrate", "verify"], 300);
    input.spec.jobs[0].volume_access = piqueld_core::manifest::JobVolumeAccess::Exclusive;
    let mut worker = input.spec.services[0].clone();
    worker.name = "worker".into();
    worker.mounts.clear();
    worker.depends_on = vec!["web".into()];
    input.spec.services.push(worker);
    input.spec.jobs[1].service = "worker".into();
    let operation = harness.apply(input, None).await;
    let output = harness.docker.hold_job_output.lock().await;
    let shutdown = CancellationToken::new();
    tokio::select! {
        result = harness.controller.scan(&shutdown) => panic!("scan ended before reading the output: {result:?}"),
        reading = tokio::time::timeout(EVENTUALLY, harness.docker.job_output_reads.above(0)) => reading.expect("migration finished"),
    }
    drop(output);
    let (run, _) = harness.latest_run(&operation.environment_id).await;
    harness
        .store
        .build_exit_code(run.id, 0)
        .await
        .expect("exit recorded before cleanup");

    harness.reopen().await;
    harness.docker.hold_jobs.store(true, Ordering::SeqCst);
    let (scanned, ()) = tokio::join!(harness.controller.scan(&shutdown), async {
        harness.wait_for_job_starts(2).await;
        shutdown.cancel();
    });
    scanned.expect("the scan succeeds");
    assert_eq!(harness.docker.jobs.lock().await.len(), 1);
    harness.reopen().await;
    harness.docker.hold_jobs.store(false, Ordering::SeqCst);
    harness.finish(&operation).await;
    assert_eq!(harness.started_jobs().await, ["migrate", "verify"]);
}

#[tokio::test]
async fn recorded_success_survives_a_crash_before_cleanup() {
    let mut harness = ControllerHarness::new().await;
    let operation = harness.apply(migration(), None).await;
    let held = harness.docker.hold_job_cleanup.lock().await;
    let succeeded = tokio::time::timeout(
        EVENTUALLY,
        harness.store.wait_until(async || {
            harness
                .builds(&operation.environment_id)
                .await
                .first()
                .is_some_and(|run| run.state == piqueld_core::api::BuildState::Succeeded)
        }),
    );
    let shutdown = CancellationToken::new();
    tokio::select! {
        result = harness.controller.scan(&shutdown) => {
            panic!("scan finished while cleanup was held: {result:?}");
        }
        recorded = succeeded => {
            recorded.expect("success recorded while cleanup was held");
        }
    }
    drop(held);
    assert_eq!(harness.docker.jobs.lock().await.len(), 1);

    harness.reopen().await;
    harness.finish(&operation).await;
    assert_eq!(harness.started_jobs().await, ["migrate"]);
    assert!(harness.docker.jobs.lock().await.is_empty());
}

#[tokio::test]
async fn a_fresh_failure_cannot_resolve_a_missing_migration_run() {
    let harness = ControllerHarness::new().await;
    let first = harness.apply(manifest(), None).await;
    harness.finish(&first).await;
    let mut candidate = manifest_with_exclusive_job();
    candidate.spec.jobs[0].timeout_seconds = 1;
    harness.docker.fail_job_status.store(true, Ordering::SeqCst);
    let operation = harness.apply(candidate, None).await;
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("docker_request_failed".into()))
    );
    harness.docker.jobs.lock().await.clear();
    harness
        .docker
        .fail_job_status
        .store(false, Ordering::SeqCst);
    harness.docker.job_exit.store(3, Ordering::SeqCst);
    harness.expire_backoff(&operation).await;
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("job_failed".into()))
    );
    assert_eq!(harness.started_jobs().await, ["migrate", "migrate"]);
    harness.scan().await;
    assert_eq!(harness.owned_services().await, [] as [String; 0]);
}

#[tokio::test]
async fn retry_skips_a_migration_that_finished_during_cleanup() {
    let harness = ControllerHarness::new().await;
    let first = harness.apply(manifest(), None).await;
    harness.finish(&first).await;
    let mut candidate = manifest_with_exclusive_job();
    candidate.spec.jobs[0].timeout_seconds = 1;
    harness.docker.hold_jobs.store(true, Ordering::SeqCst);
    harness
        .docker
        .fail_job_cleanup
        .store(true, Ordering::SeqCst);
    let operation = harness.apply(candidate, None).await;
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("job_timeout".into()))
    );
    harness
        .applications()
        .reconcile(&operation.environment_id, None)
        .await
        .expect("retry accepted");

    let held = harness.docker.hold_job_cleanup.lock().await;
    let cleanups = harness.docker.job_cleanups.get();
    let finish_job = async {
        tokio::time::timeout(EVENTUALLY, harness.docker.job_cleanups.above(cleanups))
            .await
            .expect("cleanup starts");
        let observations = harness.docker.observations.total.get();
        harness.docker.hold_jobs.store(false, Ordering::SeqCst);
        drop(held);
        tokio::time::timeout(
            EVENTUALLY,
            harness.docker.observations.total.above(observations),
        )
        .await
        .expect("the first cleanup failed");
        harness
            .docker
            .fail_job_cleanup
            .store(false, Ordering::SeqCst);
    };
    tokio::join!(harness.finish(&operation), finish_job);
    assert_eq!(harness.started_jobs().await, ["migrate"]);
}

#[tokio::test]
async fn retry_reruns_a_failed_run_left_in_place() {
    let harness = ControllerHarness::new().await;
    harness.docker.job_exit.store(3, Ordering::SeqCst);
    harness
        .docker
        .fail_job_cleanup
        .store(true, Ordering::SeqCst);
    let operation = harness.apply(migration(), None).await;
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("job_failed".into()))
    );
    assert_eq!(harness.docker.jobs.lock().await.len(), 1);
    let job_build = async || {
        harness
            .applications()
            .timeline(&operation.id)
            .await
            .expect("timeline loads")
            .steps
            .into_iter()
            .find(|step| step.key.phase == piqueld_core::Phase::RunJob)
            .and_then(|step| step.build_id)
            .expect("the job links to its run")
    };
    let failed = job_build().await;
    harness.docker.job_exit.store(0, Ordering::SeqCst);
    harness
        .docker
        .fail_job_cleanup
        .store(false, Ordering::SeqCst);
    let retry = harness
        .applications()
        .reconcile(&operation.environment_id, None)
        .await
        .expect("reconcile succeeds");
    assert_eq!(retry.id, operation.id);
    harness.finish(&operation).await;
    assert_eq!(harness.started_jobs().await, ["migrate", "migrate"]);
    let succeeded = job_build().await;
    let runs = harness.builds(&operation.environment_id).await;
    assert_eq!([succeeded, failed], [runs[0].id, runs[1].id]);
}

#[tokio::test]
async fn job_outcome_survives_output_and_cleanup_failures() {
    let harness = ControllerHarness::new().await;
    harness.docker.fail_job_output.store(true, Ordering::SeqCst);
    harness
        .docker
        .fail_job_cleanup
        .store(true, Ordering::SeqCst);
    let operation = harness.apply(migration(), None).await;
    harness.finish(&operation).await;
    let (run, output) = harness.latest_run(&operation.environment_id).await;
    assert_eq!(
        (run.exit_code, run.state),
        (Some(0), piqueld_core::api::BuildState::Succeeded)
    );
    assert!(
        output.starts_with("piqueld: job output unavailable"),
        "{output}"
    );
    assert_eq!(harness.docker.jobs.lock().await.len(), 1);
    assert_eq!(harness.started_jobs().await, ["migrate"]);
    harness
        .docker
        .fail_job_cleanup
        .store(false, Ordering::SeqCst);
    harness.finish(&operation).await;
    assert_eq!(harness.started_jobs().await, ["migrate"]);
    assert!(harness.docker.jobs.lock().await.is_empty());
}

#[tokio::test]
async fn blocked_deployment_runs_no_jobs() {
    let harness = ControllerHarness::new().await;
    let operation = harness.apply(migration(), None).await;
    harness
        .docker
        .observed
        .lock()
        .await
        .networks
        .push(ObservedNetwork {
            name: piqueld_core::DockerNetworkName::for_application(&operation.environment_id)
                .to_string(),
            runtime_configuration_matches: true,
            labels: foreign_labels(&operation.environment_id),
            in_use: false,
        });
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("ownership_conflict".into()))
    );
    assert_eq!(harness.started_jobs().await, [] as [String; 0]);
}
