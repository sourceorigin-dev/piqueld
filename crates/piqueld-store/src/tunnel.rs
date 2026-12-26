//! Cloudflare Tunnel selection and encrypted connector credentials.
use crate::integration::Sealed;
use crate::secrets::{Envelope, SecretOwner};
use crate::{Author, SecurityEvent, Store, StoreError};
use piqueld_core::api::{TunnelOwner, TunnelSource};
use uuid::Uuid;
use zeroize::Zeroizing;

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

impl StoredTunnel {
    /// Where the connector credentials of the tunnel `id` are encrypted.
    pub(crate) const fn sealed(id: &str) -> Sealed<'_> {
        Sealed {
            owner: SecretOwner::CloudflareTunnel(id),
            field: "credentials",
        }
    }

    /// Whether the connector still has its credentials.
    #[must_use]
    pub const fn source(&self) -> TunnelSource {
        if self.credentials_missing {
            TunnelSource::Missing
        } else {
            TunnelSource::Stored
        }
    }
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
        let bytes = StoredTunnel::sealed(&id).open(self, &envelope)?;
        Ok(Some(Zeroizing::new(
            String::from_utf8(bytes.to_vec()).map_err(StoreError::corrupt)?,
        )))
    }

    /// Applies `write` and records the actor and action without credentials.
    ///
    /// # Errors
    /// Returns permission, encryption or storage errors.
    pub async fn write_tunnel(
        &self,
        author: Author<'_>,
        write: TunnelWrite<'_>,
    ) -> Result<(), StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let message = match write {
            TunnelWrite::Save {
                id,
                owner,
                credentials,
            } => {
                let id = id.to_string();
                let secret = StoredTunnel::sealed(&id)
                    .seal(self, &mut change.tx, credentials.as_bytes())
                    .await?;
                let manager = owner
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(StoreError::corrupt)?;
                sqlx::query!("DELETE FROM cloudflare_tunnel WHERE nonce IS NULL")
                    .execute(&mut *change.tx)
                    .await
                    .map_err(StoreError::database)?;
                sqlx::query!(
                    "INSERT INTO cloudflare_tunnel(singleton,tunnel_id,owner_json,selected,nonce,ciphertext)
                     VALUES(1,?1,?2,1,?3,?4)", id,manager,secret.nonce,secret.ciphertext)
                    .execute(&mut *change.tx).await.map_err(StoreError::constraint)?;
                format!("Selected Cloudflare Tunnel {id}")
            }
            TunnelWrite::Select(selected) => {
                sqlx::query!("UPDATE cloudflare_tunnel SET selected=?1", selected)
                    .execute(&mut *change.tx)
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
                    .execute(&mut *change.tx)
                    .await
                    .map_err(StoreError::database)?;
                "Removed the stored Cloudflare Tunnel".to_owned()
            }
        };
        change
            .commit(SecurityEvent::TunnelChanged, &message, &message)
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
