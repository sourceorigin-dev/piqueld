//! Daemon settings: the values set through the API, kept in
//! `daemon_settings`, and the effective settings every part of the daemon
//! reads while it runs (see `piqueld_core::settings`).
use crate::{Author, Store, StoreError, decode_json};
use piqueld_core::ErrorChain as _;
use piqueld_core::access::{GlobalPermission, Permission};
use piqueld_core::api::Setting;
use piqueld_core::settings::{
    APPS_HOSTNAME, ConfiguredSettings, PushSettings, Requirement, SettingLayers, SettingSpec,
    Settings, TELEMETRY_CONTAINERS,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The permission every setting change needs.
const MANAGE: Permission = Permission::Global(GlobalPermission::SettingsManage);

/// The settings' layers and the effective settings they resolve to.
#[derive(Debug)]
pub struct SettingsState {
    /// What the effective settings are made of.
    layers: SettingLayers,
    /// The settings the daemon applies.
    effective: Settings,
    /// Number of times container export was disabled during this process.
    container_stops: u64,
}

impl SettingsState {
    /// Resolves `layers`.
    fn new(layers: SettingLayers) -> Self {
        let effective = layers.effective();
        Self {
            layers,
            effective,
            container_stops: 0,
        }
    }

    /// The settings the daemon applies.
    #[must_use]
    pub const fn effective(&self) -> &Settings {
        &self.effective
    }

    /// Detects a disable followed by a reset between two settings reads.
    #[must_use]
    pub const fn container_stops(&self) -> u64 {
        self.container_stops
    }

    /// Changes `layers`, then resolves them again.
    fn change(&mut self, change: impl FnOnce(&mut SettingLayers)) {
        change(&mut self.layers);
        let effective = self.layers.effective();
        if self.effective.telemetry.containers && !effective.telemetry.containers {
            self.container_stops += 1;
        }
        self.effective = effective;
    }
}

impl Store {
    /// Reads the settings set through the API, by key.
    pub(crate) async fn stored_settings(
        pool: &sqlx::SqlitePool,
    ) -> Result<SettingsState, StoreError> {
        let rows = sqlx::query!("SELECT key AS \"key!\",value_json FROM daemon_settings")
            .fetch_all(pool)
            .await
            .map_err(StoreError::database)?;
        let stored = rows
            .into_iter()
            .map(|row| {
                let value = decode_json(&row.value_json)?;
                Ok((row.key, value))
            })
            .collect::<Result<BTreeMap<String, Value>, StoreError>>()?;
        for (key, value) in &stored {
            if let Err(error) = SettingSpec::find(key).and_then(|spec| spec.check(value)) {
                tracing::warn!(%key, error = %error.chain_line(), "ignoring a stored daemon setting this version doesn't take; it keeps its default");
            }
        }
        Ok(SettingsState::new(SettingLayers {
            stored,
            ..SettingLayers::default()
        }))
    }

    /// Changes the settings `change` changes, in memory only, as though
    /// set through the API, so they apply at once. For tests, which skip
    /// the request, its permission check and its audit record.
    #[cfg(any(test, feature = "testing"))]
    pub fn assume_settings(&self, change: impl FnOnce(&mut Settings)) {
        self.settings.send_modify(|state| {
            state.change(|layers| {
                let before = layers.effective();
                let mut after = before.clone();
                change(&mut after);
                for spec in piqueld_core::settings::SETTINGS {
                    let value = spec.value_in(&after);
                    debug_assert!(spec.check(&value).is_ok(), "{}: {value}", spec.key);
                    if value != spec.value_in(&before) {
                        layers.stored.insert(spec.key.to_owned(), value);
                    }
                }
            });
        });
    }

    /// Records the settings the configuration file sets, `configured`, which
    /// apply over those set through the API, and what the installation
    /// offers the settings that need it, `met`, such as a build machine:
    /// the API refuses to change a configured setting, or one needing
    /// another. The daemon calls it once, at startup.
    pub fn configure_settings(&self, configured: ConfiguredSettings, met: BTreeSet<Requirement>) {
        self.settings.send_modify(|state| {
            state.change(|layers| {
                layers.configured = configured;
                layers.met = met;
            });
        });
    }

    /// Records whether the installation meets `requirement` now, such as
    /// once a build machine is connected or disconnected through the API. A
    /// value stored for a setting needing it stays stored, applying again
    /// once it is met.
    pub fn meet(&self, requirement: Requirement, met: bool) {
        self.settings.send_if_modified(|state| {
            let changed = state.layers.met.contains(&requirement) != met;
            if changed {
                state.change(|layers| {
                    if met {
                        layers.met.insert(requirement);
                    } else {
                        layers.met.remove(&requirement);
                    }
                });
            }
            changed
        });
    }

    /// Stores `value` under `key` or, with `None`, removes what is stored
    /// there.
    async fn store_setting_on(
        tx: &mut sqlx::SqliteConnection,
        key: &str,
        value: Option<&Value>,
    ) -> Result<(), StoreError> {
        match value {
            Some(value) => {
                let json = value.to_string();
                sqlx::query!(
                    "INSERT INTO daemon_settings(key,value_json) VALUES(?1,?2)
                    ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json",
                    key,
                    json
                )
                .execute(tx)
                .await
            }
            None => {
                sqlx::query!("DELETE FROM daemon_settings WHERE key=?1", key)
                    .execute(tx)
                    .await
            }
        }
        .map(drop)
        .map_err(StoreError::database)
    }

    /// Moves the values stored under renamed settings' former keys to their
    /// keys now (see [`SettingLayers::upgrade_renamed`]). Call it once, at
    /// startup, after [`Self::configure_settings`].
    ///
    /// # Errors
    /// Storage errors, which leave the stored values as they were.
    pub async fn upgrade_renamed_settings(&self) -> Result<(), StoreError> {
        let mut layers = self.settings.borrow().layers.clone();
        let moved = layers.upgrade_renamed();
        if moved.is_empty() {
            return Ok(());
        }
        let mut tx = self.begin_immediate().await?;
        for former in moved {
            let spec = SettingSpec::find(former)?;
            if let Some(value) = layers.stored.get(spec.key) {
                Self::store_setting_on(&mut tx, spec.key, Some(value)).await?;
            }
            Self::store_setting_on(&mut tx, former, None).await?;
            tracing::info!(
                former,
                key = spec.key,
                "moved a stored daemon setting to its new key"
            );
        }
        let _writer = tx.commit_holding().await.map_err(StoreError::database)?;
        self.settings
            .send_modify(|state| state.change(|current| *current = layers));
        Ok(())
    }

    /// The settings in effect now. Read them where they apply, rather than
    /// once, so a change applies without a restart.
    #[must_use]
    pub fn settings(&self) -> Settings {
        self.settings.borrow().effective.clone()
    }

    /// The settings that would be in effect without the configuration file's
    /// pins: the values set through the API, and the defaults.
    #[must_use]
    pub fn unpinned_settings(&self) -> Settings {
        SettingLayers {
            configured: ConfiguredSettings::default(),
            ..self.settings.borrow().layers.clone()
        }
        .effective()
    }

    /// Notifies after every settings change, for work scheduled by them,
    /// such as the reconciliation scan.
    #[must_use]
    pub fn settings_changes(&self) -> tokio::sync::watch::Receiver<SettingsState> {
        self.settings.subscribe()
    }

    /// Every daemon setting as the API reports it, in declaration order.
    #[must_use]
    pub fn setting_views(&self) -> Vec<Setting> {
        self.settings.borrow().layers.views()
    }

    /// Sets the setting `key` to `value`, or resets it to its default when
    /// `None`, which the author's actor needs `settings:manage` for, checked
    /// in the same transaction, which also records the change in the audit
    /// trail and, when `push.enabled` goes off, retires the push relay
    /// registration. It applies once committed, while the writer is still held, so
    /// concurrent changes apply in the order they commit.
    ///
    /// # Errors
    /// Refusal, an unknown setting, a value it doesn't take or one that
    /// doesn't apply here, an apps node name that a route's Tailscale Service
    /// has, or storage errors.
    pub async fn set_setting(
        &self,
        author: impl Into<Author<'_>>,
        key: &str,
        value: Option<Value>,
    ) -> Result<Setting, StoreError> {
        let spec = SettingSpec::find(key)?;
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        author.actor.require_on(&mut tx, MANAGE, None).await?;
        let before = {
            let state = self.settings.borrow();
            state.layers.check(spec, value.as_ref())?;
            state.layers.view(spec).value
        };
        if spec.key == APPS_HOSTNAME {
            let name = value.clone().unwrap_or(spec.default_value());
            let name = serde_json::from_value(name).map_err(StoreError::corrupt)?;
            Self::check_apps_routes_on(&mut tx, &name).await?;
        }
        Self::store_setting_on(&mut tx, spec.key, value.as_ref()).await?;
        let change = if let Some(value) = &value {
            format!("setting {} changed from {before} to {value}", spec.key)
        } else {
            format!(
                "setting {} reset from {before} to its default {}",
                spec.key,
                spec.default_value()
            )
        };
        if spec.key == TELEMETRY_CONTAINERS && value == Some(Value::Bool(false)) {
            Self::clear_container_cursors_on(&mut tx).await?;
        }
        if spec.key == PushSettings::ENABLED && value != Some(Value::Bool(true)) {
            Self::retire_push_enrollment_on(&mut tx, None).await?;
        }
        let appended = author
            .record_on(&mut tx, 200, Some(&change), (None, None))
            .await?;
        let _writer = tx.commit_holding().await.map_err(StoreError::database)?;
        appended.committed();
        self.settings.send_modify(|state| {
            state.change(|layers| match value {
                Some(value) => {
                    layers.stored.insert(spec.key.to_owned(), value);
                }
                None => {
                    layers.stored.remove(spec.key);
                }
            });
        });
        Ok(self.settings.borrow().layers.view(spec))
    }
}

#[cfg(test)]
mod tests;
