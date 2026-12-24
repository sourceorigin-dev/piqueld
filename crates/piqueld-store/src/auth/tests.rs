use super::*;
use crate::testing::{ORIGIN, credential, proved, user};
use piqueld_core::wait;
use std::time::Duration;

/// Opens a store whose admin `alice` holds the browser session
/// `credential`, with secret hash `hash`.
async fn browser_session() -> (tempfile::TempDir, Store) {
    let (dir, store) = Store::temporary().await;
    store.seed_auth_user(&user("alice"), &Grants::admin()).await;
    let credential = NewCredential {
        secret_hash: "hash".into(),
        name: "Browser",
        expires_at: Some(now_secs() + SESSION_IDLE_SECS),
        ..credential("credential", CredentialKind::Browser)
    };
    store
        .insert_credential("alice", &credential)
        .await
        .expect("insert credential succeeds");
    (dir, store)
}

/// Authentication reads never wait for writers; refreshes queue behind
/// them without holding a pool connection, and a revocation that lands
/// first wins.
#[tokio::test]
async fn credential_reads_skip_the_writer_queue_and_refreshes_respect_revocation() {
    let (_dir, store) = browser_session().await;

    let tx = store
        .begin_immediate()
        .await
        .expect("begin immediate succeeds");
    tokio::time::timeout(Duration::from_secs(1), store.credential_owner("hash"))
        .await
        .expect("the call finishes in time")
        .expect("the value is present")
        .expect("the value is present");
    let refresh = store.touch_credential("credential");
    tokio::pin!(refresh);
    tokio::time::timeout(Duration::from_millis(100), &mut refresh)
        .await
        .expect_err("`tokio::time::timeout` should be rejected");
    let writer = tx.rollback().await.expect("rollback succeeds");
    let mut connections = Vec::new();
    for _ in 0..8 {
        connections.push(
            tokio::time::timeout(Duration::from_secs(1), store.pool.acquire())
                .await
                .expect("the call finishes in time")
                .expect("the value is present"),
        );
    }
    sqlx::query!("DELETE FROM auth_credentials")
        .execute(&mut *connections[0])
        .await
        .expect("execute succeeds");
    drop(connections);
    drop(writer);
    assert!(!refresh.await.expect("the refresh task completes"));
    assert!(
        store
            .credential_owner("hash")
            .await
            .expect("credential owner succeeds")
            .is_none()
    );
}

/// A refresh judges idle expiry when it gets the writer lock, so a session
/// that expires while the refresh waits is not revived.
#[tokio::test]
async fn refreshes_waiting_for_writers_respect_idle_expiry() {
    let (_dir, store) = browser_session().await;
    store.age_auth_credentials(SESSION_IDLE_SECS - 1).await;
    let tx = store
        .begin_immediate()
        .await
        .expect("begin immediate succeeds");
    let refresh = tokio::spawn({
        let store = store.clone();
        async move { store.touch_credential("credential").await }
    });
    store.writer_waiting().await;
    // wall-clock: refreshes judge expiry by the system clock, which paused
    wait::pause(Duration::from_secs(1)).await;
    drop(tx.rollback().await.expect("rollback succeeds"));
    assert!(
        !refresh
            .await
            .expect("the refresh task completes")
            .expect("the value is present")
    );
}

/// A credential is fresh for two minutes after a passkey proved its
/// holder present, inclusive; a missing or future time is stale, and an
/// API token never is fresh.
#[test]
fn freshness_needs_a_recent_passkey_proof() {
    let now = 1_000_000;
    let stale = Err(Denied::Reauthenticate(Reauthenticate::Stale));
    let oldest = now - Reauthenticate::WINDOW_SECS;
    for (authenticated_at, expected) in [
        (Some(now), Ok(now)),
        (Some(oldest), Ok(oldest)),
        (Some(now - Reauthenticate::WINDOW_SECS - 1), stale),
        (Some(now + 1), stale),
        (None, stale),
    ] {
        for kind in [CredentialKind::Browser, CredentialKind::Cli] {
            let proof = Proof {
                kind,
                authenticated_at,
            };
            assert_eq!(proof.require_fresh(now), expected, "{proof:?}");
        }
    }
    let token = Proof {
        kind: CredentialKind::Token,
        authenticated_at: Some(now),
    };
    assert_eq!(
        token.require_fresh(now),
        Err(Denied::Reauthenticate(Reauthenticate::Token))
    );
}

/// The store reads a credential's stored proof time both when
/// authenticating and inside writes, ordinary use never extends it, and
/// the host operator is exempt from freshness.
#[tokio::test]
async fn writes_check_the_stored_proof_and_exempt_the_host_operator() {
    let (_dir, store) = browser_session().await;
    let proved = now_secs();
    for (id, kind, authenticated_at) in [
        ("fresh", CredentialKind::Browser, Some(proved)),
        ("token", CredentialKind::Token, Some(proved)),
    ] {
        let credential = NewCredential {
            authenticated_at,
            ..credential(id, kind)
        };
        store
            .insert_credential("alice", &credential)
            .await
            .expect("insert credential succeeds");
    }
    let owner = store
        .credential_owner("fresh")
        .await
        .expect("credential owner returns a value")
        .expect("the value is present");
    assert_eq!(owner.proof.authenticated_at, Some(proved));
    store.age_auth_credentials(3600).await;
    assert!(
        store
            .touch_credential("fresh")
            .await
            .expect("touch credential succeeds")
    );
    let owner = store
        .credential_owner("fresh")
        .await
        .expect("credential owner returns a value")
        .expect("the value is present");
    assert_eq!(owner.proof.authenticated_at, Some(proved));

    let account = |credential_id| {
        Actor::Account(Caller {
            credential_id,
            user_id: "alice",
        })
    };
    let mut db = store.connection().await.expect("connection succeeds");
    account("fresh")
        .require_fresh(&mut db)
        .await
        .expect("require fresh succeeds");
    for (id, reason) in [
        ("credential", Reauthenticate::Stale),
        ("token", Reauthenticate::Token),
    ] {
        assert!(matches!(
            account(id).require_fresh(&mut db).await,
            Err(StoreError::Denied(Denied::Reauthenticate(refused))) if refused == reason
        ));
    }
    let operator = HostOperator { uid: 0 };
    let socket = Actor::Operator {
        operator,
        session: None,
    };
    socket
        .require_fresh(&mut db)
        .await
        .expect("require fresh succeeds");
    drop(db);
    let expires_at = now_secs() + 3600;
    store
        .create_operator_link(None, "operator", "link", expires_at, operator)
        .await
        .expect("create operator link succeeds");
    let (session, _) = store
        .redeem_operator_link(None, "link", "session", expires_at)
        .await
        .expect("redeem operator link returns a value")
        .expect("the value is present");
    let browser = Actor::Operator {
        operator,
        session: Some(&session),
    };
    let mut db = store.connection().await.expect("connection succeeds");
    browser
        .require_fresh(&mut db)
        .await
        .expect("require fresh succeeds");
}

/// Pruning deletes expired credentials, idle browser sessions, and
/// expired invitations, and keeps what can still be used.
#[tokio::test]
async fn pruning_deletes_unusable_auth_state() {
    let (_dir, store) = Store::temporary().await;
    store.seed_auth_user(&user("alice"), &Grants::admin()).await;
    let now = now_secs();
    for (id, kind, expires_at) in [
        ("expired", CredentialKind::Token, Some(now)),
        ("idle", CredentialKind::Browser, Some(now + 3600)),
        ("live", CredentialKind::Token, None),
    ] {
        let credential = NewCredential {
            expires_at,
            ..credential(id, kind)
        };
        store
            .insert_credential("alice", &credential)
            .await
            .expect("insert credential succeeds");
    }
    store.age_auth_credentials(SESSION_IDLE_SECS).await;
    for (id, expires_at) in [("old", now), ("open", now + 3600)] {
        sqlx::query!(
            "INSERT INTO auth_invitations(id,issuer_id,secret_hash,expires_at) VALUES(?1,'alice',?1,?2)",
            id,
            expires_at
        )
        .execute(&store.pool)
        .await
        .expect("execute succeeds");
    }

    store.prune_auth().await.expect("prune auth succeeds");
    let credentials = sqlx::query_scalar!(r#"SELECT id AS "id!" FROM auth_credentials"#)
        .fetch_all(&store.pool)
        .await
        .expect("fetch all succeeds");
    assert_eq!(credentials, ["live"]);
    let invitations = sqlx::query_scalar!(r#"SELECT id AS "id!" FROM auth_invitations"#)
        .fetch_all(&store.pool)
        .await
        .expect("fetch all succeeds");
    assert_eq!(invitations, ["open"]);
}

/// A CLI login keeps the latest of its confirmations' proofs, whichever
/// confirmation finishes last.
#[tokio::test]
async fn confirming_a_login_keeps_its_latest_proof() {
    let (_dir, store) = Store::temporary().await;
    let Actor::Account(alice) = store.seed_caller("alice", &Grants::admin()).await else {
        panic!("seeded an account caller")
    };
    let laptop = credential("laptop", CredentialKind::Cli);
    let inserted = store.insert_credential("alice", &laptop).await;
    inserted.expect("the store keeps the login");
    let now = now_secs();
    let route = "POST /api/v1/auth/device/poll";
    for (proved, recorded) in [(now - 10, true), (now - 50, false), (now - 10, false)] {
        let request = crate::testing::audit_request(route);
        let author = Author {
            actor: alice,
            request: Some(&request),
        };
        let confirmed = store.confirm_login(author, "laptop", proved).await;
        assert!(confirmed.expect("alice may confirm her own login"));
        assert_eq!(request.recorded.get(), recorded);
    }
    assert_eq!(store.audit_actions().await.len(), 1);
    let owner = store.credential_owner("laptop").await;
    let owner = owner.expect("credentials are readable");
    let owner = owner.expect("the login is live");
    assert_eq!(owner.proof.authenticated_at, Some(now - 10));
}

/// A caller that may not change other accounts gets the same refusal for
/// another account's credential, passkey or invitation as for an unknown ID,
/// so it can't tell which IDs exist.
#[tokio::test]
async fn refusals_do_not_reveal_whether_an_id_exists() {
    let (_dir, store) = Store::temporary().await;
    let alice = store.admin_with_passkey("alice").await;
    let invitation = NewInvitation {
        id: "invitation".into(),
        secret_hash: "invitation".into(),
        expires_at: 42,
    };
    let grants = Grants::default();
    let invited = store.create_invitation(alice, &invitation, &grants);
    invited.await.expect("alice invites an account");
    let bob = store.seed_caller("bob", &Grants::default()).await;
    let refused = Denied::Missing(Permission::Global(GlobalPermission::AccountsManage));
    for id in ["alice", "alice-key", "invitation", "unknown"] {
        let answers = [
            store.revoke_credential(bob, id, Cascade::No).await,
            store.remove_passkey(bob, id, Cascade::No).await,
            store.rename_passkey(bob, id, "renamed").await,
            store.revoke_invitation(bob, id).await,
        ];
        for answer in answers {
            assert!(
                matches!(&answer, Err(StoreError::Denied(denied)) if *denied == refused),
                "bob is refused {id:?} without learning whether it exists: {answer:?}"
            );
        }
    }
}

/// Revoking your own credential once it is gone, such as when two tabs
/// sign out at once, is `NotFound`, which logging out counts as signed out.
#[tokio::test]
async fn revoking_your_own_credential_twice_is_not_found() {
    let (_dir, store) = Store::temporary().await;
    let bob = store.seed_caller("bob", &Grants::default()).await;
    let first = store.revoke_credential(bob, "bob", Cascade::No).await;
    first.expect("bob signs out");
    let second = store.revoke_credential(bob, "bob", Cascade::No).await;
    assert!(
        matches!(second, Err(StoreError::NotFound)),
        "bob's second sign-out finds nothing to revoke: {second:?}"
    );
}

/// Account changes record their safe resulting values in their own
/// transaction, never a secret or its hash. One that changes nothing records
/// nothing, and a record that can't be written rolls its change back.
#[tokio::test]
async fn account_changes_record_what_they_changed() {
    let (_dir, store) = Store::temporary().await;
    let alice = store.admin_with_passkey("alice").await;
    for account in ["bob", "carol"] {
        store
            .seed_auth_user(&user(account), &Grants::default())
            .await;
    }
    let second = proved(credential("second", CredentialKind::Cli));
    store
        .insert_credential("alice", &second)
        .await
        .expect("alice signs in again");
    let route = "POST /api/v1/auth/manage";
    let request = crate::testing::audit_request(route);
    let (by, issuing) = (
        Author {
            actor: Actor::Account(alice),
            request: Some(&request),
        },
        Author {
            actor: alice,
            request: Some(&request),
        },
    );
    let mut readers = Grants::default();
    let read = Permission::App(piqueld_core::access::AppPermission::Read);
    readers
        .grant(read, &piqueld_core::access::Scope::All)
        .expect("apps:read is a valid grant");
    store.refuse_audit(true).await;
    let refused = store.set_user_grants(by, "bob", &readers).await;
    store.refuse_audit(false).await;
    assert!(refused.is_err());
    let mut db = store.pool.acquire().await.expect("a connection is free");
    let kept = Holder::User("bob").grants(&mut db).await;
    assert_eq!(kept.expect("bob's grants are read"), Grants::default());
    drop(db);
    for _ in 0..2 {
        let profile = store.update_user(by, "bob", "robert", "Robert").await;
        profile.expect("the profile is updated");
        let grants = store.set_user_grants(by, "bob", &readers).await;
        grants.expect("the grants are replaced");
    }
    let token = NewCredential {
        grants: Some(&readers),
        ..credential("token", CredentialKind::Token)
    };
    let through_second = Caller {
        credential_id: "second",
        user_id: "alice",
    };
    let created = store.create_token(through_second, &token, None, None).await;
    created.expect("the token is created");
    let invitation = NewInvitation {
        id: "invitation".into(),
        secret_hash: "invitation-hash".into(),
        expires_at: 42,
    };
    let invited = store.create_invitation(issuing, &invitation, &readers);
    invited.await.expect("the invitation is created");
    let revoked = store.revoke_credential(by, "second", Cascade::Yes).await;
    revoked.expect("the login is revoked");
    let nothing = store.revoke_credentials(by, "bob", Cascade::Yes).await;
    nothing.expect("bob has nothing to revoke");
    for (account, cascade) in [("bob", Cascade::Yes), ("carol", Cascade::No)] {
        let link = NewInvitation {
            id: format!("{account}-link"),
            secret_hash: format!("{account}-link"),
            expires_at: 42,
        };
        let enrolled = store.create_enrollment(alice, &link, account).await;
        enrolled.expect("alice issues an enrollment link");
        let deleted = store.delete_user(by, account, cascade).await;
        deleted.expect("the account is deleted");
    }
    let actions = store.audit_actions().await;
    assert_eq!(
        actions,
        [
            format!("{route} account \"bob\" username \"robert\" display name \"Robert\""),
            format!("{route} account \"bob\" grants (apps:read)"),
            format!(
                "{route} invitation \"invitation\" grants (apps:read) expires \
                1970-01-01T00:00:42.000Z"
            ),
            format!(
                "{route} credential \"second\" of account \"alice\" revoked cascading: \
                2 credentials, 0 invitations and 0 passkeys"
            ),
            format!(
                "{route} account \"bob\" \"robert\" deleted cascading: \
                0 credentials, 1 invitation and 0 passkeys"
            ),
            format!(
                "{route} account \"carol\" \"carol\" deleted alone: \
                0 credentials, 1 invitation and 0 passkeys"
            ),
        ]
    );
    assert!(!actions.iter().any(|action| action.contains("hash")));
}

/// Sign-ins and the sessions they open record themselves under who signed
/// in, without the request's credential, and never a secret: a passkey
/// sign-in, a CLI login an approval issues or confirms, and a host operator
/// sign-in. A step-up keeps its request's caller. A sign-in whose record
/// can't be written opens no session.
#[tokio::test]
async fn sign_ins_record_who_they_signed_in() {
    let (_dir, store) = Store::temporary().await;
    let alice = store.admin_with_passkey("alice").await;
    let route = "POST /api/v1/auth/login/finish";
    let mut request = crate::testing::audit_request(route);
    request.origin.username = Some("alice".into());
    request.origin.credential_id = Some("alice".into());
    let stored = |stored: &str| Ok::<_, StoreError>(stored.to_owned());
    let browser = proved(credential("browser", CredentialKind::Browser));
    let sign_in = || {
        store.sign_in_with_passkey(
            Some(&request),
            ORIGIN,
            "alice-key",
            "alice",
            stored,
            &browser,
        )
    };
    store.refuse_audit(true).await;
    sign_in().await.expect_err("`sign_in` should be rejected");
    store.refuse_audit(false).await;
    let opened = store.credential_owner("browser").await;
    assert!(opened.expect("credentials are read").is_none());
    let signed_in = sign_in().await.expect("alice signs in");
    signed_in.expect("the passkey is alice's");
    let by = Author {
        actor: alice,
        request: Some(&request),
    };
    let confirmed = store.confirm_with_passkey(by, ORIGIN, "alice-key", stored, now_secs());
    assert!(confirmed.await.expect("the step-up is stored"));
    let cli = NewCredential {
        authenticated_at: Some(now_secs() - 60),
        ..credential("cli", CredentialKind::Cli)
    };
    let issued = store.issue_for_credential_owner(by, &cli).await;
    issued
        .expect("the login is issued")
        .expect("alice is signed in");
    let login = store.confirm_login(by, "cli", now_secs()).await;
    assert!(login.expect("the login is confirmed"));
    let operator = HostOperator { uid: 1000 };
    let expires_at = now_secs() + 3600;
    let link = store.create_operator_link(None, "operator", "link", expires_at, operator);
    link.await.expect("the link is issued");
    let redeemed = store.redeem_operator_link(Some(&request), "link", "session", expires_at);
    redeemed
        .await
        .expect("the link is read")
        .expect("the link is live");
    let rows = "SELECT action,username,credential_id,operator_uid FROM audit_events ORDER BY id";
    let rows = sqlx::query_as::<_, (String, Option<String>, Option<String>, Option<i64>)>(rows)
        .fetch_all(&store.pool)
        .await
        .expect("the trail is read");
    let alice = |action: String| (action, Some("alice".into()), None, None);
    assert_eq!(
        rows,
        [
            alice(format!(
                "{route} browser \"browser\" \"browser\" grants of its account expires never \
                tailnet none with passkey \"alice-key\""
            )),
            (
                format!("{route} credential \"alice\" confirmed with passkey \"alice-key\""),
                Some("alice".into()),
                Some("alice".into()),
                None,
            ),
            alice(format!(
                "{route} cli \"cli\" \"cli\" grants of its account expires never tailnet none \
                approved by \"alice\""
            )),
            alice(format!(
                "{route} cli \"cli\" confirmed, approved by \"alice\""
            )),
            (
                format!("{route} host operator session \"operator\" signed in"),
                None,
                None,
                Some(1000),
            ),
        ]
    );
}

/// Registering a passkey records what it redeemed or added, under the
/// account it signed in. A setup whose record can't be written leaves setup
/// open.
#[tokio::test]
async fn registrations_record_what_they_did() {
    let (_dir, store) = Store::temporary().await;
    let route = "POST /api/v1/auth/register/finish";
    let request = crate::testing::audit_request(route);
    let passkey = |id| NewPasskey {
        id,
        name: id,
        credential: "{}",
    };
    let redeem = |user, hash, session| PasskeyOwner::Redeem {
        user,
        invitation_hash: hash,
        session: credential(session, CredentialKind::Browser),
    };
    store
        .set_setup_secret("setup")
        .await
        .expect("setup is open");
    let (alice, bob) = (user("alice"), user("bob"));
    store.refuse_audit(true).await;
    let setup = || {
        store.add_passkey(
            Some(&request),
            redeem(&alice, "setup", "a"),
            passkey("a-key"),
        )
    };
    setup().await.expect_err("`setup` should be rejected");
    store.refuse_audit(false).await;
    assert!(!store.auth_initialized().await.expect("setup state is read"));
    assert!(setup().await.expect("alice sets up"));
    let cli = proved(credential("alice-cli", CredentialKind::Cli));
    store
        .insert_credential("alice", &cli)
        .await
        .expect("alice signs in");
    let caller = Caller {
        credential_id: "alice-cli",
        user_id: "alice",
    };
    let invitation = NewInvitation {
        id: "invite".into(),
        secret_hash: "invite".into(),
        expires_at: now_secs() + 3600,
    };
    let none = Grants::default();
    let invited = store.create_invitation(caller, &invitation, &none);
    invited.await.expect("alice invites bob");
    let redeemed = store.add_passkey(
        Some(&request),
        redeem(&bob, "invite", "b"),
        passkey("b-key"),
    );
    assert!(redeemed.await.expect("bob redeems the invitation"));
    let own = PasskeyOwner::Existing(caller, "alice");
    let added = store.add_passkey(Some(&request), own, passkey("a-second"));
    assert!(added.await.expect("alice adds a passkey"));
    let rows = "SELECT action,username FROM audit_events ORDER BY id";
    let rows = sqlx::query_as::<_, (String, Option<String>)>(rows)
        .fetch_all(&store.pool)
        .await
        .expect("the trail is read");
    let session =
        |id| format!("browser \"{id}\" \"{id}\" grants of its account expires never tailnet none");
    let (as_alice, as_bob) = (Some("alice".to_owned()), Some("bob".to_owned()));
    assert_eq!(
        rows,
        [
            (
                format!(
                    "{route} account \"alice\" \"alice\" created by first-account setup with \
                    grants (admin) with passkey \"a-key\" \"a-key\"; {}",
                    session("a")
                ),
                as_alice,
            ),
            (
                format!(
                    "{route} account \"bob\" \"bob\" created by invitation \"invite\" with grants \
                    (none) with passkey \"b-key\" \"b-key\"; {}",
                    session("b")
                ),
                as_bob,
            ),
            (
                format!("{route} passkey \"a-second\" \"a-second\" added to account \"alice\""),
                None,
            ),
        ]
    );
}

/// Redeeming an enrollment link records its account under the name it has
/// when redeemed, not the one the passkey ceremony started with.
#[tokio::test]
async fn enrollments_record_their_account_as_named_when_redeemed() {
    let (_dir, store) = Store::temporary().await;
    let alice = store.admin_with_passkey("alice").await;
    store.seed_auth_user(&user("bob"), &Grants::default()).await;
    let link = NewInvitation {
        id: "enroll".into(),
        secret_hash: "enroll".into(),
        expires_at: now_secs() + 3600,
    };
    let enrolled = store.create_enrollment(alice, &link, "bob").await;
    enrolled.expect("alice issues an enrollment link");
    let route = "POST /api/v1/auth/register/finish";
    let request = crate::testing::audit_request(route);
    let started = User {
        username: "robert".into(),
        ..user("bob")
    };
    let owner = PasskeyOwner::Redeem {
        user: &started,
        invitation_hash: "enroll",
        session: credential("b", CredentialKind::Browser),
    };
    let passkey = NewPasskey {
        id: "b-key",
        name: "b-key",
        credential: "{}",
    };
    let redeemed = store.add_passkey(Some(&request), owner, passkey).await;
    assert!(redeemed.expect("bob redeems the link"));
    let actions = store.audit_actions().await;
    let [action] = actions.as_slice() else {
        panic!("one record expected: {actions:?}");
    };
    let enrolled = format!("{route} account \"bob\" \"bob\" enrolled by \"enroll\" with ");
    assert!(action.starts_with(&enrolled), "{action}");
}

/// Issuing a recovery or host operator sign-in link records the link and
/// its expiry, never its secret.
#[tokio::test]
async fn issuing_links_records_them_without_their_secret() {
    let (_dir, store) = Store::temporary().await;
    let route = "POST /api/v1/auth/recovery";
    let request = crate::testing::audit_request(route);
    let (operator, expires) = (HostOperator { uid: 0 }, "1970-01-01T00:00:42.000Z");
    let recovery = store.create_recovery(Some(&request), "recovery", 42, operator);
    recovery.await.expect("the recovery link is issued");
    let link = store.create_operator_link(Some(&request), "operator", "link", 42, operator);
    link.await.expect("the sign-in link is issued");
    assert_eq!(
        store.audit_actions().await,
        [
            format!("{route} admin recovery link issued, expires {expires}"),
            format!("{route} host operator sign-in link \"operator\" issued, expires {expires}"),
        ]
    );
}

/// A security event raised by a system actor is attributed to it, not to the
/// daemon.
#[tokio::test]
async fn security_events_record_their_system_actor() {
    let (_temp, store) = Store::temporary().await;
    let system = piqueld_core::sync::SystemActor::SyncPoll;
    let mut db = store
        .pool
        .acquire()
        .await
        .expect("a connection is acquired");
    let by = Actor::System(system).attribution();
    Store::security_event_on(&mut db, SecurityEvent::AdminGranted, None, "granted", by)
        .await
        .expect("the store can security event on");
    let id = sqlx::query_scalar("SELECT last_insert_rowid()")
        .fetch_one(&mut *db)
        .await
        .expect("the row is present");
    let event = store.event(id).await.expect("the store can event");
    let actor = piqueld_core::event::EventActor::System { actor: system };
    assert_eq!(event.actor, Some(actor));
}

/// Rebuilding the credentials table for agents keeps every credential with
/// its grants and the addresses it was used from.
#[tokio::test]
async fn agent_migration_keeps_credentials_grants_and_addresses() {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let pool = Store::migrated(&temp.path().join("db"), 14).await;
    sqlx::raw_sql(
        "INSERT INTO auth_users(id,username,display_name,created_at) VALUES('alice','alice','',1);
        INSERT INTO auth_grants(user_id,permission) VALUES('alice','admin');
        INSERT INTO auth_credentials(id,user_id,secret_hash,kind,name,scoped,created_at,last_used_at) VALUES('ci','alice','hash','token','ci',1,1,1);
        INSERT INTO auth_grants(credential_id,permission) VALUES('ci','system:read');
        INSERT INTO auth_credential_addresses(credential_id,address,first_seen_ms) VALUES('ci','100.64.0.1',1);",
    )
    .execute(&pool)
    .await
    .expect("execute succeeds");
    pool.close().await;
    let store = Store::open_unsynced(temp.path().join("db"))
        .await
        .expect("open unsynced succeeds");
    let owner = store
        .credential_owner("hash")
        .await
        .expect("credential owner succeeds")
        .expect("the token survives");
    let mut system_read = Grants::default();
    system_read
        .grant(
            "system:read".parse().expect("the input parses"),
            &piqueld_core::access::Scope::All,
        )
        .expect("the grant is valid");
    assert_eq!(owner.grants, system_read);
    let addresses: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM auth_credential_addresses WHERE credential_id='ci'",
    )
    .fetch_one(&store.pool)
    .await
    .expect("fetch one succeeds");
    assert_eq!(addresses, 1);
}

/// A redeemed authorization code stays spent for its agent's lifetime (surviving
/// pruning past the 60-second code window) so a late replay still revokes the
/// agent and all issued tokens.
#[tokio::test]
async fn spent_authorization_code_survives_code_window_and_revokes_on_late_replay() {
    let (_dir, store) = Store::temporary().await;
    store.seed_auth_user(&user("alice"), &Grants::admin()).await;
    let now = now_secs();
    let agent_expires_at = now + 86_400;
    let code_expires_at = now + 60;
    let resource = "https://mcp.example.com/api/v1/mcp";
    let grants = Grants::default();
    let agent = NewCredential {
        secret_hash: "agent-secret-hash".into(),
        name: "claude",
        grants: Some(&grants),
        expires_at: Some(agent_expires_at),
        ..credential("agent-1", CredentialKind::Agent)
    };
    store
        .insert_credential("alice", &agent)
        .await
        .expect("agent credential inserted");
    let code = NewAuthorizationCode {
        code_hash: "code-hash",
        client_id: "https://claude.ai/oauth/client.json",
        redirect_uri: "https://claude.ai/api/mcp/auth_callback",
        code_challenge: "challenge",
        resource,
        expires_at: code_expires_at,
    };
    let mut conn = store.pool.acquire().await.expect("connection acquired");
    code.insert(&mut conn, "agent-1")
        .await
        .expect("authorization code inserted");
    drop(conn);

    let tokens = NewTokens {
        access_hash: "access-hash-1",
        access_expires_at: now + 3600,
        refresh_hash: "refresh-hash-1",
    };
    let redeemed = store
        .redeem_authorization_code("code-hash", resource, |_| true, &tokens)
        .await
        .expect("redeem succeeds");
    assert!(redeemed);

    let mut conn = store.pool.acquire().await.expect("connection acquired");
    Store::prune_oauth_on(&mut conn, code_expires_at + 120)
        .await
        .expect("pruning past code expiry succeeds");
    drop(conn);

    assert!(
        store
            .credential_owner("access-hash-1")
            .await
            .expect("lookup succeeds")
            .is_some(),
        "access token remains valid before replay"
    );

    let replay_tokens = NewTokens {
        access_hash: "access-hash-2",
        access_expires_at: now + 3600,
        refresh_hash: "refresh-hash-2",
    };
    let replayed = store
        .redeem_authorization_code("code-hash", resource, |_| true, &replay_tokens)
        .await
        .expect("replay call completes");
    assert!(!replayed);

    assert!(
        store
            .credential_owner("access-hash-1")
            .await
            .expect("lookup succeeds")
            .is_none(),
        "late replay revokes agent and its access token"
    );
}
