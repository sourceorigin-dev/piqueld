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
        public_url: Some("https://piqueld.tail.ts.net".into()),
        mcp_hostname: Some(Hostname::parse("mcp.example.com").expect("hostname")),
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

#[test]
fn changes_name_each_address_that_changed() {
    let mcp = Addresses {
        public_url: None,
        mcp_hostname: Some(Hostname::parse("mcp.example.com").expect("hostname")),
    };
    assert_eq!(
        mcp.changes(&Addresses::default()).as_deref(),
        Some("The MCP hostname was set to mcp.example.com.")
    );
    assert_eq!(mcp.changes(&mcp), None);
    let both = Addresses {
        public_url: Some("https://piqueld.tail.ts.net".into()),
        mcp_hostname: None,
    };
    assert_eq!(
        both.changes(&mcp).as_deref(),
        Some(
            "The dashboard address was set to https://piqueld.tail.ts.net. The MCP hostname was removed."
        )
    );
}
