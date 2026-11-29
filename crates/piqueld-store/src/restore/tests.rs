use super::*;
use crate::Actor::Daemon;
use crate::SecretFailure;
use crate::{Mutation, MutationResponse, Restore};
use crate::{
    OperationState,
    testing::{prebuilt, template},
};
use piqueld_core::{
    ApplicationId, NormalizedApplication, ResolutionSet, ResolvedSource, ServiceName,
    api::{EnvironmentAccess, SecretAccess},
    compile_application,
    manifest::{Export, SecretDeclaration, SecretEncoding, SecretGenerator, SecretMount},
};
use std::collections::BTreeMap;

/// `prebuilt`'s `notes`, whose `web` mounts the generated secret `token`
/// and the stored secret `stripe`.
fn notes() -> NormalizedApplication {
    let app = prebuilt("app-restore-test");
    let mut manifest = app.to_manifest();
    for name in ["token", "stripe"] {
        manifest.spec.services[0].secrets.push(SecretMount {
            name: name.into(),
            target: format!("/run/secrets/{name}"),
        });
    }
    manifest.spec.secrets.push(SecretDeclaration {
        name: "token".into(),
        generate: SecretGenerator::Random {
            bytes: 16,
            encoding: SecretEncoding::Hex,
        },
    });
    manifest
        .validate()
        .expect("validate succeeds")
        .normalize(app.id().clone())
}

/// Saves `app` and stores `stripe` for every environment, returning its
/// environment.
async fn save(store: &Store, app: &NormalizedApplication) -> EnvironmentId {
    store
        .save_application(&ApplicationTemplate::from(app), None, None)
        .await
        .expect("save application succeeds");
    store
        .put_stored_secret(Daemon, app.id(), "stripe", 0, b"key".to_vec(), None)
        .await
        .expect("put stored secret succeeds");
    store.production(app.id()).await
}

/// Deploys `app` with `web` running the digest of `byte` and the current
/// version of `token`, until it succeeds when `succeed`.
async fn deploy(
    store: &Store,
    app: &NormalizedApplication,
    byte: char,
    succeed: bool,
) -> Operation {
    let environment = store.production(app.id()).await;
    let operation = store
        .request_deploy(&environment, None)
        .await
        .expect("request deploy succeeds");
    store.mark_running(&operation.id).await;
    let digest = format!(
        "ghcr.io/example/notes@sha256:{}",
        byte.to_string().repeat(64)
    );
    let web = ResolvedSource::parse_image("ghcr.io/example/notes:1.4.0", digest)
        .expect("parse image succeeds");
    let resolutions = ResolutionSet {
        sources: BTreeMap::from([(
            ServiceName::parse("web").expect("the service name parses"),
            web,
        )]),
        secret_names: store
            .pin_secrets(&operation, app)
            .await
            .expect("pin secrets succeeds"),
    };
    let instance = store.instance_id().clone();
    let target = compile_application(app, &environment, instance, &resolutions)
        .expect("compile application succeeds");
    store
        .save_prepared(&operation, &target)
        .await
        .expect("save prepared succeeds");
    if succeed {
        store
            .publish_prepared(&operation)
            .await
            .expect("publish prepared succeeds");
        store
            .transition_operation(
                &operation.id,
                OperationState::Running,
                OperationState::Succeeded,
                None,
            )
            .await
            .expect("transition operation succeeds");
    }
    operation
}

/// Restores `deployment` of environment `id`.
async fn restore(
    store: &Store,
    id: &EnvironmentId,
    deployment: &str,
) -> Result<Operation, StoreError> {
    let restore = Restore::Environment {
        id: id.clone(),
        deployment: deployment.to_owned(),
    };
    accept(store, restore).await
}

/// Accepts `restore`, returning the deployment it started.
async fn accept(store: &Store, restore: Restore) -> Result<Operation, StoreError> {
    match store
        .accept(Daemon, Mutation::Restore(restore), None, false, None)
        .await?
    {
        (MutationResponse::Operation(accepted), true) => Ok(store
            .operation(&accepted.operation_id)
            .await
            .expect("operation succeeds")),
        other => panic!("accepted operation expected, got {other:?}"),
    }
}

/// A restore deploys the earlier deployment's own target, with its image and
/// the secret version it pinned rather than the one regenerated since, and
/// records its manifest, release and origin as a new deployment.
#[tokio::test]
async fn restores_exactly_what_the_deployment_ran() {
    let (_temp, store) = Store::temporary().await;
    let app = notes();
    let environment = save(&store, &app).await;
    let first = deploy(&store, &app, 'a', true).await;
    store
        .regenerate_secret(Daemon, &environment, "token", 1)
        .await
        .expect("regenerate secret succeeds");
    let second = deploy(&store, &app, 'b', true).await;
    let (first_target, second_target) = (
        store
            .prepared_target(&first.id)
            .await
            .expect("prepared target returns a value")
            .expect("the value is present"),
        store
            .prepared_target(&second.id)
            .await
            .expect("prepared target returns a value")
            .expect("the value is present"),
    );
    assert_ne!(first_target.secret_names, second_target.secret_names);

    for statement in [
        "UPDATE deployments SET warnings_json='[{\"code\":\"preview_replicas_capped\",\"message\":\"capped\"}]' WHERE id=?1",
        "INSERT INTO deployment_inputs(operation_id,application_json,repository_commit,fetched) VALUES(?1,'{}','0123456789abcdef0123456789abcdef01234567',1)",
    ] {
        sqlx::query(statement)
            .bind(&first.id)
            .execute(&store.pool)
            .await
            .expect("execute succeeds");
    }
    let restored = restore(&store, &environment, &first.id)
        .await
        .expect("restore succeeds");
    assert_eq!(
        store
            .prepared_target(&restored.id)
            .await
            .expect("prepared target succeeds"),
        Some(first_target)
    );
    let input = async |id: &str| -> (String, Option<String>, i64) {
        sqlx::query_as("SELECT application_json,repository_commit,fetched FROM deployment_inputs WHERE operation_id=?1")
            .bind(id)
            .fetch_one(&store.pool)
            .await
            .expect("fetch one succeeds")
    };
    assert_eq!(input(&restored.id).await, input(&first.id).await);
    let history = store
        .deployments(&environment, None, 3)
        .await
        .expect("deployments succeeds");
    let [restored_view, _, first_view] = history.items.as_slice() else {
        panic!("three deployments expected, got {history:?}")
    };
    assert_eq!(restored_view.operation.id, restored.id);
    assert_eq!(
        restored_view.origin,
        DeploymentOrigin::Restore {
            deployment: first.id.clone(),
            rolled_back: None,
        }
    );
    assert_eq!(restored_view.application, first_view.application);
    let codes = |view: &piqueld_core::api::DeploymentView| {
        view.warnings
            .iter()
            .map(|warning| warning.code.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        codes(restored_view),
        [piqueld_core::ApiErrorCode::PreviewReplicasCapped]
    );
    assert_eq!(codes(restored_view), codes(first_view));
    assert_eq!(restored_view.release, first_view.release);
    assert!(restored_view.release.is_some());
    assert_eq!(
        store
            .status(&environment)
            .await
            .expect("status succeeds")
            .state,
        ApplicationState::Pending
    );
}

/// Only a succeeded deployment of the environment itself is restored,
/// through the endpoint of its kind, and never with newer secret versions
/// than it pinned.
#[tokio::test]
async fn refuses_what_cannot_run_again() {
    let temp = tempfile::tempdir().expect("tempdir succeeds");
    let store = Store::open_unsynced(temp.path().join("db"))
        .await
        .expect("open unsynced succeeds");
    let app = notes();
    let environment = save(&store, &app).await;
    let succeeded = deploy(&store, &app, 'a', true).await;
    let failed = deploy(&store, &app, 'b', false).await;
    assert!(matches!(
        restore(&store, &environment, &failed.id).await,
        Err(StoreError::Restore(RestoreError::NotRestorable { deployment, .. }))
            if deployment == failed.id
    ));
    let unknown = EnvironmentId::parse("env-unknown-0001").expect("the environment id parses");
    assert!(matches!(
        restore(&store, &unknown, &succeeded.id).await,
        Err(StoreError::NotFound)
    ));
    let preview = Restore::Preview {
        id: environment.clone(),
        deployment: succeeded.id.clone(),
    };
    assert!(matches!(
        accept(&store, preview).await,
        Err(StoreError::NotFound)
    ));

    std::fs::write(temp.path().join("secrets.key"), [42; 32]).expect("write succeeds");
    store
        .recover_secret_key(Daemon)
        .await
        .expect("recover secret key succeeds");
    assert!(matches!(
        restore(&store, &environment, &succeeded.id).await,
        Err(StoreError::Restore(RestoreError::SecretsGone { secrets, .. }))
            if secrets == ["stripe", "token"]
    ));
    assert_eq!(
        store
            .latest_operation_for_environment(&environment)
            .await
            .expect("latest operation for environment returns a value")
            .expect("the value is present")
            .id,
        failed.id
    );
}

/// Access to stored secrets narrowed since applies to a restore, though it
/// keeps the versions it pinned.
#[tokio::test]
async fn narrowed_secret_access_applies_to_restores() {
    let (_temp, store) = Store::temporary().await;
    let app = notes();
    let environment = save(&store, &app).await;
    let first = deploy(&store, &app, 'a', true).await;
    deploy(&store, &app, 'b', true).await;
    let none = SecretAccess {
        environments: EnvironmentAccess::Only([].into()),
        previews: false,
    };
    store
        .set_secret_access(Daemon, app.id(), "stripe", &none, None)
        .await
        .expect("set secret access succeeds");
    assert!(matches!(
        restore(&store, &environment, &first.id).await,
        Err(StoreError::Secret(SecretFailure::AccessDenied { secret, .. })) if secret == "stripe"
    ));
}

/// A restore keeps the applications its links were bound to, so one taking
/// a bound application's name since gains nothing.
#[tokio::test]
async fn restored_links_stay_bound_to_their_applications() {
    let (_temp, store) = Store::temporary().await;
    let saved = store.save_template(template("shop", "[spec]"), false).await;
    let shop = ApplicationId::parse(saved.application_id).expect("the application id parses");
    let app = notes();
    let mut manifest = app.to_manifest();
    manifest.spec.exports.push(Export {
        service: "web".into(),
        applications: vec!["shop".into()],
        previews: false,
    });
    let exporting = manifest
        .validate()
        .expect("validate succeeds")
        .normalize(app.id().clone());
    let environment = save(&store, &exporting).await;
    let first = deploy(&store, &exporting, 'a', true).await;
    deploy(&store, &app, 'b', true).await;
    store
        .force(crate::testing::rename_application(&shop, "market"))
        .await
        .expect("force succeeds");
    store.save_template(template("shop", "[spec]"), false).await;

    let restored = restore(&store, &environment, &first.id)
        .await
        .expect("restore succeeds");
    let target = store
        .prepared_target(&restored.id)
        .await
        .expect("prepared target returns a value")
        .expect("the value is present");
    assert_eq!(target.bindings.into_values().collect::<Vec<_>>(), [shop]);
}

/// A rollback restores the newest other deployment that succeeded, and
/// fails the failed one in the same transaction; once it is no longer
/// running, nothing changes.
#[tokio::test]
async fn rolls_back_to_the_newest_successful_deployment() {
    let (_temp, store) = Store::temporary().await;
    let app = notes();
    let environment = save(&store, &app).await;
    deploy(&store, &app, 'a', true).await;
    let newest = deploy(&store, &app, 'b', true).await;
    let failing = deploy(&store, &app, 'c', false).await;
    let (deployment, target) = store
        .rollback_target(&failing)
        .await
        .expect("rollback target returns a value")
        .expect("the value is present");
    assert_eq!(deployment, newest.id);
    assert_eq!(
        target,
        store
            .prepared_target(&newest.id)
            .await
            .expect("prepared target returns a value")
            .expect("the value is present")
    );
    let failure = OperationFailure::new(
        piqueld_core::observability::DiagnosticCode::ServiceUpdateFailed,
        "service update paused",
    );
    let rollback = store
        .roll_back(&failing, &failure, &deployment)
        .await
        .expect("roll back succeeds");
    let failed = store
        .operation(&failing.id)
        .await
        .expect("operation succeeds");
    assert_eq!(
        (failed.state, failed.error_code.as_deref()),
        (OperationState::Failed, Some("service_update_failed"))
    );
    assert_eq!(
        store
            .deployment_origin(&rollback.id)
            .await
            .expect("deployment origin succeeds"),
        DeploymentOrigin::Restore {
            deployment: newest.id.clone(),
            rolled_back: Some(failing.id.clone()),
        }
    );
    assert!(matches!(
        store.roll_back(&failing, &failure, &deployment).await,
        Err(StoreError::IllegalTransition)
    ));
    let latest = store
        .latest_operation_for_environment(&environment)
        .await
        .expect("latest operation for environment returns a value")
        .expect("the value is present");
    assert_eq!(latest.id, rollback.id);
}
