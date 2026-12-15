//! The GitHub App: what GitHub says about it, and its private key and webhook
//! secret, encrypted with the secret master key.
use crate::secrets::{Envelope, SecretOwner};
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

/// The connected GitHub App's private key, which it signs its requests to
/// GitHub with.
pub struct GithubAppKey {
    /// GitHub's ID of the app.
    pub id: i64,
    /// The PEM private key.
    pub private_key: Zeroizing<Vec<u8>>,
}

impl Store {
    /// The connected GitHub App's private key, decrypted, if one is
    /// connected.
    ///
    /// # Errors
    /// Returns secret storage or database errors.
    pub async fn github_app_key(&self) -> Result<Option<GithubAppKey>, StoreError> {
        let Some(row) = sqlx::query!("SELECT app_id,key_nonce,key_ciphertext FROM github_app")
            .fetch_optional(&self.pool)
            .await
            .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        let envelope = Envelope {
            nonce: row.key_nonce,
            ciphertext: row.key_ciphertext,
        };
        Ok(Some(GithubAppKey {
            id: row.app_id,
            private_key: self.decrypt(SecretOwner::GithubApp, "private_key", 1, &envelope)?,
        }))
    }

    /// The secret the connected GitHub App's webhook deliveries are signed
    /// with, decrypted, if an app is connected and GitHub reports its pushes.
    ///
    /// # Errors
    /// Returns secret storage or database errors.
    pub async fn github_webhook_secret(&self) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError> {
        let Some(row) = sqlx::query!(
            r#"SELECT webhook_nonce AS "nonce!",webhook_ciphertext AS "ciphertext!" FROM github_app WHERE webhook_nonce IS NOT NULL"#
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        let envelope = Envelope {
            nonce: row.nonce,
            ciphertext: row.ciphertext,
        };
        self.decrypt(SecretOwner::GithubApp, "webhook_secret", 1, &envelope)
            .map(Some)
    }

    /// The connected GitHub App, if one is.
    ///
    /// # Errors
    /// Returns a storage or decoding error.
    pub async fn github_app(&self) -> Result<Option<GithubApp>, StoreError> {
        sqlx::query_as!(
            GithubAppRow,
            r#"SELECT app_id,slug,name,owner,organization AS "organization: bool",webhook_nonce IS NOT NULL AS "webhook!: bool",connected_at_ms FROM github_app"#
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?
        .map(GithubApp::try_from)
        .transpose()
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

    /// Stores `secret` as the webhook secret of the connected GitHub App
    /// `app_id`, which
    /// piqueld then accepts its deliveries with, or forgets it with `None`,
    /// so piqueld refuses them, and records a `github_app_changed` security
    /// event. The author's actor needs `settings:manage`, checked in the
    /// same transaction, which also records the request's change, never the
    /// secret.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when `app_id` isn't the connected app, or
    /// refusal, secret storage or database errors.
    pub async fn set_github_webhook(
        &self,
        author: impl Into<Author<'_>>,
        app_id: i64,
        secret: Option<&Zeroizing<String>>,
    ) -> Result<GithubApp, StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let envelope = match secret {
            Some(secret) => Some(
                self.verified_secret_cipher(&mut tx)
                    .await?
                    .encrypt(
                        SecretOwner::GithubApp,
                        "webhook_secret",
                        1,
                        secret.as_bytes(),
                    )
                    .map_err(StoreError::secret)?,
            ),
            None => None,
        };
        let (nonce, ciphertext) = envelope
            .map(|envelope| (envelope.nonce, envelope.ciphertext))
            .unzip();
        let app = GithubApp::try_from(
            sqlx::query_as!(
                GithubAppRow,
                r#"UPDATE github_app SET webhook_nonce=?1,webhook_ciphertext=?2 WHERE app_id=?3 RETURNING app_id,slug,name,owner,organization AS "organization: bool",webhook_nonce IS NOT NULL AS "webhook!: bool",connected_at_ms"#,
                nonce,
                ciphertext,
                app_id,
            )
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .ok_or(StoreError::NotFound)?,
        )?;
        let state = if app.webhook { "on" } else { "off" };
        let message = format!(
            "Push delivery of GitHub App {} of {} was turned {state}",
            app.slug, app.owner
        );
        Self::security_event_on(
            &mut tx,
            SecurityEvent::GithubAppChanged,
            None,
            &message,
            actor.attribution(),
        )
        .await?;
        let change = format!(
            "GitHub App {} ({}) of {} push delivery turned {state}",
            app.slug, app.id, app.owner
        );
        author
            .commit_recorded(tx, Some(&change), (None, None))
            .await?;
        Ok(app)
    }

    /// Disconnects the GitHub App, deleting its credentials, records a
    /// `github_app_changed` security event, and returns the app it
    /// disconnected, which stays on GitHub. The
    /// author's actor needs `settings:manage`, checked in the same
    /// transaction, which also records the request's change.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when no app is connected, or refusal or
    /// database errors.
    pub async fn disconnect_github_app(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<GithubApp, StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let app = GithubApp::try_from(
            sqlx::query_as!(
                GithubAppRow,
                r#"DELETE FROM github_app RETURNING app_id,slug,name,owner,organization AS "organization: bool",webhook_nonce IS NOT NULL AS "webhook!: bool",connected_at_ms"#
            )
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .ok_or(StoreError::NotFound)?,
        )?;
        let message = format!("GitHub App {} of {} was disconnected", app.slug, app.owner);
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
            app.slug, app.id, app.owner
        );
        author
            .commit_recorded(tx, Some(&change), (None, None))
            .await?;
        Ok(app)
    }
}

/// A `github_app` row, without its credentials.
struct GithubAppRow {
    /// GitHub's ID of the app.
    app_id: i64,
    /// The app's name in its URLs.
    slug: String,
    /// The app's display name.
    name: String,
    /// The account or organization owning it.
    owner: String,
    /// Whether `owner` is an organization.
    organization: bool,
    /// Whether GitHub signs webhook deliveries for it.
    webhook: bool,
    /// When it was connected, in milliseconds since the Unix epoch.
    connected_at_ms: i64,
}

impl TryFrom<GithubAppRow> for GithubApp {
    type Error = StoreError;

    fn try_from(row: GithubAppRow) -> Result<Self, StoreError> {
        Ok(Self {
            id: row.app_id,
            slug: row.slug,
            name: row.name,
            owner: GithubLogin::parse(row.owner).map_err(StoreError::corrupt)?,
            organization: row.organization,
            webhook: row.webhook,
            connected_at_ms: row.connected_at_ms,
        })
    }
}
