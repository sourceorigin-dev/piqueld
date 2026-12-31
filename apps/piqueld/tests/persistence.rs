//! Durable desired state and operation history.

#![expect(
    clippy::expect_used,
    reason = "Integration tests and their helpers fail the test by panicking."
)]

#[path = "support/prebuilt.rs"]
mod prebuilt;
#[path = "support/sqlite.rs"]
mod sqlite;

use piqueld_core::api::Page;
use piqueld_core::manifest::ApplicationTemplate;
use piqueld_core::observability::DiagnosticCode;
use piqueld_core::{EnvironmentId, NormalizedApplication, Operation, OperationState};
use piqueld_store::OperationFailure;
use piqueld_store::{Store, StoreError};

fn application() -> NormalizedApplication {
    prebuilt::application("app-persist-01")
}

/// The fixture saved as application `id`, named `name`.
fn application_named(id: &str, name: &str) -> NormalizedApplication {
    let mut manifest = prebuilt::manifest();
    manifest.metadata.name = name.into();
    manifest
        .validate()
        .expect("fixture variant is valid")
        .normalize(piqueld_core::ApplicationId::parse(id).expect("fixture ID is valid"))
}

/// Saves `application` with its resolved target, without a revision check.
async fn save(store: &Store, application: &NormalizedApplication) -> Operation {
    store
        .save_application(
            &ApplicationTemplate::from(application),
            Some(&prebuilt::resolver(application, store.instance_id())),
            None,
        )
        .await
        .expect("application saved")
}

/// Every item of the pages `page` returns for each cursor, from the first.
async fn all_pages<T>(mut page: impl AsyncFnMut(Option<String>) -> Page<T>) -> Vec<T> {
    let mut items = Vec::new();
    let mut cursor = None;
    loop {
        let next = page(cursor).await;
        items.extend(next.items);
        cursor = next.next_cursor;
        if cursor.is_none() {
            return items;
        }
    }
}

#[tokio::test]
async fn fresh_database_persists_resolved_state_and_deletion_intent() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let database = directory.path().join("control-plane.db");
    let store = Store::open_unsynced(&database)
        .await
        .expect("fresh database opens");
    let application = application();
    let created = save(&store, &application).await;
    let environment = created.environment_id.clone();
    let mut desired = prebuilt::resolve(&application, &environment, store.instance_id());
    store
        .bind_existing_volumes(&mut desired)
        .await
        .expect("bind existing volumes succeeds");
    let stored = store.get(&environment).await.expect("application readable");
    assert_eq!(stored.resolved, Some(desired.clone()));
    assert!(!stored.delete_intent());
    assert_eq!(
        store
            .operation(&created.id)
            .await
            .expect("the operation loads")
            .state,
        OperationState::Requested
    );

    let deleted = store
        .request_delete(&environment)
        .await
        .expect("deletion saved");
    assert_eq!(
        store
            .operation(&created.id)
            .await
            .expect("the operation loads")
            .state,
        OperationState::Superseded
    );
    assert_eq!(deleted.state, OperationState::Requested);
    assert!(
        store
            .get(&environment)
            .await
            .expect("the environment exists")
            .delete_intent()
    );
    drop(store);

    let reopened = Store::open_unsynced(&database)
        .await
        .expect("database reopens");
    let stored = reopened
        .get(&environment)
        .await
        .expect("the environment exists");
    assert!(stored.delete_intent());
    assert_eq!(
        stored
            .resolved
            .expect("the environment has a resolved target"),
        desired
    );
    reopened
        .transition_operation(
            &deleted.id,
            OperationState::Requested,
            OperationState::Running,
            None,
        )
        .await
        .expect("the operation transitions");
    let running = reopened
        .operation(&deleted.id)
        .await
        .expect("the operation loads");
    reopened
        .finish_delete_operation(&running)
        .await
        .expect("the delete operation finishes");
    assert!(matches!(
        reopened.get(&environment).await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        reopened.operation(&deleted.id).await,
        Err(StoreError::NotFound)
    ));
    let events = reopened
        .events(Some(&environment), None, 100)
        .await
        .expect("the events list");
    assert!(
        events
            .items
            .iter()
            .any(|event| event.application_id.as_ref() == Some(application.id()))
    );
}

#[tokio::test]
async fn replacement_cancels_previous_work_and_retry_reuses_the_failed_operation() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let store = Store::open_unsynced(directory.path().join("state.db"))
        .await
        .expect("the store opens");
    let application = application();
    let first = save(&store, &application).await;
    let mut replacement = application.to_manifest();
    replacement.spec.services[0].replicas = 2.into();
    let replacement = replacement
        .validate()
        .expect("the value validates")
        .normalize(application.id().clone());
    let replaced = save(&store, &replacement).await;
    assert_ne!(first.id, replaced.id);
    assert_eq!(
        store
            .operation(&first.id)
            .await
            .expect("the operation loads")
            .state,
        OperationState::Superseded
    );
    assert_eq!(
        store
            .get(&first.environment_id)
            .await
            .expect("the environment exists")
            .application
            .application,
        ApplicationTemplate::from(&replacement)
    );
    store
        .transition_operation(
            &replaced.id,
            OperationState::Requested,
            OperationState::Running,
            None,
        )
        .await
        .expect("the operation transitions");
    store
        .transition_operation(
            &replaced.id,
            OperationState::Running,
            OperationState::Failed,
            Some(&OperationFailure::new(
                DiagnosticCode::DockerRequestFailed,
                "unavailable",
            )),
        )
        .await
        .expect("the operation transitions");
    let failed = store
        .operation(&replaced.id)
        .await
        .expect("the operation loads");
    let retried = store
        .request_reconcile(&failed.environment_id, &failed.id)
        .await
        .expect("request reconcile succeeds")
        .expect("the operation is retried");
    assert_eq!(retried.id, replaced.id);
    assert_eq!(retried.state, OperationState::Requested);
    assert_eq!(retried.error_code, None);
    assert_eq!(retried.error_message, None);
    assert!(matches!(
        store
            .get(&EnvironmentId::parse("missing-app").expect("the environment id parses"))
            .await,
        Err(StoreError::NotFound)
    ));
}

#[tokio::test]
async fn list_quarantines_corrupt_rows_and_get_stays_fail_closed() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let database = directory.path().join("control-plane.db");
    let store = Store::open_unsynced(&database)
        .await
        .expect("fresh database opens");
    let corrupt = application();
    let healthy = application_named("app-persist-02", "archive");
    let corrupt_environment = save(&store, &corrupt).await.environment_id;
    let healthy_environment = save(&store, &healthy).await.environment_id;

    sqlx::query("UPDATE applications SET desired_json='{}' WHERE id=?1")
        .bind(corrupt.id().as_str())
        .execute(&mut sqlite::connect(&database).await)
        .await
        .expect("row can be corrupted");

    let summaries = store
        .list_summaries(&piqueld_core::access::Scope::All, None, None, 50)
        .await
        .expect("summary listing does not read manifest documents");
    assert_eq!(summaries.items.len(), 2);
    assert_eq!(&summaries.items[0].id, corrupt.id());
    assert_eq!(&summaries.items[1].id, healthy.id());

    let page = store
        .list(None, 50)
        .await
        .expect("listing tolerates a corrupt row");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id(), &healthy_environment);
    assert_eq!(page.next_cursor, None);
    store
        .get(&corrupt_environment)
        .await
        .expect_err("`get` should be rejected");

    let third = application_named("app-persist-03", "gallery");
    let third = save(&store, &third).await.environment_id;
    let fourth = application_named("app-persist-04", "wiki");
    let fourth = save(&store, &fourth).await.environment_id;

    let ids = |page: &piqueld_store::EnvironmentPage| {
        page.items
            .iter()
            .map(|environment| environment.id().to_string())
            .collect::<Vec<_>>()
    };
    let first_page = store
        .list(None, 2)
        .await
        .expect("first page tolerates a corrupt row");
    assert_eq!(
        ids(&first_page),
        [healthy_environment.as_str()],
        "the corrupt row is quarantined inside the full page"
    );
    let next_cursor = first_page.next_cursor.expect("full page reports a cursor");

    let second_page = store
        .list(Some(next_cursor.as_str()), 2)
        .await
        .expect("second page tolerates a corrupt row");
    assert_eq!(
        ids(&second_page),
        [third.as_str(), fourth.as_str()],
        "the remaining healthy application follows the quarantined page"
    );
}

#[tokio::test]
async fn deployment_history_survives_pruning_and_events_have_independent_retention() {
    let directory = tempfile::tempdir().expect("the temporary directory is created");
    let store = Store::open_unsynced(directory.path().join("state.db"))
        .await
        .expect("the store opens");
    let app = application();
    let first = store
        .save_application(
            &ApplicationTemplate::from(&app),
            Some(&prebuilt::resolver(&app, store.instance_id())),
            Some(0),
        )
        .await
        .expect("the application saves");
    let environment = first.environment_id.clone();
    let second = store
        .request_deploy(&environment, Some(1))
        .await
        .expect("request deploy succeeds");
    store
        .prune_finished_operations(i64::MAX)
        .await
        .expect("prune finished operations succeeds");
    store
        .operation(&first.id)
        .await
        .expect("`operation` should succeed");
    store
        .operation(&second.id)
        .await
        .expect("`operation` should succeed");
    assert!(
        store
            .prepared_target(&first.id)
            .await
            .expect("prepared target succeeds")
            .is_some()
    );
    assert!(
        store
            .prepared_target(&second.id)
            .await
            .expect("prepared target succeeds")
            .is_none()
    );
    let events = store
        .events(Some(&environment), None, 100)
        .await
        .expect("the events list");
    assert!(
        events
            .items
            .iter()
            .any(|event| event.operation_id.as_deref() == Some(&first.id)
                && event.kind == "operation_superseded")
    );
    store
        .prune_events(i64::MAX)
        .await
        .expect("the events prune");
    assert!(
        store
            .events(None, None, 100)
            .await
            .expect("the events list")
            .items
            .is_empty()
    );
    store.get(&environment).await.expect("`get` should succeed");
    store
        .operation(&second.id)
        .await
        .expect("`operation` should succeed");
}

#[tokio::test]
async fn history_pages_remain_application_scoped_and_break_creation_time_ties_by_id() {
    let directory = tempfile::tempdir().expect("the temporary directory is created");
    let database = directory.path().join("history.db");
    let store = Store::open_unsynced(&database)
        .await
        .expect("the store opens");
    let app = application();
    let other = application_named("app-other", "other");
    let initial = store
        .save_application(&ApplicationTemplate::from(&app), None, Some(0))
        .await
        .expect("the application saves");
    let env = initial.environment_id.clone();
    let other = store
        .save_application(&ApplicationTemplate::from(&other), None, Some(0))
        .await
        .expect("the application saves")
        .environment_id;
    let mut expected_deployments = vec![initial.id];
    for _ in 0..3 {
        expected_deployments.push(
            store
                .request_deploy(&env, Some(1))
                .await
                .expect("request deploy succeeds")
                .id,
        );
        store
            .request_deploy(&other, Some(1))
            .await
            .expect("request deploy succeeds");
    }
    expected_deployments.sort_unstable_by(|left, right| right.cmp(left));

    sqlx::query("UPDATE operations SET created_at_ms=1")
        .execute(&mut sqlite::connect(&database).await)
        .await
        .expect("the statement executes");
    let deployments = all_pages(async |cursor| {
        store
            .deployments(&env, cursor.as_deref(), 2)
            .await
            .expect("the deployments list")
    })
    .await;
    for deployment in &deployments {
        assert_eq!(deployment.operation.environment_id, env);
    }
    let deployments = deployments
        .into_iter()
        .map(|deployment| deployment.operation.id)
        .collect::<Vec<_>>();
    assert_eq!(deployments, expected_deployments);

    let expected_events = store
        .events(None, None, 100)
        .await
        .expect("the events list")
        .items
        .into_iter()
        .filter(|event| event.environment_id.as_ref() == Some(&env))
        .map(|event| event.id)
        .collect::<Vec<_>>();
    let events = all_pages(async |cursor| {
        store
            .events(Some(&env), cursor.as_deref(), 2)
            .await
            .expect("the events list")
    })
    .await;
    for event in &events {
        assert_eq!(event.environment_id.as_ref(), Some(&env));
    }
    let events = events.into_iter().map(|event| event.id).collect::<Vec<_>>();
    assert_eq!(events, expected_events);
    let absent = EnvironmentId::parse("app-absent").expect("the environment id parses");
    assert!(
        store
            .events(Some(&absent), None, 2)
            .await
            .expect("the events list")
            .items
            .is_empty()
    );
}
