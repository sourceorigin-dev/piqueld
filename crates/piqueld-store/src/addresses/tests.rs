use super::*;
use crate::Actor;
use crate::testing::user;
use piqueld_core::access::Grants;

#[tokio::test]
async fn stored_addresses_rotate_setup_secret_and_reject_setup_after_init() {
    let (_dir, store) = Store::temporary().await;
    store
        .set_setup_secret("old-hash")
        .await
        .expect("set initial setup secret");
    assert_eq!(store.addresses().await.expect("read"), Addresses::default());

    let tailnet = Addresses {
        dashboard_hostname: None,
        public_url: Some("https://piqueld.tail.ts.net".into()),
        mcp_hostname: Some(Hostname::parse("mcp.example.com").expect("hostname")),
        webhook_hostname: Some(Hostname::parse("hooks.example.com").expect("hostname")),
    };
    let saved = store
        .set_addresses(Actor::Setup, &tailnet, Some("new-hash"))
        .await
        .expect("setup stores the addresses");
    assert!(saved);
    assert_eq!(store.addresses().await.expect("read"), tailnet);
    assert!(
        store
            .invitation("old-hash")
            .await
            .expect("old secret")
            .is_none()
    );
    assert!(
        store
            .invitation("new-hash")
            .await
            .expect("new secret")
            .is_some()
    );

    let cleared = store
        .set_addresses(Actor::Setup, &Addresses::default(), Some("reset-hash"))
        .await
        .expect("setup clears the addresses");
    assert!(cleared);
    assert_eq!(store.addresses().await.expect("read"), Addresses::default());
    assert!(
        store
            .invitation("reset-hash")
            .await
            .expect("reset secret")
            .is_some()
    );

    store.seed_auth_user(&user("alice"), &Grants::admin()).await;
    assert!(matches!(
        store
            .set_addresses(Actor::Setup, &tailnet, Some("late-hash"))
            .await,
        Err(StoreError::CredentialRevoked)
    ));
    let late = store
        .set_addresses(Actor::Daemon, &tailnet, Some("late-hash"))
        .await
        .expect("daemon rotation after init returns false");
    assert!(!late);
    assert_eq!(store.addresses().await.expect("read"), Addresses::default());
}

/// A dashboard move saves the new address with an enrollment link, allows
/// one pending move, confirms only with a passkey proof since `since`, and
/// rolls back to the prior address, by an account or once its deadline
/// passes, leaving the MCP hostname alone.
#[tokio::test]
async fn a_dashboard_move_confirms_with_a_new_proof_and_rolls_back_to_the_prior_address() {
    use crate::testing::{credential, proved};
    use crate::{Caller, NewInvitation, now_secs};
    use piqueld_core::auth::CredentialKind;

    let (_dir, store) = Store::temporary().await;
    store.seed_auth_user(&user("alice"), &Grants::admin()).await;
    store
        .insert_credential(
            "alice",
            &proved(credential("browser", CredentialKind::Browser)),
        )
        .await
        .expect("insert credential");
    let caller = Caller {
        credential_id: "browser",
        user_id: "alice",
    };
    let mcp = Hostname::parse("mcp.example.com").expect("hostname");
    let prior = Addresses {
        public_url: Some("https://piqueld.tail.ts.net".into()),
        mcp_hostname: Some(mcp.clone()),
        ..Addresses::default()
    };
    store
        .set_addresses(Actor::Daemon, &prior, None)
        .await
        .expect("prior addresses");
    let moved = Addresses {
        dashboard_hostname: Some(Hostname::parse("piqueld.example.com").expect("hostname")),
        public_url: None,
        ..prior.clone()
    };
    let enrollment = |id: &str| NewInvitation {
        id: id.into(),
        secret_hash: id.into(),
        expires_at: now_secs() + 60,
    };
    let stage = |enrollment, confirm_within| NewDashboardMove {
        addresses: &moved,
        prior_origin: "https://piqueld.tail.ts.net",
        origin: "https://piqueld.example.com",
        enrollment,
        confirm_within,
        rollback_within: 600,
    };

    let first = enrollment("first");
    store
        .stage_dashboard_move(caller, stage(&first, 60))
        .await
        .expect("stage");
    assert_eq!(store.addresses().await.expect("read"), moved);
    assert!(store.invitation("first").await.expect("read").is_some());
    let second = enrollment("second");
    assert!(matches!(
        store.stage_dashboard_move(caller, stage(&second, 60)).await,
        Err(StoreError::AlreadyExists)
    ));
    assert!(matches!(
        store.confirm_dashboard_move(caller, now_secs() + 10).await,
        Err(StoreError::Denied(_))
    ));
    let confirmed = store
        .confirm_dashboard_move(caller, 0)
        .await
        .expect("confirm");
    assert!(!confirmed.pending());
    assert_eq!(
        confirmed.prior_hostname().map(|h| h.to_string()).as_deref(),
        Some("piqueld.tail.ts.net")
    );

    store
        .roll_back_dashboard_move(Actor::Daemon)
        .await
        .expect("roll back");
    assert_eq!(store.addresses().await.expect("read"), prior);
    assert!(store.invitation("first").await.expect("read").is_none());
    assert!(store.dashboard_move().await.expect("read").is_none());

    store
        .stage_dashboard_move(caller, stage(&second, 0))
        .await
        .expect("stage again");
    let expired = store.expire_dashboard_move().await.expect("expire");
    assert_eq!(
        expired.map(|live| live.origin).as_deref(),
        Some("https://piqueld.example.com")
    );
    assert_eq!(store.addresses().await.expect("read"), prior);
    assert!(matches!(
        store.roll_back_dashboard_move(Actor::Daemon).await,
        Err(StoreError::NotFound)
    ));
}
