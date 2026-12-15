//! The ACME account settings (`ingress.acme`) as saved in Settings, with
//! `piquelctl dns acme` or through the API, which apply to each field the
//! configuration file leaves unset.
use crate::{Author, SecurityEvent, Store, StoreError, now_ms};
use piqueld_core::access::{GlobalPermission, Permission};
use piqueld_core::api::AcmeSettings;

/// The permission changing the saved ACME settings needs.
const MANAGE: Permission = Permission::Global(GlobalPermission::SettingsManage);

impl Store {
    /// The saved ACME account settings; `None` when none were saved.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn acme_settings(&self) -> Result<Option<AcmeSettings>, StoreError> {
        sqlx::query_as!(AcmeSettings, "SELECT directory, email FROM acme_account")
            .fetch_optional(&self.pool)
            .await
            .map_err(StoreError::database)
    }

    /// Saves `settings` as the ACME account settings, or forgets them with
    /// `None`, which the author's actor needs `settings:manage` for. Records
    /// an `acme_account_changed` security event and the change in the audit
    /// trail, and returns whether anything changed.
    ///
    /// # Errors
    /// Returns refusal or storage errors.
    pub async fn set_acme_settings(
        &self,
        author: Author<'_>,
        settings: Option<&AcmeSettings>,
    ) -> Result<bool, StoreError> {
        let mut tx = self.begin_immediate().await?;
        author.actor.require_on(&mut tx, MANAGE, None).await?;
        let previous = sqlx::query_as!(AcmeSettings, "SELECT directory, email FROM acme_account")
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        if previous.as_ref() == settings {
            return Ok(false);
        }
        let message = match settings {
            None => "The saved ACME account settings were reset.".to_owned(),
            Some(settings) => format!(
                "The ACME account was set to the directory {} with {}.",
                settings.directory(),
                settings.email().map_or_else(
                    || "no email".to_owned(),
                    |email| format!("the email {email}")
                )
            ),
        };
        match settings {
            Some(settings) => {
                let now = now_ms();
                sqlx::query!(
                    "INSERT INTO acme_account(singleton,directory,email,updated_at_ms) VALUES(1,?1,?2,?3)
                     ON CONFLICT(singleton) DO UPDATE SET directory=excluded.directory,
                     email=excluded.email,updated_at_ms=excluded.updated_at_ms",
                    settings.directory,
                    settings.email,
                    now
                )
                .execute(&mut *tx)
                .await
                .map_err(StoreError::database)?;
            }
            None => {
                sqlx::query!("DELETE FROM acme_account")
                    .execute(&mut *tx)
                    .await
                    .map_err(StoreError::database)?;
            }
        }
        Self::security_event_on(
            &mut tx,
            SecurityEvent::AcmeAccountChanged,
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
    use piqueld_core::api::AcmeSettings;

    #[tokio::test]
    async fn saved_settings_keep_unset_fields_unset() {
        let (_dir, store) = Store::temporary().await;
        let email_only = AcmeSettings {
            directory: None,
            email: Some("admin@example.com".into()),
        };
        assert_eq!(store.acme_settings().await.expect("read"), None);
        for (saved, changed) in [
            (Some(&email_only), true),
            (Some(&email_only), false),
            (None, true),
            (None, false),
        ] {
            let result = store
                .set_acme_settings(Actor::Daemon.into(), saved)
                .await
                .expect("save");
            assert_eq!(result, changed, "{saved:?}");
            assert_eq!(store.acme_settings().await.expect("read").as_ref(), saved);
        }
    }
}
