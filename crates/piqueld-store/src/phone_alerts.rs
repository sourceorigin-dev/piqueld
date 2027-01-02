//! The sessions whose phone gets alerts through the push relay. A session's
//! row goes with the session and with the installation's registration, so
//! signing out, revoking it, or turning `push.enabled` off ends its alerts.
use crate::auth::SESSION_IDLE_SECS;
use crate::auth::access::Caller;
use crate::{Author, Store, StoreError, Visibility, WriteTransaction, now_ms, now_secs};
use piqueld_core::access::{GlobalPermission, Grants};
use piqueld_core::push::{AlertCategory, InstallationId, ProfileKey, Subscription, SubscriptionId};

/// How long after an incident a phone is still alerted of it.
const FRESH_MS: i64 = 60 * 60 * 1000;

/// How one session's phone is alerted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PhoneSubscription {
    /// The relay's subscription for it.
    pub id: SubscriptionId,
    /// The key its alerts name the session by.
    pub profile: ProfileKey,
}

/// An alert to send to one phone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DuePhoneAlert {
    /// The relay's subscription for the phone.
    pub subscription: SubscriptionId,
    /// What to alert it of.
    pub category: AlertCategory,
    /// The incident it reports.
    incident: i64,
}

impl Store {
    /// The subscription of the phone of `caller`'s session, `None` while it
    /// gets no alerts.
    ///
    /// # Errors
    /// Returns a refusal, such as of a scoped credential, or a storage error.
    pub async fn phone_subscription(
        &self,
        caller: Caller<'_>,
    ) -> Result<Option<PhoneSubscription>, StoreError> {
        let mut tx = self.snapshot().await?;
        caller.load(&mut tx).await?.require_unscoped()?;
        sqlx::query!(
            "SELECT subscription_id,profile FROM phone_alerts WHERE credential_id=?1",
            caller.credential_id
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .map(|row| {
            Ok(PhoneSubscription {
                id: row.subscription_id.parse().map_err(StoreError::corrupt)?,
                profile: row.profile.parse().map_err(StoreError::corrupt)?,
            })
        })
        .transpose()
    }

    /// Alerts the phone of the caller's session through `subscription`, of
    /// incidents from now on, or of those since it was last alerted if it
    /// already was. Returns `false`, changing nothing, when `installation` is
    /// no longer the current registration.
    ///
    /// # Errors
    /// Returns a refusal, such as of a scoped credential, or a storage error.
    pub async fn save_phone_alerts(
        &self,
        author: impl Into<Author<'_, Caller<'_>>>,
        installation: &InstallationId,
        subscription: &Subscription,
    ) -> Result<bool, StoreError> {
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        author.actor.load(&mut tx).await?.require_unscoped()?;
        let credential = author.actor.credential_id;
        let known = sqlx::query_scalar!(
            "SELECT COUNT(*) FROM phone_alerts WHERE credential_id=?1",
            credential
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)?
            > 0;
        let now = now_ms();
        let (installation, id, profile) = (
            installation.as_str(),
            subscription.id.as_str(),
            subscription.profile.as_str(),
        );
        let saved = sqlx::query!(
            "INSERT INTO phone_alerts(credential_id,installation_id,subscription_id,profile,allowed_at_ms,after_incident)
             SELECT ?1,installation_id,?3,?4,?5,(SELECT COALESCE(MAX(sequence),0) FROM incidents)
             FROM push_installation WHERE installation_id=?2
             ON CONFLICT(credential_id) DO UPDATE SET subscription_id=excluded.subscription_id,profile=excluded.profile",
            credential,
            installation,
            id,
            profile,
            now
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .rows_affected()
            > 0;
        let change = (saved && !known).then(|| format!("session {credential:?} alerts its phone"));
        author
            .commit_recorded(tx, change.as_deref(), (None, None))
            .await?;
        Ok(saved)
    }

    /// Ends the alerts of the caller's session, returning the subscription to
    /// remove from the relay, `None` when it got none.
    ///
    /// # Errors
    /// Returns a refusal, such as of a scoped credential, or a storage error.
    pub async fn stop_phone_alerts(
        &self,
        author: impl Into<Author<'_, Caller<'_>>>,
    ) -> Result<Option<SubscriptionId>, StoreError> {
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        author.actor.load(&mut tx).await?.require_unscoped()?;
        let credential = author.actor.credential_id;
        let subscription = sqlx::query_scalar!(
            "DELETE FROM phone_alerts WHERE credential_id=?1 RETURNING subscription_id",
            credential
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let change = subscription
            .is_some()
            .then(|| format!("session {credential:?} stopped alerting its phone"));
        author
            .commit_recorded(tx, change.as_deref(), (None, None))
            .await?;
        subscription
            .map(|id| id.parse().map_err(StoreError::corrupt))
            .transpose()
    }

    /// Every subscription a session that hasn't expired gets alerts through.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn phone_subscriptions(&self) -> Result<Vec<SubscriptionId>, StoreError> {
        let now = now_secs();
        let idle = now - SESSION_IDLE_SECS;
        sqlx::query_scalar!(
            "SELECT subscription_id FROM phone_alerts JOIN auth_credentials ON id=credential_id
             WHERE (expires_at IS NULL OR expires_at>?1) AND (kind!='browser' OR last_used_at>?2)",
            now,
            idle
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(|id| id.parse().map_err(StoreError::corrupt))
        .collect()
    }

    /// Reads the session's current grants, or `None` if it ended.
    async fn phone_grants(
        db: &mut sqlx::SqliteConnection,
        credential_id: &str,
    ) -> Result<Option<Grants>, StoreError> {
        let caller = Caller {
            credential_id,
            user_id: "",
        };
        match caller.load(db).await {
            Ok(authority) => Ok(Some(authority.grants)),
            Err(StoreError::CredentialRevoked) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The subscribed sessions allowed to read daemon alerts right now.
    ///
    /// # Errors
    /// The database failed or holds an unreadable subscription.
    pub async fn heartbeat_phones(&self) -> Result<Vec<SubscriptionId>, StoreError> {
        let mut tx = self.snapshot().await?;
        let phones = sqlx::query!("SELECT credential_id,subscription_id FROM phone_alerts")
            .fetch_all(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        let mut allowed = Vec::new();
        for phone in phones {
            if Self::phone_grants(&mut tx, &phone.credential_id)
                .await?
                .is_some_and(|grants| grants.has_global(GlobalPermission::SystemRead))
            {
                allowed.push(phone.subscription_id.parse().map_err(StoreError::corrupt)?);
            }
        }
        Ok(allowed)
    }

    /// Ends the alerts through `subscription`, which the relay no longer has.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn forget_phone_subscription(
        &self,
        subscription: &SubscriptionId,
    ) -> Result<(), StoreError> {
        let id = subscription.as_str();
        self.write(sqlx::query!(
            "DELETE FROM phone_alerts WHERE subscription_id=?1",
            id
        ))
        .await
        .map(drop)
        .map_err(StoreError::database)
    }

    /// The subscriptions of phones with incidents not handled yet.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn phones_behind(&self) -> Result<Vec<SubscriptionId>, StoreError> {
        sqlx::query_scalar!(
            "SELECT subscription_id FROM phone_alerts
             WHERE after_incident<(SELECT MAX(sequence) FROM incidents)"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(|id| id.parse().map_err(StoreError::corrupt))
        .collect()
    }

    /// The next alert of the phone of `subscription`: its oldest fresh
    /// incident not handled yet that its session may read now. `None` once
    /// the session ended, or when there is none, which catches the phone up.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn due_phone_alert(
        &self,
        subscription: &SubscriptionId,
    ) -> Result<Option<DuePhoneAlert>, StoreError> {
        let mut tx = self.begin_immediate().await?;
        let id = subscription.as_str();
        let Some(phone) = sqlx::query!(
            "SELECT credential_id AS \"credential_id!\",allowed_at_ms,after_incident FROM phone_alerts WHERE subscription_id=?1",
            id
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        let Some(grants) = Self::phone_grants(&mut tx, &phone.credential_id).await? else {
            return Ok(None);
        };
        let since = phone.allowed_at_ms.max(now_ms() - FRESH_MS);
        let next = match Visibility::of(&grants) {
            Ok(visible) => Self::next_alert(&mut tx, &visible, phone.after_incident, since).await?,
            Err(_) => None,
        };
        if next.is_none() {
            let latest = sqlx::query_scalar!(
                "SELECT COALESCE(MAX(sequence),0) AS \"latest!: i64\" FROM incidents"
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(StoreError::database)?;
            Self::handled_on(&mut tx, subscription, latest).await?;
        }
        tx.commit().await.map_err(StoreError::database)?;
        Ok(next.map(|(incident, category)| DuePhoneAlert {
            subscription: subscription.clone(),
            category,
            incident,
        }))
    }

    /// Records that `alert` was sent.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn phone_alerted(&self, alert: &DuePhoneAlert) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        Self::handled_on(&mut tx, &alert.subscription, alert.incident).await?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// Marks the incidents up to `incident` as handled for `subscription`.
    async fn handled_on(
        tx: &mut WriteTransaction<'_>,
        subscription: &SubscriptionId,
        incident: i64,
    ) -> Result<(), StoreError> {
        let id = subscription.as_str();
        sqlx::query!(
            "UPDATE phone_alerts SET after_incident=?2 WHERE subscription_id=?1",
            id,
            incident
        )
        .execute(&mut **tx)
        .await
        .map(drop)
        .map_err(StoreError::database)
    }
}
