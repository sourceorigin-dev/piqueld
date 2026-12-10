//! The GitHub App: what GitHub says about it, and its private key and webhook
//! secret, encrypted with the secret master key.
use crate::secrets::SecretOwner;
use crate::{Author, SecurityEvent, Store, StoreError, now_ms};
use piqueld_core::access::{GlobalPermission, Permission};
use piqueld_core::github::{GithubApp, GithubLogin};
use zeroize::Zeroizing;

/// Connecting and disconnecting the GitHub App needs `settings:manage`.
const MANAGE: Permission = Permission::Global(GlobalPermission::SettingsManage);

/// A GitHub App GitHub has just created, with its credentials.
pub struct NewGithubApp {
    /// GitHub's ID of the app.
    pub id: i64,
    /// The app's name in its URLs.
    pub slug: String,
    /// The app's display name.
    pub name: String,
    /// The account or organization owning it.
    pub owner: GithubLogin,
    /// Whether `owner` is an organization.
    pub organization: bool,
    /// The PEM private key the app signs its requests to GitHub with.
    pub private_key: Zeroizing<String>,
    /// The secret GitHub signs its webhook deliveries with; absent when it
    /// sends none.
    pub webhook_secret: Option<Zeroizing<String>>,
}

impl Store {
    /// The connected GitHub App, if one is.
    ///
    /// # Errors
    /// Returns a storage or decoding error.
    pub async fn github_app(&self) -> Result<Option<GithubApp>, StoreError> {
        let Some(row) = sqlx::query!(
            r#"SELECT app_id,slug,name,owner,organization AS "organization: bool",webhook_nonce IS NOT NULL AS "webhook!: bool",connected_at_ms FROM github_app"#
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        Ok(Some(GithubApp {
            id: row.app_id,
            slug: row.slug,
            name: row.name,
            owner: GithubLogin::parse(row.owner).map_err(StoreError::corrupt)?,
            organization: row.organization,
            webhook: row.webhook,
            connected_at_ms: row.connected_at_ms,
        }))
    }

    /// Connects `app`, encrypting its credentials, and records a
    /// `github_app_changed` security event. The author's actor needs
    /// `settings:manage`, checked in the same transaction, which also
    /// records the request's change, never a credential.
    ///
    /// # Errors
    /// [`StoreError::GithubAppConnected`] while another app is connected, or
    /// refusal, secret storage or database errors.
    pub async fn connect_github_app(
        &self,
        author: impl Into<Author<'_>>,
        app: NewGithubApp,
    ) -> Result<GithubApp, StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        if sqlx::query_scalar!(r#"SELECT 1 AS "found!: i64" FROM github_app"#)
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .is_some()
        {
            return Err(StoreError::GithubAppConnected);
        }
        let cipher = self.verified_secret_cipher(&mut tx).await?;
        let key = cipher
            .encrypt(
                SecretOwner::GithubApp,
                "private_key",
                1,
                app.private_key.as_bytes(),
            )
            .map_err(StoreError::secret)?;
        let webhook = app
            .webhook_secret
            .as_ref()
            .map(|secret| {
                cipher.encrypt(
                    SecretOwner::GithubApp,
                    "webhook_secret",
                    1,
                    secret.as_bytes(),
                )
            })
            .transpose()
            .map_err(StoreError::secret)?;
        let (webhook_nonce, webhook_ciphertext) = webhook
            .map(|envelope| (envelope.nonce, envelope.ciphertext))
            .unzip();
        let (owner, now) = (app.owner.as_str(), now_ms());
        sqlx::query!(
            "INSERT INTO github_app(singleton,app_id,slug,name,owner,organization,key_nonce,key_ciphertext,webhook_nonce,webhook_ciphertext,connected_at_ms) VALUES(1,?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            app.id,
            app.slug,
            app.name,
            owner,
            app.organization,
            key.nonce,
            key.ciphertext,
            webhook_nonce,
            webhook_ciphertext,
            now,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let message = format!("GitHub App {} of {owner} was connected", app.slug);
        Self::security_event_on(
            &mut tx,
            SecurityEvent::GithubAppChanged,
            None,
            &message,
            actor.attribution(),
        )
        .await?;
        let change = format!("GitHub App {} ({}) of {owner} connected", app.slug, app.id);
        author
            .commit_recorded(tx, Some(&change), (None, None))
            .await?;
        Ok(GithubApp {
            id: app.id,
            slug: app.slug,
            name: app.name,
            owner: app.owner,
            organization: app.organization,
            webhook: app.webhook_secret.is_some(),
            connected_at_ms: now,
        })
    }

    /// Disconnects the GitHub App, deleting its credentials, and records a
    /// `github_app_changed` security event. The app stays on GitHub. The
    /// author's actor needs `settings:manage`, checked in the same
    /// transaction, which also records the request's change.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when no app is connected, or refusal or
    /// database errors.
    pub async fn disconnect_github_app(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let row = sqlx::query!("DELETE FROM github_app RETURNING app_id,slug,owner")
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .ok_or(StoreError::NotFound)?;
        let message = format!("GitHub App {} of {} was disconnected", row.slug, row.owner);
        Self::security_event_on(
            &mut tx,
            SecurityEvent::GithubAppChanged,
            None,
            &message,
            actor.attribution(),
        )
        .await?;
        let change = format!(
            "GitHub App {} ({}) of {} disconnected",
            row.slug, row.app_id, row.owner
        );
        author
            .commit_recorded(tx, Some(&change), (None, None))
            .await?;
        Ok(())
    }
}
