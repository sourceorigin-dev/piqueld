//! File destinations and the delivery cursors that survive a restart.
use super::{
    Actor, ApplicationSelection, BTreeMap, ConfiguredDestination, DeliveryUrl, DestinationRow,
    NotificationCategory, NotificationDestination, NotificationMessage, SecurityEvent,
    SqliteConnection, Store, StoreError, WebhookUrl, now_ms,
};
use sha2::{Digest, Sha256};

/// A file destination, with the last excluded event for each active category.
pub(crate) struct FileReceiver {
    /// Public settings and timestamps.
    pub(super) destination: NotificationDestination,
    /// Host credential, never written to the database.
    url: WebhookUrl,
    /// Delivery watermarks, empty while disabled.
    after: BTreeMap<NotificationCategory, i64>,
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

    /// Whether this category is active, past its watermark for a new event.
    pub(crate) fn receives(&self, category: NotificationCategory, event: Option<i64>) -> bool {
        self.after
            .get(&category)
            .is_some_and(|after| event.is_none_or(|id| id > *after))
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
                    ApplicationSelection::Only(ids) => ids
                        .iter()
                        .any(|id| Some(id.as_str()) == row.application_id.as_deref()),
                })
    }

    /// Cancels pending work that no longer has a receiver or matches its rules.
    async fn settle(
        tx: &mut SqliteConnection,
        name: &str,
        current: Option<&Self>,
    ) -> Result<(), StoreError> {
        let pending = sqlx::query!(
            "SELECT id AS \"id!\",event_id,category FROM notification_deliveries
            WHERE file_receiver=?1 AND state='pending'",
            name
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        for row in pending {
            if let Some(receiver) = current
                && let Some(category) = NotificationCategory::parse(&row.category)
                && receiver.receives(category, None)
                && (category == NotificationCategory::Recovery
                    || receiver.includes(tx, row.event_id).await?)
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
    /// Keeps only receiver and rule fingerprints and delivery progress on disk.
    ///
    /// # Errors
    /// Returns URL validation and database errors.
    pub async fn configure_notification_destinations(
        &mut self,
        destinations: Vec<ConfiguredDestination>,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        let mut previous = sqlx::query!("SELECT name,receiver,rules,after_events,created_at_ms,updated_at_ms FROM notification_file_cursors")
            .fetch_all(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .into_iter()
            .map(|row| (row.name.clone(), row))
            .collect::<BTreeMap<_, _>>();
        let mut files = BTreeMap::new();
        let now = now_ms();
        let watermark =
            sqlx::query_scalar!("SELECT COALESCE(MAX(id),0) AS \"id!: i64\" FROM events")
                .fetch_one(&mut *tx)
                .await
                .map_err(StoreError::database)?;
        for ConfiguredDestination {
            name,
            settings,
            url,
        } in destinations
        {
            let url = WebhookUrl::parse(url)?;
            let key = name.as_str();
            let receiver = Sha256::new()
                .chain_update(key)
                .chain_update([0])
                .chain_update(settings.kind.as_str())
                .chain_update([0])
                .chain_update(url.0.as_bytes())
                .finalize()
                .to_vec();
            let rules = Sha256::digest(serde_json::to_vec(&settings).map_err(StoreError::corrupt)?)
                .to_vec();
            let old = previous.remove(key);
            let same = old.as_ref().filter(|row| row.receiver == receiver);
            let changed = same.is_none_or(|row| row.rules != rules);
            let mut after: BTreeMap<NotificationCategory, i64> = match same {
                Some(row) => crate::decode_json(&row.after_events)?,
                None => BTreeMap::new(),
            };
            after.retain(|category, _| {
                settings.enabled && settings.categories.contains_key(category)
            });
            if settings.enabled {
                for category in settings.categories.keys() {
                    after.entry(*category).or_insert(watermark);
                }
            }
            let created = old.as_ref().map_or(now, |row| row.created_at_ms);
            let updated = same
                .filter(|_| !changed)
                .map_or(now, |row| row.updated_at_ms);
            let file = FileReceiver {
                destination: NotificationDestination {
                    name: name.clone(),
                    settings,
                    configured: true,
                    overrides_stored: false,
                    created_at_ms: created,
                    updated_at_ms: updated,
                },
                url,
                after,
            };
            if changed {
                if old.is_none()
                    && let Some(id) = sqlx::query_scalar!(
                        "SELECT id AS \"id!\" FROM notification_destinations WHERE name=?1",
                        key,
                    )
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(StoreError::database)?
                {
                    Self::cancel_deliveries(&mut tx, &id, super::Cancel::All, now).await?;
                }
                FileReceiver::settle(&mut tx, key, same.map(|_| &file)).await?;
                if old.is_some() && same.is_none() {
                    Self::detach_file_receiver(&mut tx, key).await?;
                }
                let cursors = serde_json::to_string(&file.after).map_err(StoreError::corrupt)?;
                sqlx::query!(
                    "INSERT INTO notification_file_cursors(name,receiver,rules,after_events,created_at_ms,updated_at_ms)
                    VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(name) DO UPDATE SET
                    rules=excluded.rules,after_events=excluded.after_events,updated_at_ms=excluded.updated_at_ms",
                    key,
                    receiver,
                    rules,
                    cursors,
                    created,
                    updated,
                )
                .execute(&mut *tx)
                .await
                .map_err(StoreError::database)?;
                Self::file_destination_changed(&mut tx, key, "configured").await?;
            }
            files.insert(key.to_owned(), file);
        }
        for key in previous.keys() {
            FileReceiver::settle(&mut tx, key, None).await?;
            Self::detach_file_receiver(&mut tx, key).await?;
            sqlx::query!(
                "UPDATE notification_destination_categories SET after_event_id=?2
                WHERE destination_id IN (SELECT id FROM notification_destinations WHERE name=?1)",
                key,
                watermark
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
            Self::file_destination_changed(&mut tx, key, "removed").await?;
        }
        tx.commit().await.map_err(StoreError::database)?;
        self.file_receivers = files.into();
        Ok(())
    }

    /// Detaches old deliveries through the cursor's foreign key.
    async fn detach_file_receiver(tx: &mut SqliteConnection, name: &str) -> Result<(), StoreError> {
        sqlx::query!("DELETE FROM notification_file_cursors WHERE name=?1", name)
            .execute(tx)
            .await
            .map_err(StoreError::database)?;
        Ok(())
    }

    /// Records a change without the webhook or its fingerprint.
    async fn file_destination_changed(
        tx: &mut SqliteConnection,
        name: &str,
        change: &str,
    ) -> Result<(), StoreError> {
        let message =
            format!("Notification destination {name} was {change} in the configuration file");
        Self::security_event_on(
            tx,
            SecurityEvent::DestinationChanged,
            None,
            &message,
            Actor::Daemon.attribution(),
        )
        .await?;
        Ok(())
    }
}
