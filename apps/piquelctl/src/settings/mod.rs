//! `settings`: the daemon's settings. Daemon settings, such as how long
//! history is kept, change while it runs; the host's settings only change
//! in its configuration file.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::{Console, reports::report},
};
use clap::Subcommand;
use piqueld_client::{
    Client,
    access::GlobalPermission,
    system::{HostConfiguration, Setting, SettingApplies},
};
use piqueld_core::settings::{SettingSpec, Values};
use std::collections::BTreeMap;

/// `piquelctl settings` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum SettingsCommand {
    /// List the host's settings, read-only, and every daemon setting with its
    /// value and where it comes from: its default, set with `settings set`,
    /// or pinned in the daemon's configuration file.
    ///
    /// Needs `system:read`, or `settings:manage`, which alone leaves the
    /// host's settings out. It is what `settings` alone shows.
    List,
    /// Send a heartbeat now and show the relay's confirmation. Requires
    /// active monitoring and `settings:manage`.
    TestHeartbeat,
    /// Show one daemon setting: its value, default, range and what it does.
    ///
    /// Needs `system:read` or `settings:manage`.
    Get {
        /// The setting's key, such as `retention.event_days`, as `settings
        /// list` shows it.
        key: String,
    },
    /// Change a daemon setting. It applies at once, without a restart, and
    /// the change is recorded in the audit trail.
    ///
    /// A setting the daemon's configuration file sets, or one that needs
    /// what the installation lacks, such as `build.unavailable` without a
    /// build machine, can't be changed. A change that interrupts something,
    /// such as renaming the apps node, asks first. Needs `settings:manage`.
    Set {
        /// The setting's key, such as `retention.event_days`.
        key: String,
        /// Its new value, as `settings get` says it takes: a whole number,
        /// `none` for no limit where the setting allows it, `true` or
        /// `false`, a name, or one of its choices, such as `local`.
        value: String,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
    /// Reset a daemon setting to its default, at once. A setting the
    /// daemon's configuration file sets can't be reset. A reset that
    /// interrupts something asks first.
    ///
    /// Needs `settings:manage`.
    Reset {
        /// The setting's key, such as `retention.event_days`.
        key: String,
        /// Skip the confirmation prompt.
        #[arg(long, short)]
        yes: bool,
    },
}

impl SettingsCommand {
    /// Runs a settings command; `None`, `settings` alone, lists them.
    pub(crate) async fn run(
        command: Option<&Self>,
        client: &Client,
        console: &mut Console,
    ) -> Result<()> {
        match command.unwrap_or(&Self::List) {
            Self::List => console.emit(&Self::list(client).await?),
            Self::TestHeartbeat => console.emit(&client.test_heartbeat().await?),
            Self::Get { key } => {
                let key = SettingSpec::find(key).map_or(key.as_str(), |spec| spec.key);
                let setting = client
                    .settings()
                    .await?
                    .into_iter()
                    .find(|setting| setting.key == key)
                    .ok_or_else(|| {
                        CliError::new(
                            ErrorKind::Input,
                            format!(
                                "no daemon setting is named {key:?}; `piquelctl settings list` lists them"
                            ),
                        )
                    })?;
                console.emit(&setting)
            }
            Self::Set { key, value, yes } => {
                let value = parse_value(key, value);
                Self::confirm(console, key, &display_value(&value), *yes).await?;
                console.emit(&client.put_setting(key, value).await?)
            }
            Self::Reset { key, yes } => {
                Self::confirm(console, key, "its default", *yes).await?;
                console.emit(&client.reset_setting(key).await?)
            }
        }
    }

    /// Asks before changing `key` to `to` when that interrupts something,
    /// saying what, unless `yes`.
    async fn confirm(console: &mut Console, key: &str, to: &str, yes: bool) -> Result<()> {
        match SettingSpec::find(key).ok().and_then(|spec| spec.interrupts) {
            Some(effect) => {
                console
                    .confirm(yes, &format!("Change {key} to {to}? {effect}"))
                    .await
            }
            None => Ok(()),
        }
    }

    /// The host's settings and the daemon settings, or without `system:read`
    /// only the daemon settings.
    async fn list(client: &Client) -> Result<HostConfiguration> {
        let grants = client.auth_me().await?.grants;
        if grants.has_global(GlobalPermission::SystemRead) {
            return Ok(client.system_configuration().await?);
        }
        Ok(HostConfiguration {
            groups: BTreeMap::new(),
            settings: client.settings().await?,
        })
    }
}

/// Reads the value of the setting `key` from the command line: a name is a
/// string, whatever it looks like. For other settings, `none` (or `null`) is
/// no limit, `true` and `false` themselves, a number itself, and anything
/// else a string, which the daemon checks against the setting.
///
/// ```text
/// "30"    -> 30, or "30" for a name
/// "none"  -> null
/// "false" -> false
/// "local" -> "local"
/// ```
fn parse_value(key: &str, value: &str) -> serde_json::Value {
    if SettingSpec::find(key).is_ok_and(|spec| spec.values == Values::DnsLabel) {
        return value.into();
    }
    match value {
        "none" | "null" => serde_json::Value::Null,
        "true" => serde_json::Value::Bool(true),
        "false" => serde_json::Value::Bool(false),
        value => value
            .parse::<u64>()
            .map_or_else(|_| value.into(), serde_json::Value::from),
    }
}

/// What `settings list` says beside a setting's value: where it comes
/// from, then the value the configuration file overrides, a restart an
/// editable setting's change needs, and what the installation lacks, where
/// they apply.
///
/// ```text
/// configuration file, overrides stored 4
/// changed, applies after a restart
/// default, applies only with a build machine
/// ```
pub(crate) fn notes(setting: &Setting) -> Vec<String> {
    let mut notes = vec![setting.source.label().to_owned()];
    if let Some(overridden) = &setting.overridden {
        notes.push(format!("overrides stored {}", display_value(overridden)));
    }
    if setting.editable && setting.applies == SettingApplies::OnRestart {
        notes.push(format!("applies {}", setting.applies.label()));
    }
    if let Some(needs) = &setting.needs {
        notes.push(format!("applies only with {needs}"));
    }
    notes
}

/// A setting's value as people read it: `none` for no limit.
pub(crate) fn display_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "none".into(),
        serde_json::Value::String(value) => value.clone(),
        value => value.to_string(),
    }
}

report!(Setting, self, out, {
    out.label(&self.key, display_value(&self.value))?;
    out.label("  Name", &self.label)?;
    out.label("  Source", self.source.label())?;
    if let Some(overridden) = &self.overridden {
        out.label(
            "  Overrides",
            format_args!(
                "{}, which applies again once the configuration file no longer sets it and the daemon restarts",
                display_value(overridden)
            ),
        )?;
    }
    out.label("  Default", display_value(&self.default))?;
    out.label("  Applies", self.applies.label())?;
    out.label("  Takes", &self.kind)?;
    if let Some(effect) = &self.interrupts {
        out.label("  Interrupts", effect)?;
    }
    if let Some(needs) = &self.needs {
        out.label("  Applies only with", needs)?;
    }
    for paragraph in self.description.lines() {
        out.line(format_args!("  {paragraph}"))?;
    }
    Ok(())
});

#[cfg(test)]
mod tests;
