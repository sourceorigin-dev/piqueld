//! Alerts for the phones of signed-in sessions, through the installation's
//! registration. The store holds which sessions get them; the relay holds
//! each phone's provider token.

use super::{Push, PushError};
use crate::ticker::Ticker;
use piqueld_core::ErrorChain as _;
use piqueld_core::push::{
    Alert, AlertCategory, AllowPhoneAlerts, Credential, PhoneAlerts, ProfileKey, RelayErrorCode,
    Subscribe, Subscription, SubscriptionId, paths,
};
use piqueld_store::{Author, Caller, Store};
use reqwest::Method;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// How often phones are checked for new incidents.
const ALERT_INTERVAL: Duration = Duration::from_secs(5);
/// How soon a failed alert is sent again.
const ALERT_RETRY: Duration = Duration::from_mins(1);

impl PushError {
    /// Whether the relay doesn't have the subscription, or removed it as its
    /// phone no longer has the app.
    fn gone(&self) -> bool {
        matches!(self, Self::Refused(error)
            if matches!(error.code, RelayErrorCode::NotFound | RelayErrorCode::Unregistered))
    }

    /// Whether only the alerted phone's push provider failed, which says
    /// nothing about the other phones.
    fn undelivered(&self) -> bool {
        matches!(self, Self::Refused(error) if error.code == RelayErrorCode::ProviderUnavailable)
    }
}

impl Push {
    /// Whether `caller`'s session gets alerts on its phone.
    ///
    /// # Errors
    /// The caller is limited to its own grants, or the store failed.
    pub(crate) async fn phone(
        &self,
        store: &Store,
        caller: Caller<'_>,
    ) -> Result<PhoneAlerts, PushError> {
        let phone = store.phone_subscription(caller).await?;
        Ok(PhoneAlerts {
            available: self.credential(store).await?.is_some(),
            profile: phone.map(|phone| phone.profile),
        })
    }

    /// Alerts the phone `phone` names of what the caller's session may read,
    /// from now on. Called again, it replaces the phone's token. A `phone`
    /// that names its profile key only does that, and changes nothing once
    /// that key is no longer the session's.
    ///
    /// # Errors
    /// The installation isn't registered, the relay or the store failed, or
    /// the caller is limited to its own grants.
    pub(crate) async fn allow_phone(
        &self,
        store: &Store,
        author: Author<'_, Caller<'_>>,
        phone: AllowPhoneAlerts,
    ) -> Result<PhoneAlerts, PushError> {
        let _exchange = self.exchange.lock().await;
        let known = store
            .phone_subscription(author.actor)
            .await?
            .map(|known| known.profile);
        let credential = self.credential(store).await?;
        if phone.profile.is_some() && phone.profile != known {
            return Ok(PhoneAlerts {
                available: credential.is_some(),
                profile: known,
            });
        }
        let credential = credential.ok_or(PushError::Unregistered)?;
        let profile = if let Some(known) = known {
            known
        } else {
            let mut bytes = [0; 16];
            getrandom::fill(&mut bytes)?;
            ProfileKey::of(bytes)
        };
        let request = self
            .request(Method::POST, paths::SUBSCRIPTIONS, &credential)
            .json(&Subscribe {
                profile,
                platform: phone.platform,
                token: phone.token,
            });
        let subscription: Subscription = self.send_registered(request).await?.json().await?;
        if !store
            .save_phone_alerts(author, &credential.installation, &subscription)
            .await?
        {
            return Err(PushError::Unregistered);
        }
        Ok(PhoneAlerts {
            available: true,
            profile: Some(subscription.profile),
        })
    }

    /// Ends the alerts of the caller's session at once, then asks the relay
    /// to remove its subscription. [`Self::reconcile`] removes it later if
    /// that fails.
    ///
    /// # Errors
    /// The store failed, or the caller is limited to its own grants. The alerts
    /// are still on.
    pub(crate) async fn stop_phone(
        &self,
        store: &Store,
        author: Author<'_, Caller<'_>>,
    ) -> Result<PhoneAlerts, PushError> {
        let _exchange = self.exchange.lock().await;
        let credential = self.credential(store).await?;
        let stopped = store.stop_phone_alerts(author).await?;
        if let (Some(subscription), Some(credential)) = (stopped, &credential)
            && let Err(error) = self.unsubscribe(credential, &subscription).await
        {
            tracing::warn!(error = %error.chain(), "couldn't remove a phone from the push relay yet");
        }
        Ok(PhoneAlerts {
            available: credential.is_some(),
            profile: None,
        })
    }

    /// Sends a test alert to the phone of `caller`'s session. Returns whether
    /// the session still gets alerts: it no longer does once the phone's app
    /// was removed.
    ///
    /// # Errors
    /// The session gets no alerts, the relay or the store failed, or the
    /// caller is limited to its own grants.
    pub(crate) async fn test_phone(
        &self,
        store: &Store,
        caller: Caller<'_>,
    ) -> Result<PhoneAlerts, PushError> {
        let _exchange = self.exchange.lock().await;
        let phone = store
            .phone_subscription(caller)
            .await?
            .ok_or(PushError::PhoneOff)?;
        let sent = self.alert(store, &phone.id, AlertCategory::Test).await?;
        Ok(PhoneAlerts {
            available: true,
            profile: sent.then_some(phone.profile),
        })
    }

    /// Alerts phones of new incidents until cancelled. It tries a phone again
    /// a minute after its provider failed, and all of them a minute after any
    /// other failure.
    pub(crate) async fn alert_phones(&self, store: &Store, cancellation: CancellationToken) {
        let mut tick = Ticker::new(ALERT_INTERVAL);
        let mut waiting = HashMap::new();
        while tick.tick(&cancellation).await {
            let sent = self.send_due(store, &mut waiting);
            let Some(sent) = cancellation.run_until_cancelled(sent).await else {
                return;
            };
            if let Err(error) = sent {
                tracing::warn!(error = %error.chain(), "couldn't alert phones");
                let pause = piqueld_core::wait::pause(ALERT_RETRY);
                if cancellation.run_until_cancelled(pause).await.is_none() {
                    return;
                }
            }
        }
    }

    /// Sends each phone its next alert, if any. What its session may read is
    /// checked just before. A phone whose provider fails is added to
    /// `waiting`, and skipped until the time there.
    ///
    /// # Errors
    /// The relay or the store failed, which leaves the other phones for later.
    pub(super) async fn send_due(
        &self,
        store: &Store,
        waiting: &mut HashMap<SubscriptionId, Instant>,
    ) -> Result<(), PushError> {
        waiting.retain(|_, until| *until > Instant::now());
        for subscription in store.phones_behind().await? {
            if waiting.contains_key(&subscription) {
                continue;
            }
            match self.send_next(store, &subscription).await {
                Err(error) if error.undelivered() => {
                    tracing::warn!(error = %error.chain(), "couldn't alert a phone");
                    waiting.insert(subscription, Instant::now() + ALERT_RETRY);
                }
                sent => sent?,
            }
        }
        Ok(())
    }

    /// Sends the phone of `subscription` its next alert, if any.
    ///
    /// # Errors
    /// The relay or the store failed.
    async fn send_next(
        &self,
        store: &Store,
        subscription: &SubscriptionId,
    ) -> Result<(), PushError> {
        let _exchange = self.exchange.lock().await;
        if let Some(due) = store.due_phone_alert(subscription).await? {
            self.alert(store, subscription, due.category).await?;
            store.phone_alerted(&due).await?;
        }
        Ok(())
    }

    /// Ends the alerts the relay no longer has a subscription for, and has
    /// it remove those no session has anymore, given all it `listed`.
    ///
    /// # Errors
    /// The relay or the store failed.
    pub(super) async fn reconcile(
        &self,
        store: &Store,
        credential: &Credential,
        listed: &[Subscription],
    ) -> Result<(), PushError> {
        let kept = store.phone_subscriptions().await?;
        for id in &kept {
            if !listed.iter().any(|subscription| subscription.id == *id) {
                store.forget_phone_subscription(id).await?;
            }
        }
        for subscription in listed {
            if !kept.contains(&subscription.id) {
                self.unsubscribe(credential, &subscription.id).await?;
            }
        }
        Ok(())
    }

    /// Sends an alert, for a caller holding `exchange`. Returns `false` once
    /// it ended the alerts through `subscription`, which the relay no longer
    /// has.
    async fn alert(
        &self,
        store: &Store,
        subscription: &SubscriptionId,
        category: AlertCategory,
    ) -> Result<bool, PushError> {
        let credential = self
            .credential(store)
            .await?
            .ok_or(PushError::Unregistered)?;
        let path = paths::SUBSCRIPTION_ALERTS.replace("{subscription}", &subscription.to_string());
        let request = self
            .request(Method::POST, &path, &credential)
            .json(&Alert { category });
        match self.send_registered(request).await {
            Ok(_) => Ok(true),
            Err(error) if error.gone() => {
                store.forget_phone_subscription(subscription).await?;
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// [`Self::send`], which also has [`Self::run`] register anew when the
    /// relay no longer knows the registration.
    pub(super) async fn send_registered(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, PushError> {
        Self::send(request).await.inspect_err(|error| {
            if error.unauthorized() {
                self.wake();
            }
        })
    }

    /// Removes `subscription` from the relay, if it still has it.
    async fn unsubscribe(
        &self,
        credential: &Credential,
        subscription: &SubscriptionId,
    ) -> Result<(), PushError> {
        let path = paths::SUBSCRIPTION.replace("{subscription}", &subscription.to_string());
        match Self::send(self.request(Method::DELETE, &path, credential)).await {
            Err(error) if !error.gone() => Err(error),
            Ok(_) | Err(_) => Ok(()),
        }
    }

    /// The registration's credential, `None` while not registered with this
    /// relay.
    pub(super) async fn credential(&self, store: &Store) -> Result<Option<Credential>, PushError> {
        Ok(store
            .push_enrollment()
            .await?
            .filter(|enrollment| enrollment.relay_url == self.relay_url)
            .map(|enrollment| enrollment.credential))
    }
}
