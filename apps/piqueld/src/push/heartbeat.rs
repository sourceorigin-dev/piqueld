//! The daemon's outbound check-ins and their last acknowledged state.
use super::{Push, PushError, elapsed};
use piqueld_core::ErrorChain as _;
use piqueld_core::api::{CheckState, SettingSource, SystemCheck, SystemCheckId};
use piqueld_core::observability::UtcTime;
use piqueld_core::push::{HEARTBEAT_INTERVAL, Heartbeat, paths};
use piqueld_core::settings::PUSH_HEARTBEAT;
use piqueld_store::Store;
use reqwest::Method;
use tokio_util::sync::CancellationToken;

impl Push {
    /// Applies a change to monitoring without waiting for the next minute.
    pub(crate) fn wake_heartbeat(&self) {
        self.heartbeat_changed.notify_one();
    }

    /// Checks in once a minute and on monitoring changes until cancelled.
    pub(crate) async fn heartbeats(&self, store: &Store, cancellation: CancellationToken) {
        let mut ticks = piqueld_core::wait::ticks(HEARTBEAT_INTERVAL);
        loop {
            tokio::select! {
                () = cancellation.cancelled() => return,
                () = self.heartbeat_changed.notified() => {}
                _ = ticks.tick() => {}
            }
            ticks.reset();
            if let Some(Err(error)) = cancellation
                .run_until_cancelled(self.check_in(store, false))
                .await
            {
                tracing::warn!(error = %error.chain(), "couldn't update the daemon heartbeat");
            }
        }
    }

    /// Holds the `exchange` lock while checking in or disarming the relay.
    ///
    /// # Errors
    /// The installation is unregistered, the relay or store failed, or a
    /// test was requested while monitoring was inactive.
    pub(crate) async fn check_in(&self, store: &Store, test: bool) -> Result<(), PushError> {
        let _exchange = self.exchange.lock().await;
        let settings = store.settings().push;
        let misses = settings.heartbeat_threshold();
        if test && misses.is_none() {
            return Err(PushError::HeartbeatOff);
        }
        if !settings.enabled {
            return Ok(());
        }
        let subscriptions = if misses.is_some() {
            store.heartbeat_phones().await?
        } else {
            let state = store.heartbeat_state().await?;
            if !state.pending && state.misses.is_none() {
                return Ok(());
            }
            Vec::new()
        };
        let credential = self
            .credential(store)
            .await?
            .ok_or(PushError::Unregistered)?;
        let installation = &credential.installation;
        let sequence = store
            .begin_heartbeat(installation)
            .await?
            .ok_or(PushError::Unregistered)?;
        let request = self
            .request(Method::PUT, paths::HEARTBEAT, &credential)
            .json(&Heartbeat {
                sequence,
                misses,
                subscriptions,
            });
        self.send_registered(request).await?;
        store.confirm_heartbeat(installation, misses).await?;
        Ok(())
    }

    /// Describes the last check-in and whether the requested state is confirmed.
    ///
    /// # Errors
    /// The database failed.
    pub(crate) async fn heartbeat_check(&self, store: &Store) -> Result<SystemCheck, PushError> {
        let settings = store.settings().push;
        let relay = self.relay_url();
        let state = store.heartbeat_state().await?;
        let last = state.at_ms.map_or_else(
            || "no confirmed check-in".to_owned(),
            |at| format!("last check-in {}", UtcTime(at).rfc3339()),
        );
        let check =
            |status, message: String| SystemCheck::new(SystemCheckId::Heartbeat, status, message);
        let Some(misses) = settings.heartbeat_threshold() else {
            if state.pending || state.misses.is_some() {
                return Ok(check(CheckState::Degraded, format!("waiting for {relay} to disarm, {last}"))
                    .next_step("Wait for confirmation before stopping the daemon. Check the connection to the relay."));
            }
            let default = store
                .setting_views()
                .iter()
                .any(|s| s.key == PUSH_HEARTBEAT && s.source == SettingSource::Default);
            let (status, reason) = if !settings.heartbeat {
                (
                    if default {
                        CheckState::Unconfigured
                    } else {
                        CheckState::Disabled
                    },
                    "off",
                )
            } else if settings.heartbeat_paused {
                (CheckState::Disabled, "paused")
            } else {
                (CheckState::Disabled, "registration off")
            };
            return Ok(check(status, format!("{reason}, no check-ins to {relay}")));
        };
        let detail = format!("{relay}, {last}, alert after {misses} misses");
        if state.pending
            || state
                .at_ms
                .is_some_and(|at| elapsed(at, HEARTBEAT_INTERVAL * 2))
        {
            return Ok(check(CheckState::Degraded, format!("check-in unconfirmed at {detail}"))
                .next_step("Test the heartbeat and check outbound connectivity. The daemon retries every minute."));
        }
        if state.misses != Some(i64::from(misses)) {
            return Ok(check(
                CheckState::Pending,
                format!("waiting for confirmation from {detail}"),
            ));
        }
        Ok(check(
            CheckState::Ready,
            format!("checking in every minute with {detail}"),
        ))
    }
}
