use super::*;
use piqueld_core::{api::DeploymentOrigin, manifest::Rollback};
use std::sync::atomic::AtomicBool;

/// `manifest` with its `production` environment's `rollback`.
fn with_rollback(
    mut manifest: ApplicationManifest,
    rollback: Option<Rollback>,
) -> ApplicationManifest {
    manifest
        .spec
        .set_environment_rollback("production", rollback);
    manifest
}

/// An application with a job whose `production` environment has
/// `rollback`.
fn manifest(rollback: Option<Rollback>) -> ApplicationManifest {
    with_rollback(migration(), rollback)
}

/// Deploys `manifest` successfully, then again once its tag resolves to
/// another image, with `failure` set to fail or stall its services' rollout.
/// Returns both deployments, the second not yet run.
async fn deploy_twice(
    harness: &ControllerHarness,
    manifest: ApplicationManifest,
    failure: &AtomicBool,
) -> (Operation, Operation) {
    let first = harness.apply(manifest, None).await;
    harness.finish(&first).await;
    harness
        .docker
        .registry
        .lock()
        .await
        .digests
        .insert("ghcr.io/example/notes:1.4.0".into(), "b".repeat(64));
    failure.store(true, Ordering::SeqCst);
    let second = harness
        .applications()
        .deploy(&first.environment_id, None)
        .await
        .expect("the second deploy starts");
    (first, second)
}

/// Deploys `manifest` successfully, then again with a rollout Docker
/// pauses. Returns both deployments.
async fn fail_second_rollout(
    harness: &ControllerHarness,
    manifest: ApplicationManifest,
) -> (Operation, Operation) {
    let (first, second) = deploy_twice(harness, manifest, &harness.docker.fail_convergence).await;
    assert_eq!(
        harness.scan_result(&second).await,
        (OperationState::Failed, Some("service_update_failed".into()))
    );
    assert_eq!(
        harness.operation(&second.id).await.error_message,
        Some(format!(
            "service web failed to roll out: {}",
            piqueld_docker::fake::FAILED_UPDATE_MESSAGE
        ))
    );
    (first, second)
}

#[tokio::test]
async fn automatic_rollback_preserves_an_accepted_stop() {
    let harness = ControllerHarness::new().await;
    let (_, second) = deploy_twice(
        &harness,
        manifest(Some(Rollback::Automatic)),
        &harness.docker.fail_convergence,
    )
    .await;
    let id = &second.environment_id;
    harness
        .applications()
        .stop(id)
        .await
        .expect("stop succeeds");
    assert_eq!(
        harness.scan_result(&second).await,
        (OperationState::Failed, Some("service_update_failed".into()))
    );
    let rollback = harness.latest(id).await;
    assert_ne!(rollback.id, second.id);
    harness
        .docker
        .fail_convergence
        .store(false, Ordering::SeqCst);
    harness.finish(&rollback).await;
    assert_eq!(
        (
            harness
                .store
                .is_stopped(id)
                .await
                .expect("stop state loads"),
            harness.replicas_of(id).await
        ),
        (true, 0)
    );
}

#[tokio::test]
async fn a_failed_rollout_restores_the_last_successful_deployment() {
    let harness = ControllerHarness::new().await;
    let (first, second) = fail_second_rollout(&harness, manifest(Some(Rollback::Automatic))).await;
    let environment = &first.environment_id;
    let original = harness.operation(&first.id).await;
    let rollback = harness.latest(environment).await;
    assert_ne!(rollback.id, second.id);
    assert_eq!(
        harness.deployment(environment, &rollback.id).await.origin,
        DeploymentOrigin::Restore {
            deployment: first.id.clone(),
            rolled_back: Some(second.id.clone()),
        }
    );
    assert!(
        harness
            .operation_events(&second.id)
            .await
            .iter()
            .any(|event| event.kind == "rollback_requested")
    );
    harness
        .docker
        .fail_convergence
        .store(false, Ordering::SeqCst);
    harness.finish(&rollback).await;
    let image = |target: &ResolvedApplication| target.services[0].image().to_string();
    assert_eq!(
        image(&harness.target(environment).await),
        image(
            &harness
                .store
                .prepared_target(&original.id)
                .await
                .expect("the prepared target loads")
                .expect("the original deployment has a prepared target")
        )
    );
    assert_eq!(harness.started_jobs().await, ["migrate", "migrate"]);
    harness.scan().await;
    assert_eq!(harness.latest(environment).await.id, rollback.id);
}

/// A rollback whose own rollout fails is left failed.
#[tokio::test]
async fn a_failed_rollback_is_not_rolled_back_again() {
    let harness = ControllerHarness::new().await;
    let (first, _) = fail_second_rollout(&harness, manifest(Some(Rollback::Automatic))).await;
    let rollback = harness.latest(&first.environment_id).await;
    assert_eq!(
        harness.scan_result(&rollback).await,
        (OperationState::Failed, Some("service_update_failed".into()))
    );
    assert_eq!(harness.latest(&first.environment_id).await.id, rollback.id);
}

#[tokio::test]
async fn manual_environments_stay_on_the_failed_deployment() {
    for rollback in [None, Some(Rollback::Manual)] {
        let harness = ControllerHarness::new().await;
        let (first, second) = fail_second_rollout(&harness, manifest(rollback)).await;
        assert_eq!(harness.latest(&first.environment_id).await.id, second.id);
    }
}

/// A later scan finds the rollout still failed: the status keeps the
/// failure's message, so no second `status_changed` is recorded.
#[tokio::test]
async fn a_rollout_found_still_failed_changes_no_status() {
    let harness = ControllerHarness::new().await;
    let (_, second) = fail_second_rollout(&harness, manifest(None)).await;
    harness.scan().await;
    let status = harness
        .store
        .status(&second.environment_id)
        .await
        .expect("the status loads");
    assert_eq!(
        piqueld_core::api::EnvironmentStatusView::from(status).message,
        harness.operation(&second.id).await.error_message
    );
    let degraded = harness
        .operation_events(&second.id)
        .await
        .iter()
        .filter(|event| {
            event.kind == "status_changed" && event.message.as_deref() == Some("degraded")
        })
        .count();
    assert_eq!(degraded, 1);
}

#[tokio::test]
async fn a_failure_without_an_earlier_success_says_why_it_was_not_rolled_back() {
    let harness = ControllerHarness::new().await;
    harness
        .docker
        .fail_convergence
        .store(true, Ordering::SeqCst);
    let operation = harness
        .apply(manifest(Some(Rollback::Automatic)), None)
        .await;
    assert_eq!(
        harness.scan_result(&operation).await,
        (OperationState::Failed, Some("service_update_failed".into()))
    );
    let events = harness.operation_events(&operation.id).await;
    let unavailable = events
        .iter()
        .find(|event| event.kind == "rollback_unavailable")
        .expect("the operation records rollback_unavailable");
    assert_eq!(
        unavailable.message.as_deref(),
        Some("not rolled back automatically: no earlier deployment of the environment succeeded")
    );
    assert_eq!(
        harness.latest(&operation.environment_id).await.id,
        operation.id
    );
}

/// A service that never converges during the rollout rolls it back,
/// including one a job depends on, which runs the new spec before the job.
#[tokio::test]
async fn a_rollout_that_never_converges_is_rolled_back() {
    for manifest in [migration(), jobs::manifest_with_job_dependencies()] {
        let mut harness = ControllerHarness::new().await;
        harness.set_convergence_timeout(Duration::from_secs(3));
        let manifest = with_rollback(manifest, Some(Rollback::Automatic));
        let (first, second) =
            deploy_twice(&harness, manifest, &harness.docker.stall_convergence).await;
        assert_eq!(
            harness.scan_result(&second).await,
            (OperationState::Failed, Some("convergence_timeout".into()))
        );
        let rollback = harness.latest(&first.environment_id).await;
        assert_eq!(
            harness
                .deployment(&first.environment_id, &rollback.id)
                .await
                .origin,
            DeploymentOrigin::Restore {
                deployment: first.id.clone(),
                rolled_back: Some(second.id.clone()),
            }
        );
    }
}
