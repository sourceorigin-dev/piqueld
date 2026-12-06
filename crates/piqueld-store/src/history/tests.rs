use super::*;
use crate::testing::prebuilt;
use piqueld_core::{EnvironmentId, manifest::ApplicationTemplate};

/// How a test deployment finished.
#[derive(Clone, Copy)]
enum Outcome {
    /// Still requested.
    Pending,
    Failed {
        old: bool,
    },
    Succeeded {
        old: bool,
        promoted: bool,
    },
}

/// A store keeping three deployments per environment, and every one for a
/// day, and one successful one, with `production` of a saved application.
async fn store() -> (tempfile::TempDir, Store, EnvironmentId) {
    let (temp, store) = Store::temporary().await;
    store.assume_settings(|settings| {
        settings.retention.deployment_days = 1;
        settings.retention.deployments_per_environment = 3;
        settings.images.keep_deployments = 1;
    });
    let template = ApplicationTemplate::from(&prebuilt("app-history-test"));
    let template = template
        .to_manifest()
        .validate_template()
        .expect("validate template succeeds");
    let saved = store.save_template(template, false).await;
    let production = store.production(&saved.application_id).await;
    (temp, store, production)
}

/// Requests a deployment of `environment` for each of `outcomes`, oldest
/// first, and records how it finished, returning their IDs.
async fn deploy(store: &Store, environment: &EnvironmentId, outcomes: &[Outcome]) -> Vec<String> {
    let mut ids = Vec::new();
    for outcome in outcomes {
        let id = store
            .request_deploy(environment, None)
            .await
            .expect("request deploy succeeds")
            .id;
        let (state, old, succeeded, promoted) = match *outcome {
            Outcome::Pending => {
                ids.push(id);
                continue;
            }
            Outcome::Failed { old } => ("failed", old, false, false),
            Outcome::Succeeded { old, promoted } => ("succeeded", old, true, promoted),
        };
        let finished = if old { 0 } else { now_ms() };
        sqlx::query("UPDATE operations SET state=?1,finished_at_ms=?2,promoted=?3 WHERE id=?4")
            .bind(state)
            .bind(finished)
            .bind(promoted)
            .bind(&id)
            .execute(&store.pool)
            .await
            .expect("execute succeeds");
        sqlx::query("UPDATE deployments SET succeeded_at_ms=?1 WHERE id=?2")
            .bind(succeeded.then_some(finished))
            .bind(&id)
            .execute(&store.pool)
            .await
            .expect("execute succeeds");
        ids.push(id);
    }
    ids
}

/// The IDs of `environment`'s remaining deployments, oldest first.
async fn remaining(store: &Store, environment: &EnvironmentId) -> Vec<String> {
    let mut ids = store
        .deployments(environment, None, 100)
        .await
        .expect("deployments succeeds")
        .items
        .into_iter()
        .map(|deployment| deployment.operation.id)
        .collect::<Vec<_>>();
    ids.reverse();
    ids
}

/// Runs `sql` on `store`, binding `id`.
async fn execute(store: &Store, sql: &str, id: &str) {
    sqlx::query(sql)
        .bind(id)
        .execute(&store.pool)
        .await
        .expect("execute succeeds");
}

#[tokio::test]
async fn deployments_go_once_past_both_limits_unless_current_latest_or_restorable() {
    let (_temp, store, production) = store().await;
    let old = Outcome::Failed { old: true };
    let recent = Outcome::Failed { old: false };
    let ids = deploy(
        &store,
        &production,
        &[
            old,
            old,
            old,
            Outcome::Succeeded {
                old: true,
                promoted: true,
            },
            Outcome::Succeeded {
                old: true,
                promoted: false,
            },
            recent,
            old,
            recent,
            Outcome::Pending,
        ],
    )
    .await;
    execute(
        &store,
        "INSERT INTO job_cleanup(operation_id) VALUES(?1)",
        &ids[0],
    )
    .await;
    execute(
        &store,
        "UPDATE deployments SET origin_json=json_object('type','restore','deployment',?1) WHERE id=(SELECT MAX(id) FROM deployments)",
        &ids[1],
    )
    .await;
    store
        .prune_deployment_history()
        .await
        .expect("prune deployment history succeeds");
    let kept = |indexes: &[usize]| {
        indexes
            .iter()
            .map(|&index| ids[index].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        remaining(&store, &production).await,
        kept(&[0, 1, 3, 4, 5, 6, 7, 8])
    );

    execute(
        &store,
        "UPDATE environments SET kind='preview',branch='feature' WHERE id=?1",
        production.as_str(),
    )
    .await;
    store
        .prune_deployment_history()
        .await
        .expect("prune deployment history succeeds");
    assert_eq!(
        remaining(&store, &production).await,
        kept(&[0, 1, 3, 4, 5, 7, 8])
    );
    store
        .preview_origins(&production)
        .await
        .expect("preview origins succeeds");
}

/// The current deployment is the newest published one by creation time, not
/// by ID: IDs restart their ordering when the daemon does, so after a restart
/// with the clock behind, an older deployment can have the higher ID.
#[tokio::test]
async fn pruning_keeps_the_current_deployment_when_an_older_one_has_a_higher_id() {
    let (_temp, store, production) = store().await;
    let recent = Outcome::Failed { old: false };
    let ids = deploy(
        &store,
        &production,
        &[
            Outcome::Failed { old: true },
            Outcome::Succeeded {
                old: true,
                promoted: true,
            },
            recent,
            recent,
            recent,
        ],
    )
    .await;
    execute(
        &store,
        "UPDATE operations SET promoted=1 WHERE id=?1",
        &ids[0],
    )
    .await;
    for table in ["operations", "deployments"] {
        let sql = format!("UPDATE {table} SET created_at_ms=created_at_ms-60000 WHERE id=?1");
        execute(&store, &sql, &ids[1]).await;
    }
    store
        .prune_deployment_history()
        .await
        .expect("prune deployment history succeeds");
    let mut oldest_first = ids;
    oldest_first.swap(0, 1);
    assert_eq!(remaining(&store, &production).await, oldest_first);
}

#[tokio::test]
async fn pruning_removes_expired_builds_and_unused_releases_of_pruned_deployments() {
    let (_temp, store, production) = store().await;
    let ids = deploy(
        &store,
        &production,
        &[
            Outcome::Failed { old: true },
            Outcome::Failed { old: true },
            Outcome::Failed { old: true },
            Outcome::Failed { old: true },
            Outcome::Pending,
        ],
    )
    .await;
    let application = store
        .get(&production)
        .await
        .expect("the environment exists")
        .environment
        .application_id;
    let application = application.as_str();
    for (operation, expired) in [
        (&ids[0], true),
        (&ids[0], false),
        (&ids[4], true),
        (&ids[1], true),
    ] {
        sqlx::query("INSERT INTO builds(environment_id,operation_id,service,source_json,state,started_at_ms,log_expired) VALUES(?1,?2,'web','{}','succeeded',0,?3)")
            .bind(production.as_str())
            .bind(operation)
            .bind(expired)
            .execute(&store.pool)
            .await
            .expect("execute succeeds");
    }
    sqlx::query("UPDATE builds SET reused_build_id=4 WHERE id=3")
        .execute(&store.pool)
        .await
        .expect("execute succeeds");
    for index in 0..=KEPT_RELEASES + 1 {
        sqlx::query("INSERT INTO releases(id,application_id,content_hash,release_json,created_at_ms) VALUES(?1,?2,?1,'{}',0)")
            .bind(format!("rel-test-{index:03}"))
            .bind(application)
            .execute(&store.pool)
            .await
            .expect("execute succeeds");
    }
    sqlx::query("UPDATE deployments SET release_id='rel-test-000' WHERE id=?1")
        .bind(&ids[4])
        .execute(&store.pool)
        .await
        .expect("execute succeeds");

    store
        .prune_deployment_history()
        .await
        .expect("prune deployment history succeeds");
    assert_eq!(remaining(&store, &production).await, ids[2..]);
    let builds: Vec<(String, bool)> =
        sqlx::query_as("SELECT operation_id,log_expired FROM builds ORDER BY id")
            .fetch_all(&store.pool)
            .await
            .expect("fetch all succeeds");
    assert_eq!(
        builds,
        [
            (ids[0].clone(), false),
            (ids[4].clone(), true),
            (ids[1].clone(), true)
        ]
    );
    let releases: Vec<String> = sqlx::query_scalar("SELECT id FROM releases ORDER BY id")
        .fetch_all(&store.pool)
        .await
        .expect("fetch all succeeds");
    assert_eq!(releases.len(), 51);
    assert_eq!(releases[..2], ["rel-test-000", "rel-test-002"]);
}

/// The lowest ID is the newest release, as after a restart with the clock
/// behind: pruning past [`KEPT_RELEASES`] removes the oldest by creation time.
#[tokio::test]
async fn pruning_keeps_the_newest_releases_by_creation_time_not_by_id() {
    let (_temp, store, production) = store().await;
    let application = store
        .get(&production)
        .await
        .expect("get succeeds")
        .environment
        .application_id;
    for index in 0..=KEPT_RELEASES {
        sqlx::query("INSERT INTO releases(id,application_id,content_hash,release_json,created_at_ms) VALUES(?1,?2,?1,'{}',?3)")
            .bind(format!("rel-test-{index:03}"))
            .bind(application.as_str())
            .bind(1_000 - index)
            .execute(&store.pool)
            .await
            .expect("insert release succeeds");
    }

    store
        .prune_deployment_history()
        .await
        .expect("prune succeeds");
    let releases: Vec<String> = sqlx::query_scalar("SELECT id FROM releases ORDER BY id")
        .fetch_all(&store.pool)
        .await
        .expect("list releases succeeds");
    let newest: Vec<String> = (0..KEPT_RELEASES)
        .map(|index| format!("rel-test-{index:03}"))
        .collect();
    assert_eq!(releases, newest);
}

#[tokio::test]
async fn deployment_analytics_over_pruned_history_are_incomplete() {
    let (_temp, store, production) = store().await;
    let old = Outcome::Failed { old: true };
    deploy(&store, &production, &[old, old, old, old, Outcome::Pending]).await;
    execute(
        &store,
        "UPDATE history_coverage SET started_at_ms=0 WHERE singleton=?1",
        "1",
    )
    .await;
    let incomplete = async || {
        store
            .deployment_analytics(None, &crate::Visibility::ALL, 0, now_ms())
            .await
            .expect("deployment analytics succeeds")
            .incomplete
    };
    assert!(!incomplete().await);
    store
        .prune_deployment_history()
        .await
        .expect("prune deployment history succeeds");
    assert!(incomplete().await);
}
