//! Tests for the audit trail: its chain, pruning and transactions.
use crate::testing::refused;
use crate::*;

/// Pruning stops at the oldest retained record: one recorded after the
/// clock stepped back keeps it, rather than taking it along.
#[tokio::test]
async fn audit_pruning_keeps_records_after_a_retained_one() {
    let (_temp, store) = Store::temporary().await;
    store.assume_settings(|settings| settings.retention.audit_days = 1);
    for (peer, at) in [("a", 0), ("b", now_ms()), ("c", 0)] {
        store
            .record_audit_at(&refused(peer), at)
            .await
            .expect("the store can record audit at");
    }
    store
        .prune_audit()
        .await
        .expect("the store can prune audit");
    let kept = sqlx::query_scalar::<_, String>("SELECT peer FROM audit_events ORDER BY id")
        .fetch_all(&store.pool)
        .await
        .expect("the rows load");
    assert_eq!(kept, ["b", "c"]);
    let verified = store
        .verify_audit()
        .await
        .expect("the store can verify audit");
    assert_eq!((verified.checked, verified.broken_at), (2, None));
}

/// The audit chain detects edited, renumbered, inserted, and removed records,
/// and pruning keeps it verifiable without ever erasing a broken part.
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "one scenario reads top to bottom")]
async fn the_audit_chain_detects_alteration_and_survives_pruning() {
    let (_temp, store) = Store::temporary().await;
    store.assume_settings(|settings| settings.retention.audit_days = 1);
    let now = now_ms();
    for (peer, at) in [("a", 0), ("b", 0), ("c", now), ("d", now)] {
        let mut event = refused(peer);
        event.origin.tailnet = (peer == "d").then(|| "tag:ci on runner".into());
        event.origin.operator =
            (peer == "d").then_some(piqueld_core::auth::HostOperator { uid: 1000 });
        event.origin.tool = (peer == "c").then_some("deploy_environment");
        store
            .record_audit_at(&event, at)
            .await
            .expect("the store can record audit at");
    }
    let intact = store
        .verify_audit()
        .await
        .expect("the store can verify audit");
    assert_eq!((intact.checked, intact.broken_at), (4, None));
    let renamed = "UPDATE audit_events SET tailnet='tag:prod on runner' WHERE peer='d'";
    sqlx::query(renamed)
        .execute(&store.pool)
        .await
        .expect("the statement executes");
    let d_id: i64 = sqlx::query_scalar("SELECT id FROM audit_events WHERE peer='d'")
        .fetch_one(&store.pool)
        .await
        .expect("the row is present");
    assert_eq!(
        store
            .verify_audit()
            .await
            .expect("the store can verify audit")
            .broken_at,
        Some(d_id)
    );
    let restore = "UPDATE audit_events SET tailnet='tag:ci on runner' WHERE peer='d'";
    sqlx::query(restore)
        .execute(&store.pool)
        .await
        .expect("the statement executes");
    let operator = "UPDATE audit_events SET operator_uid=0 WHERE peer='d'";
    sqlx::query(operator)
        .execute(&store.pool)
        .await
        .expect("the statement executes");
    assert_eq!(
        store
            .verify_audit()
            .await
            .expect("the store can verify audit")
            .broken_at,
        Some(d_id)
    );
    let restore = "UPDATE audit_events SET operator_uid=1000 WHERE peer='d'";
    sqlx::query(restore)
        .execute(&store.pool)
        .await
        .expect("the statement executes");
    let run = async |sql: &str| {
        sqlx::query(sql)
            .execute(&store.pool)
            .await
            .expect("the statement executes");
        store
            .verify_audit()
            .await
            .expect("the store can verify audit")
    };
    let edited = run("UPDATE audit_events SET status=200 WHERE peer='b'").await;
    assert_eq!(edited.broken_at, Some(2));
    store
        .prune_audit()
        .await
        .expect("the store can prune audit");
    assert_eq!(
        store
            .verify_audit()
            .await
            .expect("the store can verify audit"),
        edited
    );
    run("UPDATE audit_events SET status=404 WHERE peer='b'").await;
    store
        .prune_audit()
        .await
        .expect("the store can prune audit");
    let pruned = store
        .verify_audit()
        .await
        .expect("the store can verify audit");
    assert_eq!((pruned.checked, pruned.broken_at), (2, None));
    assert_eq!(pruned.anchor.expect("the store can anchor").id, 2);
    assert_eq!(pruned.head, intact.head);
    let edited = run("UPDATE audit_events SET environment_id='env-other' WHERE peer='c'").await;
    assert_eq!(edited.broken_at, Some(3));
    run("UPDATE audit_events SET environment_id=NULL WHERE peer='c'").await;
    let retooled = run("UPDATE audit_events SET tool='delete_preview' WHERE peer='c'").await;
    assert_eq!(retooled.broken_at, Some(3));
    run("UPDATE audit_events SET tool='deploy_environment' WHERE peer='c'").await;
    let renumbered = run("UPDATE audit_events SET id=9223372036854775807 WHERE peer='d'").await;
    assert_eq!(renumbered.broken_at, Some(i64::MAX));
    assert!(matches!(
        store.record_audit(&refused("e")).await,
        Err(StoreError::Corrupt)
    ));
    run("UPDATE audit_events SET id=4 WHERE peer='d'").await;
    for id in [-5, i64::MIN] {
        let forged = format!(
            "INSERT INTO audit_events(id,created_at_ms,action,outcome,status) \
            VALUES({id},0,'forged','allowed',200)"
        );
        assert_eq!(run(&forged).await.broken_at, Some(id));
        store
            .prune_audit()
            .await
            .expect("the store can prune audit");
        assert_eq!(
            store
                .verify_audit()
                .await
                .expect("the store can verify audit")
                .broken_at,
            Some(id)
        );
        run(&format!("DELETE FROM audit_events WHERE id={id}")).await;
    }
    let half = sqlx::query("UPDATE audit_chain SET pruned_link=NULL");
    let refused = half.execute(&store.pool).await;
    assert!(
        matches!(refused, Err(sqlx::Error::Database(_))),
        "{refused:?}"
    );
    let removed = run("DELETE FROM audit_events WHERE peer='c'").await;
    assert_eq!(
        removed.broken_at,
        Some(4),
        "removing breaks the next record"
    );
}

/// A record appended inside a write transaction commits or rolls back with
/// it: a rolled-back append leaves neither a row nor a gap in the IDs, and
/// appends interleaved with background records and pruning keep the chain
/// verifiable.
#[tokio::test]
async fn audit_appends_commit_and_roll_back_with_their_transaction() {
    let (_temp, store) = Store::temporary().await;
    store.assume_settings(|settings| settings.retention.audit_days = 1);
    let now = now_ms();
    let append = async |peer: &str, at: i64, commit: bool| {
        let mut tx = store
            .begin_immediate()
            .await
            .expect("the store can begin immediate");
        Store::append_audit_on(&mut tx, &refused(peer), at)
            .await
            .expect("the store can append audit on");
        if commit {
            tx.commit().await.expect("the transaction commits");
        }
    };
    append("a", 0, false).await;
    store
        .record_audit_at(&refused("b"), 0)
        .await
        .expect("the store can record audit at");
    append("c", now, true).await;
    append("d", now, false).await;
    store
        .record_audit_at(&refused("e"), now)
        .await
        .expect("the store can record audit at");
    let rows = "SELECT id,peer FROM audit_events ORDER BY id";
    let kept = sqlx::query_as::<_, (i64, String)>(rows)
        .fetch_all(&store.pool)
        .await
        .expect("the rows load");
    assert_eq!(kept, [(1, "b".into()), (2, "c".into()), (3, "e".into())]);
    store
        .prune_audit()
        .await
        .expect("the store can prune audit");
    let verified = store
        .verify_audit()
        .await
        .expect("the store can verify audit");
    assert_eq!((verified.checked, verified.broken_at), (2, None));
    assert_eq!(verified.anchor.expect("the store can anchor").id, 1);
}

/// Filtering by credential kind keeps only the records made with that kind.
#[tokio::test]
async fn audit_events_filter_by_credential_kind() {
    let (_temp, store) = Store::temporary().await;
    for (peer, kind) in [("a", Some("token")), ("b", Some("browser")), ("c", None)] {
        let mut event = refused(peer);
        event.origin.credential_kind = kind;
        store
            .record_audit(&event)
            .await
            .expect("the store can record audit");
    }
    let filter = piqueld_core::audit::AuditFilter {
        credential_kind: Some("token".into()),
        ..Default::default()
    };
    let page = store
        .audit_events(&filter, None, 10)
        .await
        .expect("the store can list audit events");
    let peers: Vec<_> = page
        .items
        .iter()
        .map(|event| event.peer.as_deref())
        .collect();
    assert_eq!(peers, [Some("a")]);
}
