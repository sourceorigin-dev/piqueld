//! Cloudflare Tunnel selection and encrypted connector credentials.
use crate::secrets::{Envelope, SecretOwner};
use crate::{Author, SecurityEvent, Store, StoreError};
use piqueld_core::access::{GlobalPermission, Permission};
use piqueld_core::api::TunnelOwner;
use uuid::Uuid;
use zeroize::Zeroizing;

/// The permission to change public routing.
const MANAGE: Permission = Permission::Global(GlobalPermission::SettingsManage);
/// Field bound into the connector ciphertext.
pub(crate) const FIELD: &str = "credentials";

/// A saved Cloudflare Tunnel, without its secret.
pub struct StoredTunnel {
    /// Cloudflare tunnel ID.
    pub id: Uuid,
    /// Present only for tunnels created through the API.
    pub owner: Option<TunnelOwner>,
    /// Use the tunnel whenever the gateway runs.
    pub selected: bool,
    /// Recovery removed the connector and left the selected route mode intact.
    pub credentials_missing: bool,
}

/// A change to the stored tunnel.
pub enum TunnelWrite<'a> {
    /// Save a new connector and select it for public routes.
    Save {
        /// The ID in the connector file.
        id: Uuid,
        /// Where piqueld created it, absent for imports.
        owner: Option<&'a TunnelOwner>,
        /// Locally managed connector JSON.
        credentials: &'a str,
    },
    /// Switch between the saved tunnel and public ports.
    Select(bool),
    /// Remove the saved connector.
    Forget,
}

impl Store {
    /// Reads the stored tunnel without opening its encrypted credentials.
    ///
    /// # Errors
    /// Returns storage or decoding errors.
    pub async fn tunnel(&self) -> Result<Option<StoredTunnel>, StoreError> {
        let row = sqlx::query!(r#"SELECT tunnel_id,owner_json,selected,nonce IS NULL AS "credentials_missing!:bool" FROM cloudflare_tunnel"#)
            .fetch_optional(&self.pool)
            .await
            .map_err(StoreError::database)?;
        row.map(|row| {
            Ok(StoredTunnel {
                id: Uuid::parse_str(&row.tunnel_id).map_err(StoreError::corrupt)?,
                owner: row
                    .owner_json
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(StoreError::corrupt)?,
                selected: row.selected != 0,
                credentials_missing: row.credentials_missing,
            })
        })
        .transpose()
    }

    /// Reads the connector JSON for `id`, absent after key recovery.
    ///
    /// # Errors
    /// Returns storage, decryption or decoding errors.
    pub async fn tunnel_credentials(
        &self,
        id: Uuid,
    ) -> Result<Option<Zeroizing<String>>, StoreError> {
        let id = id.to_string();
        let Some(row) = sqlx::query!(
            r#"SELECT nonce AS "nonce!", ciphertext AS "ciphertext!" FROM cloudflare_tunnel
               WHERE tunnel_id=?1 AND nonce IS NOT NULL"#,
            id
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
        let bytes = self.decrypt(SecretOwner::CloudflareTunnel(&id), FIELD, 1, &envelope)?;
        Ok(Some(Zeroizing::new(
            String::from_utf8(bytes.to_vec()).map_err(StoreError::corrupt)?,
        )))
    }

    /// Checks the caller before a remote tunnel change.
    ///
    /// # Errors
    /// Returns permission or storage errors.
    pub async fn authorize_tunnel(&self, author: Author<'_>) -> Result<(), StoreError> {
        let mut connection = self.pool.acquire().await.map_err(StoreError::database)?;
        author.actor.require_on(&mut connection, MANAGE, None).await
    }

    /// Applies `change` and records the actor and action without credentials.
    ///
    /// # Errors
    /// Returns permission, encryption or storage errors.
    pub async fn write_tunnel(
        &self,
        author: Author<'_>,
        change: TunnelWrite<'_>,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        author.actor.require_on(&mut tx, MANAGE, None).await?;
        let message = match change {
            TunnelWrite::Save {
                id,
                owner,
                credentials,
            } => {
                let id = id.to_string();
                let cipher = self.verified_secret_cipher(&mut tx).await?;
                let secret = cipher
                    .encrypt(
                        SecretOwner::CloudflareTunnel(&id),
                        FIELD,
                        1,
                        credentials.as_bytes(),
                    )
                    .map_err(StoreError::secret)?;
                let manager = owner
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(StoreError::corrupt)?;
                sqlx::query!("DELETE FROM cloudflare_tunnel WHERE nonce IS NULL")
                    .execute(&mut *tx)
                    .await
                    .map_err(StoreError::database)?;
                sqlx::query!(
                    "INSERT INTO cloudflare_tunnel(singleton,tunnel_id,owner_json,selected,nonce,ciphertext)
                     VALUES(1,?1,?2,1,?3,?4)", id,manager,secret.nonce,secret.ciphertext)
                    .execute(&mut *tx).await.map_err(StoreError::constraint)?;
                format!("Selected Cloudflare Tunnel {id}")
            }
            TunnelWrite::Select(selected) => {
                sqlx::query!("UPDATE cloudflare_tunnel SET selected=?1", selected)
                    .execute(&mut *tx)
                    .await
                    .map_err(StoreError::database)?;
                if selected {
                    "Selected the stored Cloudflare Tunnel"
                } else {
                    "Selected host ports 80 and 443"
                }
                .to_owned()
            }
            TunnelWrite::Forget => {
                sqlx::query!("DELETE FROM cloudflare_tunnel")
                    .execute(&mut *tx)
                    .await
                    .map_err(StoreError::database)?;
                "Removed the stored Cloudflare Tunnel".to_owned()
            }
        };
        Self::security_event_on(
            &mut tx,
            SecurityEvent::TunnelChanged,
            None,
            &message,
            author.actor.attribution(),
        )
        .await?;
        author
            .commit_recorded(tx, Some(&message), (None, None))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Actor::Daemon;

    #[tokio::test]
    async fn lost_key_recovery_keeps_public_ports_closed() {
        let (dir, store) = Store::temporary().await;
        let id = Uuid::now_v7();
        let change = TunnelWrite::Save {
            id,
            owner: None,
            credentials: "private connector JSON",
        };
        store
            .write_tunnel(Daemon.into(), change)
            .await
            .expect("store credentials");
        let file = store
            .tunnel_credentials(id)
            .await
            .expect("decrypt")
            .expect("present");
        assert_eq!(file.as_str(), "private connector JSON");
        std::fs::write(dir.path().join("secrets.key"), [42; 32]).expect("lose key");
        store
            .tunnel_credentials(id)
            .await
            .expect_err("the replacement key cannot read the connector");
        let recovery = store.recover_secret_key(Daemon).await.expect("recover");
        assert!(recovery.disconnected_tunnel);
        assert!(
            store
                .tunnel()
                .await
                .expect("mode")
                .expect("tunnel")
                .selected
        );
        assert!(
            store
                .tunnel_credentials(id)
                .await
                .expect("credentials")
                .is_none()
        );
    }
}
