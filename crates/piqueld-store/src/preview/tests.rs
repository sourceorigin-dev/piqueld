//! Preview lifecycle: idempotent creation without the application revision,
//! separation from environments, and shared secret access.
use crate::Actor::Daemon;
use crate::*;
use crate::{Mutation, MutationResponse, PreviewMutation};
use piqueld_core::{
    GitBranch, PreviewSlot,
    access::Scope,
    api::{CreatedPreview, EnvironmentAccess, PreviewLimit, SecretAccess},
    manifest::{SecretMount, ValidatedTemplate, parse_template_toml},
};

/// The repository `template` reads its manifest from, unless saved.
const NOTES: &str = "https://example.com/notes.git";

/// The `notes` application, repository-backed unless `saved`, whose `web`
/// service mounts the stored secret `stripe`.
fn template(saved: bool) -> ValidatedTemplate {
    let connection = if saved {
        String::new()
    } else {
        format!(
            "[spec.manifest]\npath='app.toml'\n[spec.manifest.repository]\nurl='{NOTES}'\nbranch='main'\n"
        )
    };
    let mut manifest = parse_template_toml(&format!(
        "api_version='piqueld.dev/v1alpha1'\nkind='Application'\n[metadata]\nname='notes'\n{connection}[[spec.services]]\nname='web'\n[spec.services.source]\ntype='image'\nimage='nginx:alpine'"
    ))
    .expect("parse template toml succeeds")
    .normalize(ApplicationId::parse("app-pending-01").expect("the application id parses"))
    .to_manifest();
    manifest.spec.services[0].secrets = vec![SecretMount {
        name: "stripe".into(),
        target: "/run/secrets/stripe".into(),
    }];
    manifest
        .validate_template()
        .expect("validate template succeeds")
}

/// Saves `template(saved)` and returns its ID.
async fn save(store: &Store, saved: bool) -> ApplicationId {
    let saved = store.save_template(template(saved), false).await;
    saved.application_id
}

/// Accepts `mutation`, which creates or deploys a preview, without a
/// revision.
async fn preview(store: &Store, mutation: PreviewMutation) -> Result<CreatedPreview, StoreError> {
    match store
        .accept(Daemon, Mutation::Preview(mutation), None, false, None)
        .await?
    {
        (MutationResponse::Preview(created), _) => Ok(*created),
        _ => panic!("preview"),
    }
}

/// Creates the preview of `branch` and `slot`, without a revision.
async fn create(
    store: &Store,
    application: &ApplicationId,
    branch: &str,
    slot: Option<&str>,
) -> Result<CreatedPreview, StoreError> {
    let mutation = PreviewMutation::Create {
        application: application.clone(),
        branch: GitBranch::parse(branch).expect("the git branch parses"),
        slot: slot.map(|slot| PreviewSlot::parse(slot).expect("the preview slot parses")),
    };
    preview(store, mutation).await
}

#[tokio::test]
async fn creating_a_preview_is_idempotent_on_branch_and_slot_and_leaves_the_revision() {
    let (_temp, store) = Store::temporary().await;
    let application = save(&store, false).await;

    let (first, second) = tokio::join!(
        create(&store, &application, "feat/login", None),
        create(&store, &application, "feat/login", None),
    );
    let (first, second) = (
        first.expect("the first item exists"),
        second.expect("the second item exists"),
    );
    assert_eq!(first.preview.id, second.preview.id);
    assert_eq!(first.operation.operation_id, second.operation.operation_id);
    assert_ne!(first.created, second.created);
    let again = create(&store, &application, "feat/login", None)
        .await
        .expect("create succeeds");
    assert!(!again.created);
    assert_eq!(again.operation.operation_id, first.operation.operation_id);

    let slotted = create(&store, &application, "feat/login", Some("agent-2"))
        .await
        .expect("create succeeds");
    assert!(slotted.created);
    assert_ne!(slotted.preview.id, first.preview.id);
    assert_ne!(slotted.preview.name, first.preview.name);

    assert_eq!(
        store
            .application(&application)
            .await
            .expect("application succeeds")
            .generation,
        1
    );
    assert_eq!(
        store
            .previews(&application)
            .await
            .expect("previews succeeds")
            .len(),
        2
    );
}

#[tokio::test]
async fn concurrent_creations_never_pass_a_preview_limit_and_repeats_never_count() {
    let (_temp, store) = Store::temporary().await;
    store.assume_settings(|settings| settings.previews.max_per_application = 2);
    let application = save(&store, false).await;

    let slots = (0..5)
        .map(|agent| format!("agent-{agent}"))
        .collect::<Vec<_>>();
    let results = futures_util::future::join_all(
        slots
            .iter()
            .map(|slot| create(&store, &application, "feat/login", Some(slot))),
    )
    .await;
    let (created, refused): (Vec<_>, Vec<_>) = results.into_iter().partition(Result::is_ok);
    let created = created.into_iter().flatten().collect::<Vec<_>>();
    assert_eq!((created.len(), refused.len()), (2, 3));
    let Err(StoreError::Environment(EnvironmentError::PreviewLimitReached(reached))) = &refused[0]
    else {
        panic!("{:?}", refused[0]);
    };
    assert_eq!(
        (reached.limit, reached.max),
        (PreviewLimit::PerApplication, 2)
    );
    let mut listed = reached
        .previews
        .iter()
        .map(|counted| {
            (
                counted.id.clone(),
                counted.preview.slug.to_string(),
                counted
                    .last_deployment
                    .as_ref()
                    .expect("the value is present")
                    .id
                    .clone(),
            )
        })
        .collect::<Vec<_>>();
    let mut expected = created
        .iter()
        .map(|created| {
            (
                created.preview.id.clone(),
                created.preview.name.to_string(),
                created.operation.operation_id.clone(),
            )
        })
        .collect::<Vec<_>>();
    listed.sort();
    expected.sort();
    assert_eq!(listed, expected);

    let slot = created[0]
        .preview
        .preview()
        .expect("preview succeeds")
        .slot
        .clone()
        .expect("the value is present");
    let again = create(&store, &application, "feat/login", Some(slot.as_str()))
        .await
        .expect("create succeeds");
    assert!(!again.created);

    store.assume_settings(|all| {
        (all.previews.max_per_application, all.previews.max_total) = (10, 1);
    });
    assert!(
        !create(&store, &application, "feat/login", Some(slot.as_str()))
            .await
            .expect("create succeeds")
            .created
    );
    assert!(matches!(
        create(&store, &application, "feat/other", None).await,
        Err(StoreError::Environment(EnvironmentError::PreviewLimitReached(reached))) if reached.limit == PreviewLimit::Total
    ));
    let usage = store
        .preview_usage(&Scope::All)
        .await
        .expect("preview usage succeeds");
    assert_eq!((usage.total, usage.limits.max_total), (2, 1));
    assert_eq!(usage.applications[0].previews, 2);

    store
        .accept(
            Daemon,
            Mutation::Preview(PreviewMutation::Delete {
                id: created[0].preview.id.clone(),
            }),
            None,
            false,
            None,
        )
        .await
        .expect("accept succeeds");
    let Err(StoreError::Environment(EnvironmentError::PreviewLimitReached(reached))) =
        create(&store, &application, "feat/other", None).await
    else {
        panic!("a preview being deleted still counts");
    };
    assert!(reached.previews.iter().any(|counted| counted.deleting));
}

#[tokio::test]
async fn previews_need_a_repository_and_environment_changes_never_reach_them() {
    let (_saved, store) = Store::temporary().await;
    let saved = save(&store, true).await;
    assert!(matches!(
        create(&store, &saved, "feat/login", None).await,
        Err(StoreError::Environment(
            EnvironmentError::PreviewRequiresRepository
        ))
    ));

    let (_temp, store) = Store::temporary().await;
    let application = save(&store, false).await;
    let preview = create(&store, &application, "feat/login", None)
        .await
        .expect("create succeeds")
        .preview;
    let production = store.production(&application).await;
    let environments = store
        .environments(&application)
        .await
        .expect("environments succeeds");
    assert_eq!(environments.len(), 1);
    assert_eq!(environments[0].id, production);

    let generation = Some(1);
    for mutation in [
        Mutation::deploy(preview.id.clone()),
        Mutation::Delete {
            id: preview.id.clone(),
        },
        Mutation::Reconcile {
            id: preview.id.clone(),
        },
        Mutation::RenameEnvironment {
            id: preview.id.clone(),
            name: EnvironmentName::parse("renamed").expect("the environment name parses"),
        },
        Mutation::SetBranch {
            id: preview.id.clone(),
            branch: TrackedBranch::new("main".into(), None).expect("the value is valid"),
        },
        Mutation::Preview(PreviewMutation::Deploy {
            id: production.clone(),
        }),
        Mutation::Preview(PreviewMutation::Delete {
            id: production.clone(),
        }),
    ] {
        let result = store
            .accept(Daemon, mutation, generation, false, None)
            .await;
        assert!(
            matches!(result, Err(StoreError::NotFound)),
            "acted on the wrong kind: {result:?}"
        );
    }
    let stale = Mutation::deploy(preview.id.clone());
    assert!(matches!(
        store.accept(Daemon, stale, Some(99), false, None).await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        store
            .accept(
                Daemon,
                Mutation::CreateEnvironment {
                    application: application.clone(),
                    name: preview.name.clone(),
                    source: None,
                },
                generation,
                false,
                None,
            )
            .await,
        Err(StoreError::AlreadyExists)
    ));
}

#[tokio::test]
async fn previews_mount_shared_secrets_only_when_their_access_allows_previews() {
    let (_temp, store) = Store::temporary().await;
    let application = save(&store, false).await;
    let preview = create(&store, &application, "feat/login", None)
        .await
        .expect("create succeeds")
        .preview;
    let stored = store
        .get(&preview.id)
        .await
        .expect("the environment exists");
    let rendered = stored
        .render(
            &template(false).normalize(application.clone()),
            "operation-1",
        )
        .expect("render succeeds")
        .application;

    store
        .put_stored_secret(Daemon, &application, "stripe", 0, b"key".to_vec(), None)
        .await
        .expect("put stored secret succeeds");
    assert!(matches!(
        store.check_secret_access(&preview, &rendered).await,
        Err(StoreError::Secret(SecretFailure::AccessDenied { secret, .. })) if secret == "stripe"
    ));
    let named = SecretAccess {
        environments: EnvironmentAccess::Only([preview.id.clone()].into()),
        previews: false,
    };
    assert!(matches!(
        store
            .set_secret_access(Daemon, &application, "stripe", &named, None)
            .await,
        Err(StoreError::InvalidInput)
    ));
    let previews = SecretAccess {
        environments: EnvironmentAccess::Only([].into()),
        previews: true,
    };
    store
        .set_secret_access(Daemon, &application, "stripe", &previews, None)
        .await
        .expect("set secret access succeeds");
    store
        .check_secret_access(&preview, &rendered)
        .await
        .expect("check secret access succeeds");
}

#[tokio::test]
async fn pruning_keeps_a_preview_once_the_repository_changed() {
    let (_temp, store) = Store::temporary().await;
    let application = save(&store, false).await;
    let preview = create(&store, &application, "feat/login", None)
        .await
        .expect("create succeeds")
        .preview;
    let prune = |repository: &str| {
        Mutation::Preview(PreviewMutation::Prune {
            id: preview.id.clone(),
            repository: repository.into(),
        })
    };
    assert!(matches!(
        store
            .accept(
                Daemon,
                prune("https://example.com/old.git"),
                None,
                false,
                None
            )
            .await,
        Err(StoreError::IdentityConflict)
    ));
    assert!(
        !store
            .get(&preview.id)
            .await
            .expect("the environment exists")
            .delete_intent()
    );
    store
        .accept(Daemon, prune(NOTES), None, false, None)
        .await
        .expect("accept succeeds");
    assert!(
        store
            .get(&preview.id)
            .await
            .expect("the environment exists")
            .delete_intent()
    );
}

/// Deploys a local snapshot of `branch` and `slot`, received for `repository`.
async fn local(
    store: &Store,
    application: &ApplicationId,
    (branch, slot): (&str, Option<&str>),
    (repository, commit): (&str, &str),
) -> Result<CreatedPreview, StoreError> {
    let mutation = PreviewMutation::Local {
        application: application.clone(),
        branch: GitBranch::parse(branch).expect("the git branch parses"),
        slot: slot.map(|slot| PreviewSlot::parse(slot).expect("the preview slot parses")),
        repository: repository.into(),
        snapshot: piqueld_core::api::LocalSnapshot {
            commit: commit.into(),
            base: Some("b".repeat(40)),
        },
    };
    preview(store, mutation).await
}

/// Opens a store, saves the repository-backed application in it, and
/// deploys a local snapshot of `feat/x` to a new preview of it.
async fn local_preview() -> (tempfile::TempDir, Store, ApplicationId, CreatedPreview) {
    let (temp, store) = Store::temporary().await;
    let application = save(&store, false).await;
    let created = local(
        &store,
        &application,
        ("feat/x", None),
        (NOTES, &"1".repeat(40)),
    )
    .await
    .expect("local succeeds");
    (temp, store, application, created)
}

/// `preview deploy --local` creates previews as `preview create` does,
/// within the same limits, but always deploys the snapshot, recording it in
/// history. A snapshot received for another repository is refused.
#[tokio::test]
async fn local_snapshots_create_previews_within_limits_and_record_their_provenance() {
    let (_temp, store) = Store::temporary().await;
    store.assume_settings(|settings| settings.previews.max_per_application = 1);
    let application = save(&store, false).await;
    let (first, second) = ("1".repeat(40), "2".repeat(40));
    let created = local(&store, &application, ("feat/x", None), (NOTES, &first))
        .await
        .expect("local succeeds");
    assert!(created.created);
    let again = local(&store, &application, ("feat/x", None), (NOTES, &second))
        .await
        .expect("local succeeds");
    assert_eq!(
        (again.created, &again.preview.id),
        (false, &created.preview.id)
    );
    assert_ne!(again.operation.operation_id, created.operation.operation_id);
    let history = store
        .deployments(&created.preview.id, None, 3)
        .await
        .expect("deployments succeeds");
    let origins = history
        .items
        .iter()
        .map(|deployment| &deployment.origin)
        .collect::<Vec<_>>();
    let snapshot = |commit: &str| {
        piqueld_core::api::DeploymentOrigin::Local(piqueld_core::api::LocalSnapshot {
            commit: commit.into(),
            base: Some("b".repeat(40)),
        })
    };
    assert_eq!(origins, [&snapshot(&second), &snapshot(&first)]);

    assert!(matches!(
        local(
            &store,
            &application,
            ("feat/x", Some("agent-2")),
            (NOTES, &first)
        )
        .await,
        Err(StoreError::Environment(
            EnvironmentError::PreviewLimitReached(_)
        ))
    ));
    assert!(matches!(
        local(
            &store,
            &application,
            ("feat/x", None),
            ("https://example.com/old.git", &first)
        )
        .await,
        Err(StoreError::IdentityConflict)
    ));
}

/// A preview running or deploying a local snapshot may never have been
/// pushed, so pruning keeps it, even once a redeployment of its branch head
/// failed, until one replaced the snapshot; and, like every preview, it
/// can't be a promotion source.
#[tokio::test]
async fn local_snapshot_previews_are_not_pruned_nor_promotion_sources() {
    let (_temp, store, application, created) = local_preview().await;
    let preview = created.preview;
    let prepared = async |operation: &str| {
        sqlx::query(
            "UPDATE operations SET promoted=1,state='succeeded',finished_at_ms=1 WHERE id=?1",
        )
        .bind(operation)
        .execute(&store.pool)
        .await
        .expect("execute succeeds");
    };
    let accept = async |mutation| store.accept(Daemon, mutation, None, true, None).await;
    let prune = || {
        Mutation::Preview(PreviewMutation::Prune {
            id: preview.id.clone(),
            repository: NOTES.into(),
        })
    };
    assert!(matches!(
        accept(prune()).await,
        Err(StoreError::IdentityConflict)
    ));
    assert!(
        !store
            .get(&preview.id)
            .await
            .expect("the environment exists")
            .delete_intent()
    );

    let promoted = Mutation::CreateEnvironment {
        application: application.clone(),
        name: EnvironmentName::parse("production-2").expect("the environment name parses"),
        source: Some(SourceChoice::PromoteFrom(preview.id.clone())),
    };
    assert!(matches!(
        accept(promoted).await,
        Err(StoreError::Promotion(PromotionError::SourceInvalid { .. }))
    ));

    prepared(&created.operation.operation_id).await;
    let redeploy = || {
        Mutation::Preview(PreviewMutation::Deploy {
            id: preview.id.clone(),
        })
    };
    accept(redeploy()).await.expect("accept succeeds");
    sqlx::query("UPDATE operations SET state='failed',finished_at_ms=1 WHERE environment_id=?1 AND promoted=0")
        .bind(preview.id.as_str())
        .execute(&store.pool)
        .await
        .expect("execute succeeds");
    assert!(matches!(
        accept(prune()).await,
        Err(StoreError::IdentityConflict)
    ));
    let MutationResponse::Operation(replaced) =
        accept(redeploy()).await.expect("accept succeeds").0
    else {
        panic!("operation")
    };
    prepared(&replaced.operation_id).await;
    accept(prune()).await.expect("accept succeeds");
    assert!(
        store
            .get(&preview.id)
            .await
            .expect("the environment exists")
            .delete_intent()
    );
}

/// A restore of a local snapshot runs that snapshot, so its preview still
/// counts as running one, however many restores lie in between.
#[tokio::test]
async fn restored_local_snapshots_are_still_local() {
    let (_temp, store, _, created) = local_preview().await;
    let preview = created.preview.id;
    let restore = |of: &str| serde_json::json!({"type": "restore", "deployment": of}).to_string();
    let mut restored = created.operation.operation_id;
    for _ in 0..2 {
        let deploy = Mutation::Preview(PreviewMutation::Deploy {
            id: preview.clone(),
        });
        let (MutationResponse::Operation(accepted), _) = store
            .accept(Daemon, deploy, None, false, None)
            .await
            .expect("accept succeeds")
        else {
            panic!("operation")
        };
        sqlx::query("UPDATE deployments SET origin_json=?1 WHERE id=?2")
            .bind(restore(&restored))
            .bind(&accepted.operation_id)
            .execute(&store.pool)
            .await
            .expect("execute succeeds");
        restored = accepted.operation_id;
    }
    let origins = store
        .preview_origins(&preview)
        .await
        .expect("preview origins succeeds");
    assert!(origins.local());
    assert!(matches!(
        origins.latest,
        Some(piqueld_core::api::DeploymentOrigin::Local(_))
    ));
}

/// Only a request that changes something records itself: asking again for
/// an existing preview, or for a deletion already pending, commits nothing,
/// records nothing, and so succeeds even when audit records can't be
/// written.
#[tokio::test]
async fn repeated_preview_requests_change_and_record_nothing() {
    let (_temp, store) = Store::temporary().await;
    let application = save(&store, false).await;
    let route = "POST /api/v1/applications/{id}/previews";
    let accept = async |mutation: PreviewMutation| {
        let request = testing::audit_request(route);
        let author = Author {
            actor: Daemon,
            request: Some(&request),
        };
        let mutation = Mutation::Preview(mutation);
        let accepted = store.accept(author, mutation, None, false, None).await;
        (
            accepted.map(|(response, _)| response),
            request.recorded.get(),
        )
    };
    let create = || PreviewMutation::Create {
        application: application.clone(),
        branch: GitBranch::parse("feat/login").expect("the git branch parses"),
        slot: None,
    };
    let (Ok(MutationResponse::Preview(created)), true) = accept(create()).await else {
        panic!("a new preview records itself");
    };
    let id = created.preview.id;
    let delete = || PreviewMutation::Delete { id: id.clone() };
    let repeat = async |mutation| {
        store.refuse_audit(true).await;
        let (accepted, recorded) = accept(mutation).await;
        store.refuse_audit(false).await;
        assert!(accepted.is_ok() && !recorded);
    };
    repeat(create()).await;
    assert!(accept(delete()).await.1);
    repeat(delete()).await;
    assert_eq!(store.audit_actions().await.len(), 2);
}

/// Asking for an existing preview without an operation deploys it, and so
/// wakes the controller.
#[tokio::test]
async fn requesting_a_preview_without_an_operation_deploys_it_and_wakes_the_controller() {
    let (_temp, store) = Store::temporary().await;
    let application = save(&store, false).await;
    let created = create(&store, &application, "feat/login", None)
        .await
        .expect("create succeeds");
    sqlx::query("DELETE FROM operations WHERE environment_id=?1")
        .bind(created.preview.id.as_str())
        .execute(&store.pool)
        .await
        .expect("execute succeeds");

    let mutation = Mutation::Preview(PreviewMutation::Create {
        application,
        branch: GitBranch::parse("feat/login").expect("the git branch parses"),
        slot: None,
    });
    let (MutationResponse::Preview(again), wake) = store
        .accept(Daemon, mutation, None, false, None)
        .await
        .expect("accept succeeds")
    else {
        panic!("preview")
    };
    assert!(!again.created);
    assert_ne!(again.operation.operation_id, created.operation.operation_id);
    assert!(wake);
}
