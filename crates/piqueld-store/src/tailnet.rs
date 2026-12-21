//! piqueld's tailnet node, connected through the API: the name it joins the
//! tailnet as, while it is connected, or a shared node an older version
//! stored.
use crate::integration::{IntegrationChange, Replacement, Sealed};
use crate::secrets::{Envelope, SecretOwner};
use crate::{Author, SecurityEvent, Store, StoreError, now_ms};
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

/// The tailnet node connection the API stored.
#[derive(Clone, Debug, serde::Deserialize, Eq, PartialEq)]
#[serde(untagged)]
pub enum StoredTailnetNode {
    /// A dedicated node.
    Dedicated(TailnetNodeRequest),
    /// A port on a `tailscaled` piqueld didn't start, which piqueld no
    /// longer serves on. It stays stored, unused, until a connection
    /// replaces it or a disconnect removes it.
    Shared {
        /// The HTTPS port the shared node served the dashboard on.
        shared_port: std::num::NonZeroU16,
    },
}

impl StoredTailnetNode {
    /// The dedicated node, or `None` for a shared one.
    #[must_use]
    pub fn dedicated(self) -> Option<TailnetNodeRequest> {
        match self {
            Self::Dedicated(request) => Some(request),
            Self::Shared { .. } => None,
        }
    }
}

/// Tailscale Services API settings, stored or set in the configuration
/// file, without the client secret.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TailnetServicesSettings {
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

/// Where the Tailscale Services OAuth client secret is encrypted.
pub(crate) const SERVICES_SECRET: Sealed<'static> = Sealed {
    owner: SecretOwner::TailnetServicesApi,
    field: "oauth_client_secret",
};

impl Store {
    /// The requested tailnet connection, or `None` while it is
    /// disconnected.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn tailnet_node(&self) -> Result<Option<StoredTailnetNode>, StoreError> {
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
        let mut change = self.begin_integration_change(author).await?;
        let name = serde_json::to_string(connection).map_err(StoreError::corrupt)?;
        let now = now_ms();
        let previous = sqlx::query_scalar!("SELECT connection_json FROM tailnet_node")
            .fetch_optional(&mut *change.tx)
            .await
            .map_err(StoreError::database)?;
        sqlx::query!(
            "INSERT INTO tailnet_node(id,connection_json,created_at_ms,updated_at_ms) VALUES(1,?1,?2,?2)
            ON CONFLICT(id) DO UPDATE SET connection_json=excluded.connection_json,updated_at_ms=excluded.updated_at_ms",
            name,
            now,
        )
        .execute(&mut *change.tx)
        .await
        .map_err(StoreError::database)?;
        let (message, audit) = match previous.as_deref() {
            Some(old) if old != name => (
                format!("The tailnet node was changed to {connection}"),
                format!("tailnet node changed to {connection}"),
            ),
            _ => (
                format!("The tailnet node was connected as {connection}"),
                format!("tailnet node connected as {connection}"),
            ),
        };
        let event = SecurityEvent::TailnetNodeChanged;
        change.commit(event, &message, &audit).await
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
        let mut change = self.begin_integration_change(author).await?;
        let deleted = sqlx::query!("DELETE FROM tailnet_node")
            .execute(&mut *change.tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        if deleted == 0 {
            return Err(StoreError::NotFound);
        }
        let message = "The tailnet node was disconnected";
        let event = SecurityEvent::TailnetNodeChanged;
        change
            .commit(event, message, "tailnet node disconnected")
            .await
    }

    /// Stored Tailscale Services OAuth settings without the client secret, or
    /// `None` when not configured through the API.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn tailnet_services_api(
        &self,
    ) -> Result<Option<TailnetServicesSettings>, StoreError> {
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
        Ok(Some(TailnetServicesSettings {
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
        let bytes = SERVICES_SECRET.open(self, &envelope)?;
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
    ) -> Result<TailnetServicesSettings, StoreError> {
        let request = request
            .trimmed()
            .ok_or(TailnetServicesError::CredentialEmpty)?;
        let mut change = self.begin_integration_change(author).await?;
        let verb = self
            .write_tailnet_services_row(&mut change, &request, now_ms())
            .await?;
        let message = format!("The Tailscale Services integration was {verb}");
        let audit = format!("Tailscale Services integration {verb}");
        let event = SecurityEvent::TailnetServicesChanged;
        change.commit(event, &message, &audit).await?;
        Ok(TailnetServicesSettings {
            oauth_client_id: request.oauth_client_id,
            tag: request.tag,
        })
    }

    /// Inserts or updates the singleton `tailnet_services_api` row inside
    /// `change` with the trimmed `request`, returning the audit trail's word
    /// for the change.
    async fn write_tailnet_services_row(
        &self,
        change: &mut IntegrationChange<'_, '_>,
        request: &TailnetServicesRequest,
        now: i64,
    ) -> Result<&'static str, StoreError> {
        let client_id = request.oauth_client_id.as_str();
        let tag = request.tag.as_ref().map(TailnetTag::as_str);
        let exists = sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM tailnet_services_api WHERE id=1) AS "exists!: bool""#
        )
        .fetch_one(&mut *change.tx)
        .await
        .map_err(StoreError::database)?;
        let replacement = Replacement::decide(
            exists.then_some(()),
            request.oauth_client_secret.as_deref(),
            TailnetServicesError::SecretRequired,
        )?;
        let verb = replacement.verb();
        match replacement {
            Replacement::Create(secret) => {
                let envelope = SERVICES_SECRET
                    .seal(self, &mut change.tx, secret.as_bytes())
                    .await?;
                sqlx::query!(
                    "INSERT INTO tailnet_services_api(id,oauth_client_id,tag,nonce,ciphertext,created_at_ms,updated_at_ms)
                    VALUES(1,?1,?2,?3,?4,?5,?5)",
                    client_id,
                    tag,
                    envelope.nonce,
                    envelope.ciphertext,
                    now,
                )
                .execute(&mut *change.tx)
                .await
                .map_err(StoreError::database)?;
            }
            Replacement::Replace((), secret) => {
                let envelope = SERVICES_SECRET
                    .seal(self, &mut change.tx, secret.as_bytes())
                    .await?;
                sqlx::query!(
                    "UPDATE tailnet_services_api
                    SET oauth_client_id=?1,tag=?2,nonce=?3,ciphertext=?4,updated_at_ms=?5
                    WHERE id=1",
                    client_id,
                    tag,
                    envelope.nonce,
                    envelope.ciphertext,
                    now,
                )
                .execute(&mut *change.tx)
                .await
                .map_err(StoreError::database)?;
            }
            Replacement::Keep(()) => {
                sqlx::query!(
                    "UPDATE tailnet_services_api SET oauth_client_id=?1,tag=?2,updated_at_ms=?3 WHERE id=1",
                    client_id,
                    tag,
                    now,
                )
                .execute(&mut *change.tx)
                .await
                .map_err(StoreError::database)?;
            }
        }
        Ok(verb)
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
        let mut change = self.begin_integration_change(author).await?;
        let deleted = sqlx::query!("DELETE FROM tailnet_services_api")
            .execute(&mut *change.tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        if deleted == 0 {
            return Err(StoreError::NotFound);
        }
        let message = "Tailscale Services OAuth credentials were removed";
        let event = SecurityEvent::TailnetServicesChanged;
        let audit = "Tailscale Services integration removed";
        change.commit(event, message, audit).await
    }
}
