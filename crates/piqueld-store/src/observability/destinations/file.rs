//! File destinations and their receiver identities.
use super::{
    Actor, ApplicationSelection, BTreeMap, ConfiguredDestination, DeliveryUrl, DestinationRow,
    NotificationCategory, NotificationDestination, NotificationMessage, SecurityEvent,
    SqliteConnection, Store, StoreError, WebhookUrl, now_ms,
};
use sha2::{Digest, Sha256};

/// A destination loaded from the configuration file.
pub(crate) struct FileReceiver {
    /// Public settings and timestamps.
    pub(super) destination: NotificationDestination,
    /// Host credential, never written to the database.
    url: WebhookUrl,
    /// Identifies this name, format and webhook on a queued delivery.
    pub(crate) fingerprint: Vec<u8>,
    /// Ignore events that predate a new receiver until the worker catches up.
    after: i64,
}

impl FileReceiver {
    /// The delivery target, without a category message for a test.
    pub(crate) fn row(&self, category: Option<NotificationCategory>) -> DestinationRow {
        let settings = &self.destination.settings;
        DestinationRow {
            kind: settings.kind,
            message: category
                .and_then(|c| settings.categories.get(&c))
                .and_then(|rule| rule.message.as_ref())
                .map(NotificationMessage::as_str)
                .map(str::to_owned),
            url: DeliveryUrl::File(self.url.0.clone()),
        }
    }

    /// Whether the receiver accepts this category and optional new event.
    pub(crate) fn receives(&self, category: NotificationCategory, event: Option<i64>) -> bool {
        let settings = &self.destination.settings;
        settings.enabled
            && settings.categories.contains_key(&category)
            && event.is_none_or(|id| id > self.after)
    }

    /// Matches the same event scopes as the stored notification audience.
    pub(crate) async fn includes(
        &self,
        tx: &mut SqliteConnection,
        event: i64,
    ) -> Result<bool, StoreError> {
        let row = sqlx::query!(
            "SELECT e.scope,e.application_id,v.kind AS \"kind?\" FROM events e
            LEFT JOIN environments v ON v.id=e.environment_id WHERE e.id=?1",
            event
        )
        .fetch_one(tx)
        .await
        .map_err(StoreError::database)?;
        let settings = &self.destination.settings;
        Ok(row.scope == "daemon"
            || (settings.previews || row.kind.as_deref() != Some("preview"))
                && match &settings.applications {
                    ApplicationSelection::All => true,
                    ApplicationSelection::Only(ids) => row
                        .application_id
                        .as_deref()
                        .is_some_and(|id| ids.contains(id)),
                })
    }

    /// Cancels pending deliveries excluded by the current rules.
    async fn settle(&self, tx: &mut SqliteConnection) -> Result<(), StoreError> {
        let name = self.destination.name.as_str();
        let pending = sqlx::query!(
            "SELECT id AS \"id!\",event_id,category FROM notification_deliveries
            WHERE destination=?1 AND receiver_fingerprint IS NOT NULL AND state='pending'",
            name
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        for row in pending {
            if let Some(category) = NotificationCategory::parse(&row.category)
                && self.receives(category, None)
                && (category == NotificationCategory::Recovery
                    || self.includes(tx, row.event_id).await?)
            {
                continue;
            }
            Store::settle_undeliverable(
                tx,
                &row.id,
                piqueld_core::observability::DeliveryState::Cancelled,
                crate::DESTINATION_CHANGED,
                now_ms(),
            )
            .await?;
        }
        Ok(())
    }
}

impl Store {
    /// Installs the configuration before sharing the store with workers.
    /// Receivers with matching delivery history resume at the global cursor.
    /// Without that history, start after the latest event.
    ///
    /// # Errors
    /// Returns URL validation and database errors.
    pub async fn configure_notification_destinations(
        &mut self,
        destinations: Vec<ConfiguredDestination>,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        let previous = sqlx::query!(
            "SELECT DISTINCT destination,receiver_fingerprint AS \"fingerprint!\"
             FROM notification_deliveries WHERE receiver_fingerprint IS NOT NULL"
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(|row| (row.destination, row.fingerprint))
        .collect::<BTreeMap<_, _>>();
        let mut files = BTreeMap::new();
        let now = now_ms();
        for ConfiguredDestination {
            name,
            settings,
            url,
        } in destinations
        {
            let url = WebhookUrl::parse(url)?;
            let key = name.as_str();
            let fingerprint = Sha256::new()
                .chain_update(key)
                .chain_update([0])
                .chain_update(settings.kind.as_str())
                .chain_update([0])
                .chain_update(url.0.as_bytes())
                .finalize()
                .to_vec();
            let file = FileReceiver {
                destination: NotificationDestination {
                    name: name.clone(),
                    settings,
                    configured: true,
                    overrides_stored: false,
                    created_at_ms: now,
                    updated_at_ms: now,
                },
                url,
                fingerprint,
                after: 0,
            };
            if let Some(id) = sqlx::query_scalar!(
                "SELECT id AS \"id!\" FROM notification_destinations WHERE name=?1",
                key,
            )
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?
            {
                Self::cancel_deliveries(&mut tx, &id, super::Cancel::All, now).await?;
            }
            files.insert(key.to_owned(), file);
        }
        let mut removed = Vec::new();
        for (key, fingerprint) in &previous {
            match files.get(key) {
                Some(file) if &file.fingerprint == fingerprint => file.settle(&mut tx).await?,
                Some(_) => Self::detach_file_receiver(&mut tx, key, "replaced").await?,
                None => {
                    Self::detach_file_receiver(&mut tx, key, "removed").await?;
                    removed.push(key);
                }
            }
        }
        let watermark =
            sqlx::query_scalar!("SELECT COALESCE(MAX(id),0) AS \"id!: i64\" FROM events")
                .fetch_one(&mut *tx)
                .await
                .map_err(StoreError::database)?;
        for (key, file) in &mut files {
            if previous.get(key) != Some(&file.fingerprint) {
                file.after = watermark;
            }
        }
        for key in removed {
            sqlx::query!(
                "UPDATE notification_destination_categories SET after_event_id=?2
                WHERE destination_id IN (SELECT id FROM notification_destinations WHERE name=?1)",
                key,
                watermark
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        }
        tx.commit().await.map_err(StoreError::database)?;
        self.file_receivers = files.into();
        Ok(())
    }

    /// Invalidates past deliveries even if the same webhook returns later.
    async fn detach_file_receiver(
        tx: &mut SqliteConnection,
        name: &str,
        change: &str,
    ) -> Result<(), StoreError> {
        let now = now_ms();
        sqlx::query!(
            "UPDATE notification_deliveries SET receiver_fingerprint=NULL,
                last_error=IIF(state='pending',?2,last_error),
                updated_at_ms=IIF(state='pending',?3,updated_at_ms),
                state=IIF(state='pending','cancelled',state)
             WHERE destination=?1 AND receiver_fingerprint IS NOT NULL",
            name,
            crate::DESTINATION_CHANGED,
            now,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let message =
            format!("Notification destination {name} was {change} in the configuration file");
        Self::security_event_on(
            tx,
            SecurityEvent::DestinationChanged,
            Some(name),
            &message,
            Actor::Daemon.attribution(),
        )
        .await?;
        Ok(())
    }
}
