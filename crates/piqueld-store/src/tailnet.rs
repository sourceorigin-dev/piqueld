//! piqueld's tailnet node, connected through the API: the name it joins the
//! tailnet as, while it is connected.
use crate::secrets::{Envelope, SecretOwner};
use crate::{Author, SecurityEvent, Store, StoreError, now_ms};
use piqueld_core::access::{GlobalPermission, Permission};
use piqueld_core::api::{TailnetNodeRequest, TailnetServicesRequest};
use piqueld_core::names::TailnetTag;
use zeroize::Zeroizing;

/// A Tailscale Services API change refused before anything is stored.
#[derive(Debug, thiserror::Error)]
pub enum TailnetServicesError {
    /// Connecting Tailscale Services for the first time needs its OAuth client secret.
    #[error("connecting Tailscale Services needs an OAuth client secret")]
    SecretRequired,
    /// An OAuth credential was empty or the client ID contained whitespace.
    #[error(
        "Tailscale Services OAuth credentials can't be empty and the client ID can't contain whitespace"
    )]
    CredentialEmpty,
}

/// Stored Tailscale Services API settings, without the client secret.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredTailnetServicesMeta {
    /// The Tailscale OAuth client ID.
    pub oauth_client_id: String,
    /// Optional ACL tag attached to created Services and minted auth keys.
    pub tag: Option<TailnetTag>,
}

/// Stored Tailscale Services API settings with the decrypted client secret,
/// for the daemon to connect with.
pub struct StoredTailnetServices {
    /// The Tailscale OAuth client ID.
    pub oauth_client_id: String,
    /// The decrypted Tailscale OAuth client secret.
    pub oauth_client_secret: Zeroizing<String>,
    /// Optional ACL tag attached to created Services and minted auth keys.
    pub tag: Option<TailnetTag>,
}

/// The field the Tailscale Services OAuth client secret is encrypted as.
const SERVICES_SECRET_FIELD: &str = "oauth_client_secret";

/// The permission connecting and disconnecting the node needs.
const MANAGE: Permission = Permission::Global(GlobalPermission::SettingsManage);

impl Store {
    /// The requested tailnet connection, or `None` while it is
    /// disconnected.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn tailnet_node(&self) -> Result<Option<TailnetNodeRequest>, StoreError> {
        sqlx::query_scalar!("SELECT connection_json FROM tailnet_node")
            .fetch_optional(&self.pool)
            .await
            .map_err(StoreError::database)?
            .map(|json| crate::decode_json(&json))
            .transpose()
    }

    /// Connects the node using `connection`, or changes it, which the author's
    /// actor needs `settings:manage` for, checked in the same transaction.
    /// Records a `tailnet_node_changed` security event and the change in
    /// the audit trail.
    ///
    /// # Errors
    /// Returns refusal or database errors.
    pub async fn put_tailnet_node(
        &self,
        author: impl Into<Author<'_>>,
        connection: &TailnetNodeRequest,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let name = serde_json::to_string(connection).map_err(StoreError::corrupt)?;
        let now = now_ms();
        let previous = sqlx::query_scalar!("SELECT connection_json FROM tailnet_node")
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        sqlx::query!(
            "INSERT INTO tailnet_node(id,connection_json,created_at_ms,updated_at_ms) VALUES(1,?1,?2,?2)
            ON CONFLICT(id) DO UPDATE SET connection_json=excluded.connection_json,updated_at_ms=excluded.updated_at_ms",
            name,
            now,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let (message, change) = match previous.as_deref() {
            Some(old) if old != name => (
                format!("The tailnet node was changed to {connection}"),
                format!("tailnet node changed to {connection}"),
            ),
            _ => (
                format!("The tailnet node was connected as {connection}"),
                format!("tailnet node connected as {connection}"),
            ),
        };
        Self::security_event_on(
            &mut tx,
            SecurityEvent::TailnetNodeChanged,
            None,
            &message,
            actor.attribution(),
        )
        .await?;
        author
            .commit_recorded(tx, Some(&change), (None, None))
            .await?;
        Ok(())
    }

    /// Disconnects the node, which the author's actor needs
    /// `settings:manage` for. Records a `tailnet_node_changed` security
    /// event and the change in the audit trail.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when it isn't connected, or refusal or
    /// database errors.
    pub async fn delete_tailnet_node(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let deleted = sqlx::query!("DELETE FROM tailnet_node")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        if deleted == 0 {
            return Err(StoreError::NotFound);
        }
        Self::security_event_on(
            &mut tx,
            SecurityEvent::TailnetNodeChanged,
            None,
            "The tailnet node was disconnected",
            actor.attribution(),
        )
        .await?;
        author
            .commit_recorded(tx, Some("tailnet node disconnected"), (None, None))
            .await?;
        Ok(())
    }

    /// Stored Tailscale Services OAuth settings without the client secret, or
    /// `None` when not configured through the API.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn tailnet_services_api(
        &self,
    ) -> Result<Option<StoredTailnetServicesMeta>, StoreError> {
        let Some(row) = sqlx::query!("SELECT oauth_client_id, tag FROM tailnet_services_api")
            .fetch_optional(&self.pool)
            .await
            .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        let tag = row
            .tag
            .map(|tag| TailnetTag::parse(tag).map_err(StoreError::corrupt))
            .transpose()?;
        Ok(Some(StoredTailnetServicesMeta {
            oauth_client_id: row.oauth_client_id,
            tag,
        }))
    }

    /// Stored Tailscale Services OAuth settings with the decrypted client
    /// secret, for the daemon to connect with.
    ///
    /// # Errors
    /// Returns secret storage errors, such as a lost master key, or storage
    /// errors.
    pub async fn tailnet_services_api_credentials(
        &self,
    ) -> Result<Option<StoredTailnetServices>, StoreError> {
        let Some(row) = sqlx::query!(
            "SELECT oauth_client_id, tag, nonce, ciphertext FROM tailnet_services_api"
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        let tag = row
            .tag
            .map(|tag| TailnetTag::parse(tag).map_err(StoreError::corrupt))
            .transpose()?;
        let envelope = Envelope {
            nonce: row.nonce,
            ciphertext: row.ciphertext,
        };
        let bytes = self.decrypt(
            SecretOwner::TailnetServicesApi,
            SERVICES_SECRET_FIELD,
            1,
            &envelope,
        )?;
        let secret = String::from_utf8(bytes.to_vec()).map_err(StoreError::corrupt)?;
        Ok(Some(StoredTailnetServices {
            oauth_client_id: row.oauth_client_id,
            oauth_client_secret: Zeroizing::new(secret),
            tag,
        }))
    }

    /// Stores or updates the Tailscale Services OAuth credentials, which the
    /// author's actor needs `settings:manage` for. First-time setup requires
    /// `request.oauth_client_secret`; omitting it on an update keeps the
    /// stored secret. Records a `tailnet_services_changed` security event and
    /// audit entry without the secret.
    ///
    /// # Errors
    /// Returns refusal, [`TailnetServicesError`], secret storage, or database
    /// errors.
    pub async fn put_tailnet_services_api(
        &self,
        author: impl Into<Author<'_>>,
        request: TailnetServicesRequest,
    ) -> Result<StoredTailnetServicesMeta, StoreError> {
        let client_id = request
            .client_id()
            .ok_or(TailnetServicesError::CredentialEmpty)?;
        let secret = match &request.oauth_client_secret {
            Some(secret) => {
                let trimmed = secret.trim();
                if trimmed.is_empty() {
                    return Err(TailnetServicesError::CredentialEmpty.into());
                }
                Some(Zeroizing::new(trimmed.to_owned()))
            }
            None => None,
        };
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let verb = self
            .write_tailnet_services_row(
                &mut tx,
                client_id,
                request.tag.as_ref(),
                secret.as_deref().map(String::as_str),
                now_ms(),
            )
            .await?;
        let message = format!("Tailscale Services OAuth credentials were {verb}");
        Self::security_event_on(
            &mut tx,
            SecurityEvent::TailnetServicesChanged,
            None,
            &message,
            actor.attribution(),
        )
        .await?;
        let change = format!("Tailscale Services integration {verb}");
        author
            .commit_recorded(tx, Some(&change), (None, None))
            .await?;
        Ok(StoredTailnetServicesMeta {
            oauth_client_id: client_id.to_owned(),
            tag: request.tag,
        })
    }

    /// Inserts or updates the singleton `tailnet_services_api` row inside
    /// `tx`, returning a short description of the change for the audit log.
    async fn write_tailnet_services_row(
        &self,
        tx: &mut crate::WriteTransaction<'_>,
        client_id: &str,
        tag: Option<&TailnetTag>,
        secret: Option<&str>,
        now: i64,
    ) -> Result<&'static str, StoreError> {
        let tag_str = tag.map(TailnetTag::as_str);
        let exists = sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM tailnet_services_api WHERE id=1) AS "exists!: bool""#
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(StoreError::database)?;
        match (exists, secret) {
            (false, None) => Err(TailnetServicesError::SecretRequired.into()),
            (false, Some(secret)) => {
                let envelope = self
                    .verified_secret_cipher(tx)
                    .await?
                    .encrypt(
                        SecretOwner::TailnetServicesApi,
                        SERVICES_SECRET_FIELD,
                        1,
                        secret.as_bytes(),
                    )
                    .map_err(StoreError::secret)?;
                sqlx::query!(
                    "INSERT INTO tailnet_services_api(id,oauth_client_id,tag,nonce,ciphertext,created_at_ms,updated_at_ms)
                    VALUES(1,?1,?2,?3,?4,?5,?5)",
                    client_id,
                    tag_str,
                    envelope.nonce,
                    envelope.ciphertext,
                    now,
                )
                .execute(&mut **tx)
                .await
                .map_err(StoreError::database)?;
                Ok("connected")
            }
            (true, Some(secret)) => {
                let envelope = self
                    .verified_secret_cipher(tx)
                    .await?
                    .encrypt(
                        SecretOwner::TailnetServicesApi,
                        SERVICES_SECRET_FIELD,
                        1,
                        secret.as_bytes(),
                    )
                    .map_err(StoreError::secret)?;
                sqlx::query!(
                    "UPDATE tailnet_services_api
                    SET oauth_client_id=?1,tag=?2,nonce=?3,ciphertext=?4,updated_at_ms=?5
                    WHERE id=1",
                    client_id,
                    tag_str,
                    envelope.nonce,
                    envelope.ciphertext,
                    now,
                )
                .execute(&mut **tx)
                .await
                .map_err(StoreError::database)?;
                Ok("updated with new credentials")
            }
            (true, None) => {
                sqlx::query!(
                    "UPDATE tailnet_services_api SET oauth_client_id=?1,tag=?2,updated_at_ms=?3 WHERE id=1",
                    client_id,
                    tag_str,
                    now,
                )
                .execute(&mut **tx)
                .await
                .map_err(StoreError::database)?;
                Ok("updated")
            }
        }
    }

    /// Removes the stored Tailscale Services OAuth credentials, which the
    /// author's actor needs `settings:manage` for. Records a
    /// `tailnet_services_changed` security event and audit entry.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when none are stored, or refusal or database
    /// errors.
    pub async fn delete_tailnet_services_api(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let deleted = sqlx::query!("DELETE FROM tailnet_services_api")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        if deleted == 0 {
            return Err(StoreError::NotFound);
        }
        Self::security_event_on(
            &mut tx,
            SecurityEvent::TailnetServicesChanged,
            None,
            "Tailscale Services OAuth credentials were removed",
            actor.attribution(),
        )
        .await?;
        author
            .commit_recorded(
                tx,
                Some("Tailscale Services integration removed"),
                (None, None),
            )
            .await?;
        Ok(())
    }
}
