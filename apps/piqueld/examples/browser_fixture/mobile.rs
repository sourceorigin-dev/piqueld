//! Test accounts for the mobile client. Only the approver's browser session
//! is seeded. The mobile device must collect its own login from the daemon.
use piqueld_core::{
    ApplicationId,
    access::{Preset, Scope},
    auth::{CredentialKind, User},
    manifest::parse_template_toml,
};
use piqueld_store::{Caller, NewCredential, NewPasskey, PasskeyOwner, Store, now_secs};

/// Seeds two applications with the same IDs on every installation and a
/// reader with access to only one. Reopening the store preserves all changes.
pub(super) async fn seed(store: &Store, name: &str) -> anyhow::Result<()> {
    for suffix in ["shared", "private"] {
        let template = parse_template_toml(&format!(
            "api_version='piqueld.dev/v1alpha1'\nkind='Application'\n[metadata]\nname='{name}-{suffix}'\n\
             [[spec.services]]\nname='web'\n[spec.services.source]\ntype='image'\nimage='nginx:stable'"
        ))?
        .normalize(ApplicationId::parse(format!("app-{suffix}"))?);
        store.save_application(&template, None, Some(0)).await?;
    }
    store.seed_admin("ada").await;
    store
        .seed_auth_user(
            &User {
                id: "ben".into(),
                username: "ben".into(),
                display_name: String::new(),
            },
            &Preset::ReadOnly.grants(&Scope::one(ApplicationId::parse("app-shared")?)),
        )
        .await;
    for (user, variable) in [("ada", "MOBILE_ADMIN_HASH"), ("ben", "MOBILE_READER_HASH")] {
        let now = now_secs();
        store
            .insert_credential(
                user,
                &NewCredential {
                    id: format!("browser-{user}"),
                    secret_hash: std::env::var(variable)?,
                    kind: CredentialKind::Browser,
                    name: "Fixture browser",
                    expires_at: Some(now + 3600),
                    grants: None,
                    authenticated_at: Some(now),
                },
            )
            .await?;
    }
    let admin = Caller {
        credential_id: "browser-ada",
        user_id: "ada",
    };
    let key = NewPasskey {
        id: "ada-key",
        name: "Fixture passkey",
        credential: "{}",
    };
    let owner = PasskeyOwner::Existing(admin, admin.user_id);
    anyhow::ensure!(
        store.add_passkey(None, owner, key).await?,
        "wrong passkey owner"
    );
    Ok(())
}
