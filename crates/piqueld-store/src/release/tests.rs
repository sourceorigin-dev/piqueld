use super::*;
use crate::Actor::Daemon;
use crate::testing::{prebuilt, pulled, target};
use crate::{Mutation, Promotion, PromotionMutation};
use piqueld_core::api::{DeploymentOrigin, PromotionSelection};
use piqueld_core::{ResolvedSource, ServiceName, manifest::ApplicationTemplate};
use std::collections::BTreeMap;

/// Saves `notes` with a `staging` environment next to `production`.
async fn save_with_staging(store: &Store) -> (ApplicationId, EnvironmentId, EnvironmentId) {
    let template = ApplicationTemplate::from(&prebuilt("app-notes-test"));
    let template = template
        .to_manifest()
        .validate_template()
        .expect("validate template succeeds");
    let saved = store.save_template(template, false).await;
    let application = saved.application_id;
    let staging = store.add_environment(&application, "staging").await;
    let production = store.production(&application).await;
    (application, production, staging)
}

/// Deploys `environment` and prepares it with `web` pulled as `web`,
/// returning the deployment's ID.
async fn prepare(store: &Store, environment: &EnvironmentId, web: ResolvedSource) -> String {
    let operation = store
        .request_deploy(environment, None)
        .await
        .expect("request deploy succeeds");
    store.mark_running(&operation.id).await;
    let rendering = store
        .deployment_snapshot(&operation.id)
        .await
        .expect("deployment snapshot succeeds")
        .rendering
        .expect("rendering is present");
    let target = target(
        &rendering.application,
        environment,
        store.instance_id().as_str(),
        web,
    );
    store
        .save_prepared(&operation, &target)
        .await
        .expect("save prepared succeeds");
    operation.id
}

/// The release each of `environment`'s deployments references, by deployment ID.
async fn deployment_releases(
    store: &Store,
    environment: &EnvironmentId,
) -> BTreeMap<String, Option<ReleaseId>> {
    store
        .deployments(environment, None, 10)
        .await
        .expect("deployments succeeds")
        .items
        .into_iter()
        .map(|deployment| (deployment.operation.id, deployment.release))
        .collect()
}

#[tokio::test]
async fn identical_preparations_share_a_release_that_outlives_its_environment() {
    let (_temp, store) = Store::temporary().await;
    let (application, production, staging) = save_with_staging(&store).await;
    let first = prepare(&store, &production, pulled('a')).await;
    let shared = prepare(&store, &staging, pulled('a')).await;
    let updated = prepare(&store, &production, pulled('b')).await;

    let releases = store
        .releases(&application, None, 10)
        .await
        .expect("releases succeeds")
        .items;
    let [newer, older] = releases.as_slice() else {
        panic!("two releases, got {releases:?}")
    };
    let web = ServiceName::parse("web").expect("the service name parses");
    assert_eq!(older.release.sources()[&web], pulled('a'));
    assert_eq!(newer.release.sources()[&web], pulled('b'));
    assert_eq!(older.release.commit(), None);
    assert_eq!(
        older.fingerprint.services()[&web],
        piqueld_core::BuildInputs::new(&pulled('a').requested(), None)
    );
    assert_eq!(older.content_hash, older.release.content_hash());
    let production_releases = deployment_releases(&store, &production).await;
    assert_eq!(production_releases[&first].as_ref(), Some(&older.id));
    assert_eq!(production_releases[&updated].as_ref(), Some(&newer.id));
    assert_eq!(
        deployment_releases(&store, &staging).await[&shared].as_ref(),
        Some(&older.id)
    );

    let deletion = store
        .request_delete(&staging)
        .await
        .expect("request delete succeeds");
    store.mark_running(&deletion.id).await;
    store
        .finish_delete_operation(&deletion)
        .await
        .expect("finish delete operation succeeds");
    assert!(matches!(
        store.get(&staging).await,
        Err(StoreError::NotFound)
    ));
    let remaining = store
        .releases(&application, None, 10)
        .await
        .expect("releases succeeds")
        .items;
    assert_eq!(
        remaining
            .iter()
            .map(|release| &release.id)
            .collect::<Vec<_>>(),
        [&newer.id, &older.id]
    );
}

/// Once an environment's deletion finishes, a request that changed it,
/// replayed with its request ID, is treated as new rather than answered
/// with the stored response: an environment's or a promotion's.
#[tokio::test]
async fn deleting_an_environment_forgets_the_receipts_naming_it() {
    let (_temp, store) = Store::temporary().await;
    let (application, production, staging) = save_with_staging(&store).await;
    prepare(&store, &production, pulled('a')).await;
    let release = store
        .releases(&application, None, 1)
        .await
        .expect("releases succeeds")
        .items
        .remove(0)
        .id;
    let requests = |promotion| {
        [
            (
                "set-source",
                Mutation::Promotion(PromotionMutation::SetSource {
                    id: staging.clone(),
                    promote_from: Some(production.clone()),
                }),
            ),
            (
                "promote",
                Mutation::Promotion(PromotionMutation::Promote {
                    id: staging.clone(),
                    selection: PromotionSelection::Release {
                        release: release.clone(),
                    },
                    promotion,
                }),
            ),
        ]
    };
    let pinned = Promotion {
        release: release.clone(),
        origin: DeploymentOrigin::Release,
        generated: Vec::new(),
    };
    for (request_id, mutation) in requests(Some(pinned)) {
        store
            .accept(Daemon, mutation, None, true, Some(request_id))
            .await
            .expect("accept succeeds");
    }

    let deletion = store
        .request_delete(&staging)
        .await
        .expect("request delete succeeds");
    store.mark_running(&deletion.id).await;
    store
        .finish_delete_operation(&deletion)
        .await
        .expect("finish delete operation succeeds");
    for (request_id, replay) in requests(None) {
        let stored = store
            .replay(Daemon, &replay, true, Some(request_id))
            .await
            .expect("replay succeeds");
        assert!(
            stored.is_none(),
            "{request_id} still replays {stored:?} for the deleted environment"
        );
    }
}

/// A release recorded while the clock is behind the application's newest one,
/// as after a restart with the clock behind, still comes after it.
#[tokio::test]
async fn a_release_recorded_with_the_clock_behind_comes_after_the_newest() {
    let (_temp, store) = Store::temporary().await;
    let (_, production, _) = save_with_staging(&store).await;
    prepare(&store, &production, pulled('a')).await;
    let ahead: i64 = 4_102_444_800_000;
    sqlx::query("UPDATE releases SET created_at_ms=?1")
        .bind(ahead)
        .execute(&store.pool)
        .await
        .expect("move release time succeeds");

    prepare(&store, &production, pulled('b')).await;
    let created: Vec<i64> =
        sqlx::query_scalar("SELECT created_at_ms FROM releases ORDER BY created_at_ms")
            .fetch_all(&store.pool)
            .await
            .expect("list release times succeeds");
    assert_eq!(created, [ahead, ahead + 1]);
}

#[tokio::test]
async fn releases_page_newest_first_by_creation_time_not_by_id() {
    let (_temp, store) = Store::temporary().await;
    let (application, production, _) = save_with_staging(&store).await;
    let first = prepare(&store, &production, pulled('a')).await;
    let second = prepare(&store, &production, pulled('b')).await;
    let releases = deployment_releases(&store, &production).await;
    let release = |deployment: &str| {
        releases[deployment]
            .clone()
            .expect("the deployment has a release")
    };
    let (first, second) = (release(&first), release(&second));
    sqlx::query("UPDATE releases SET created_at_ms=created_at_ms+60000 WHERE id=?1")
        .bind(first.as_str())
        .execute(&store.pool)
        .await
        .expect("move release time succeeds");

    let newest = store
        .releases(&application, None, 1)
        .await
        .expect("releases succeeds");
    let older = store
        .releases(&application, newest.next_cursor.as_deref(), 1)
        .await
        .expect("releases after the cursor succeeds");
    let listed: Vec<_> = newest
        .items
        .iter()
        .chain(&older.items)
        .map(|release| &release.id)
        .collect();
    assert_eq!(listed, [&first, &second]);
    assert_eq!(older.next_cursor, None);
}
