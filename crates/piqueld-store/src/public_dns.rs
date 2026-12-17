//! This server's public addresses (`ingress.public_addresses`) as saved in
//! Settings, with `piquelctl dns addresses` or through the API, which apply
//! where the configuration file sets none.
use crate::{Author, SecurityEvent, Store, StoreError, now_ms};
use piqueld_core::access::{GlobalPermission, Permission};
use std::net::IpAddr;

/// The permission changing the saved public addresses needs.
const MANAGE: Permission = Permission::Global(GlobalPermission::SettingsManage);

impl Store {
    /// The saved public addresses; `None` when none were saved, and empty
    /// when saving none.
    ///
    /// # Errors
    /// Returns storage errors, or a corruption error for unreadable addresses.
    pub async fn public_addresses(&self) -> Result<Option<Vec<IpAddr>>, StoreError> {
        sqlx::query_scalar!("SELECT public_addresses FROM public_dns")
            .fetch_optional(&self.pool)
            .await
            .map_err(StoreError::database)?
            .map(|json| serde_json::from_str(&json).map_err(StoreError::corrupt))
            .transpose()
    }

    /// Saves `addresses` as the public addresses, or forgets them with
    /// `None`, which the author's actor needs `settings:manage` for. Records
    /// an `addresses_changed` security event and the change in the audit
    /// trail, and returns whether anything changed.
    ///
    /// # Errors
    /// Returns refusal or storage errors.
    pub async fn set_public_addresses(
        &self,
        author: Author<'_>,
        addresses: Option<&[IpAddr]>,
    ) -> Result<bool, StoreError> {
        let mut tx = self.begin_immediate().await?;
        author.actor.require_on(&mut tx, MANAGE, None).await?;
        let previous = sqlx::query_scalar!("SELECT public_addresses FROM public_dns")
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        let json = addresses
            .map(serde_json::to_string)
            .transpose()
            .map_err(StoreError::corrupt)?;
        if previous == json {
            return Ok(false);
        }
        let message = match addresses {
            None => "The saved public addresses were reset.".to_owned(),
            Some([]) => "The public addresses were set to none.".to_owned(),
            Some(addresses) => format!(
                "The public addresses were set to {}.",
                addresses
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        match json {
            Some(json) => {
                let now = now_ms();
                sqlx::query!(
                    "INSERT INTO public_dns(singleton,public_addresses,updated_at_ms) VALUES(1,?1,?2)
                     ON CONFLICT(singleton) DO UPDATE SET public_addresses=excluded.public_addresses,
                     updated_at_ms=excluded.updated_at_ms",
                    json,
                    now
                )
                .execute(&mut *tx)
                .await
                .map_err(StoreError::database)?;
            }
            None => {
                sqlx::query!("DELETE FROM public_dns")
                    .execute(&mut *tx)
                    .await
                    .map_err(StoreError::database)?;
            }
        }
        Self::security_event_on(
            &mut tx,
            SecurityEvent::AddressesChanged,
            None,
            &message,
            author.actor.attribution(),
        )
        .await?;
        author
            .commit_recorded(tx, Some(&message), (None, None))
            .await?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Actor, Store};
    use std::net::IpAddr;

    #[tokio::test]
    async fn saved_addresses_distinguish_none_from_unset() {
        let (_dir, store) = Store::temporary().await;
        let addresses: Vec<IpAddr> = vec!["203.0.113.10".parse().expect("ip")];
        assert_eq!(store.public_addresses().await.expect("read"), None);
        for (saved, changed) in [
            (Some(&addresses[..]), true),
            (Some(&addresses[..]), false),
            (Some(&[][..]), true),
            (None, true),
            (None, false),
        ] {
            let result = store
                .set_public_addresses(Actor::Daemon.into(), saved)
                .await
                .expect("save");
            assert_eq!(result, changed, "{saved:?}");
            assert_eq!(
                store.public_addresses().await.expect("read").as_deref(),
                saved
            );
        }
    }
}
