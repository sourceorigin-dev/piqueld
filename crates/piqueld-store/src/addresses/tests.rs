use super::*;
use crate::testing::{credential, user};
use crate::{Actor, NewInvitation, NewPasskey, PasskeyOwner, now_secs};
use piqueld_core::access::Grants;
use piqueld_core::auth::CredentialKind;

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

/// A dashboard that `alice`, an administrator, moved from its tailnet node
/// to `NEW`, with an enrollment link whose hash is `link`. `alice` and
/// `bob`, who holds no permission, each have a passkey.
async fn moved() -> (tempfile::TempDir, Store) {
    let (dir, store) = Store::temporary().await;
    let alice = store.admin_with_passkey("alice").await;
    let Actor::Account(bob) = store.seed_caller("bob", &Grants::default()).await else {
        panic!("seeded an account caller")
    };
    let passkey = NewPasskey {
        id: "bob-key",
        name: "bob-key",
        credential: "{}",
    };
    store
        .add_passkey(None, PasskeyOwner::Existing(bob, "bob"), passkey)
        .await
        .expect("bob adds a passkey");
    let before = Addresses {
        public_url: Some(OLD.into()),
        ..Addresses::default()
    };
    store
        .set_addresses(Actor::Daemon, &before, None)
        .await
        .expect("the tailnet address is stored");
    let after = Addresses {
        dashboard_hostname: Some(Hostname::parse("new.example.com").expect("hostname")),
        ..Addresses::default()
    };
    let link = NewInvitation {
        id: "link".into(),
        secret_hash: "link".into(),
        expires_at: now_secs() + 3600,
    };
    store
        .move_dashboard(alice, &after, NEW, &link)
        .await
        .expect("the dashboard moves");
    (dir, store)
}

/// The origin [`moved`] moves the dashboard from.
const OLD: &str = "https://piqueld.tail.ts.net";
/// The origin [`moved`] moves the dashboard to.
const NEW: &str = "https://new.example.com";

/// Reserves only [`NEW`]'s hostname, as a restart there does, and returns
/// [`OLD`]'s.
async fn restart(store: &Store) -> Hostname {
    let [old, new] = [OLD, NEW]
        .map(|origin| Hostname::parse(origin.trim_start_matches("https://")).expect("hostname"));
    store
        .reserve_installation_hostnames(&[new])
        .await
        .expect("piqueld restarts at the new address");
    old
}

#[tokio::test]
async fn only_an_administrators_passkey_at_the_new_address_finishes_a_move() {
    let (_dir, store) = moved().await;
    let old = restart(&store).await;
    let sign_in = async |session: &str, origin: &str, user: &str| {
        let stored = |stored: &str| Ok::<_, StoreError>(stored.to_owned());
        let session = credential(session, CredentialKind::Browser);
        let key = format!("{user}-key");
        store
            .sign_in_with_passkey(None, origin, &key, user, stored, &session)
            .await
            .expect("the sign-in is stored")
            .expect("the passkey is the account's");
        let pending = store.dashboard_move().await.expect("read").is_some();
        let reserved = store.reserved_hostnames().await.expect("read");
        assert_eq!(
            reserved.contains(&old),
            pending,
            "routes can't take the previous address while a rollback can restore it"
        );
        pending
    };
    assert!(sign_in("1", OLD, "alice").await, "the old address");
    assert!(sign_in("2", NEW, "bob").await, "no administrator");
    assert!(!sign_in("3", NEW, "alice").await);
    let rolled_back = store
        .roll_back_dashboard_move(Actor::Daemon, "too late")
        .await
        .expect("nothing to roll back");
    assert_eq!(rolled_back, None);
    assert_eq!(
        store.addresses().await.expect("read").origin().as_deref(),
        Some(NEW)
    );
}

#[tokio::test]
async fn rolling_back_a_move_restores_only_the_dashboard_and_revokes_its_link() {
    let (_dir, store) = moved().await;
    let old = restart(&store).await;
    let mcp = Hostname::parse("mcp.example.com").expect("hostname");
    let changed = Addresses {
        mcp_hostname: Some(mcp.clone()),
        ..store.addresses().await.expect("read")
    };
    store
        .set_addresses(Actor::Daemon, &changed, None)
        .await
        .expect("the MCP hostname is stored");
    let rolled_back = store
        .roll_back_dashboard_move(Actor::Daemon, "a test asked")
        .await
        .expect("the move rolls back")
        .expect("a move was pending");
    assert_eq!(rolled_back.destination, NEW);
    assert_eq!(
        store.addresses().await.expect("read"),
        Addresses {
            public_url: Some(OLD.into()),
            mcp_hostname: Some(mcp),
            ..Addresses::default()
        }
    );
    let reserved = store.reserved_hostnames().await.expect("read");
    assert!(
        reserved.contains(&old),
        "routes can't take it: {reserved:?}"
    );
    assert!(store.invitation("link").await.expect("read").is_none());
    assert_eq!(store.dashboard_move().await.expect("read"), None);
}
