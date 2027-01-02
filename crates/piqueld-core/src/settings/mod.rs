//! Daemon settings: the installation's policy, such as how long history is
//! kept, which the API, `piquelctl settings` and the dashboard change while
//! the daemon runs. The `settings!` macro below declares each setting once,
//! generating the section types the daemon reads ([`Settings`]) and
//! [`SETTINGS`], through which the API checks and applies values by key.
//! [`SettingLayers`] resolves them: the configuration file's value
//! ([`ConfiguredSettings`]), else the stored one, else the default.

use crate::api::{Pruning, Setting, SettingApplies, SettingKind, SettingSource};
use crate::build_machine::WhenUnavailable;
use crate::names::{AppsHostname, DNS_LABEL, is_label};
use crate::version::Channel;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use utoipa::ToSchema;

#[cfg(test)]
mod tests;

/// The values a setting takes, which [`SettingSpec::check`] checks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Values {
    /// A whole number in a range, or `null` where `nullable`, for no limit.
    Integer {
        /// The smallest.
        minimum: u64,
        /// The largest.
        maximum: u64,
        /// Whether `null` is a value.
        nullable: bool,
    },
    /// `true` or `false`.
    Boolean,
    /// One of these strings.
    Choice(&'static [&'static str]),
    /// A single DNS label.
    DnsLabel,
}

impl Values {
    /// These values within `minimum..=maximum`, for a declared range.
    const fn within(self, minimum: u64, maximum: Option<u64>) -> Self {
        match self {
            Self::Integer {
                maximum: whole,
                nullable,
                ..
            } => Self::Integer {
                minimum,
                maximum: match maximum {
                    Some(maximum) => maximum,
                    None => whole,
                },
                nullable,
            },
            other @ (Values::Boolean | Values::Choice(_) | Values::DnsLabel) => other,
        }
    }

    /// Whether `value` is one of these.
    fn contain(self, value: &Value) -> bool {
        match (self, value) {
            (Self::Integer { nullable, .. }, Value::Null) => nullable,
            (
                Self::Integer {
                    minimum, maximum, ..
                },
                Value::Number(number),
            ) => number
                .as_u64()
                .is_some_and(|number| (minimum..=maximum).contains(&number)),
            (Self::Boolean, Value::Bool(_)) => true,
            (Self::Choice(choices), Value::String(choice)) => choices.contains(&choice.as_str()),
            (Self::DnsLabel, Value::String(label)) => is_label(label, DNS_LABEL),
            _ => false,
        }
    }

    /// These values as the API reports them. The maximum of an integer
    /// bounded only by `u64` is left out: no one means to reach it.
    fn kind(self) -> SettingKind {
        match self {
            Self::Integer {
                minimum,
                maximum,
                nullable,
            } => SettingKind::Integer {
                minimum,
                maximum: (maximum < u64::MAX).then_some(maximum),
                nullable,
            },
            Self::Boolean => SettingKind::Boolean,
            Self::Choice(choices) => SettingKind::Choice {
                values: choices.iter().map(|&choice| choice.to_owned()).collect(),
            },
            Self::DnsLabel => SettingKind::DnsLabel,
        }
    }
}

/// A setting's value type: the values it takes, which a declared range
/// narrows, and their JSON form.
pub trait SettingType {
    /// Every value of the type.
    const VALUES: Values;
    /// The value as JSON.
    fn to_json(&self) -> Value;
}

/// Implements [`SettingType`] for unsigned integers, and their `Option`s,
/// whose `None` is written `null`.
macro_rules! setting_types {
    ($($type:ty),*) => {$(
        impl SettingType for $type {
            const VALUES: Values = Values::Integer {
                minimum: 0,
                maximum: <$type>::MAX as u64,
                nullable: false,
            };
            fn to_json(&self) -> Value {
                Value::from(*self)
            }
        }
        impl SettingType for Option<$type> {
            const VALUES: Values = Values::Integer {
                minimum: 0,
                maximum: <$type>::MAX as u64,
                nullable: true,
            };
            fn to_json(&self) -> Value {
                Value::from(*self)
            }
        }
    )*};
}
setting_types!(u8, u16, u32, u64);

impl SettingType for bool {
    const VALUES: Values = Values::Boolean;
    fn to_json(&self) -> Value {
        Value::Bool(*self)
    }
}

impl SettingType for WhenUnavailable {
    const VALUES: Values = Values::Choice(&["fail", "local"]);
    fn to_json(&self) -> Value {
        Value::from(match self {
            Self::Fail => "fail",
            Self::Local => "local",
        })
    }
}

impl SettingType for Channel {
    const VALUES: Values = Values::Choice(&["stable", "nightly"]);
    fn to_json(&self) -> Value {
        Value::from(self.as_str())
    }
}

impl SettingType for AppsHostname {
    const VALUES: Values = Values::DnsLabel;
    fn to_json(&self) -> Value {
        Value::from(self.as_str())
    }
}

/// What a setting needs of the installation to apply. Without it, the API
/// refuses to change the setting.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Requirement {
    /// A connected or configured build machine.
    BuildMachine,
}

impl Requirement {
    /// Every requirement.
    pub const ALL: [Self; 1] = [Self::BuildMachine];
}

impl std::fmt::Display for Requirement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BuildMachine => "a build machine",
        })
    }
}

/// A setting's values: its type's, within its declared range, if any.
macro_rules! values {
    ($type:ty) => {
        <$type as SettingType>::VALUES
    };
    ($type:ty, $min:tt) => {
        <$type as SettingType>::VALUES.within($min, None)
    };
    ($type:ty, $min:tt, $max:tt) => {
        <$type as SettingType>::VALUES.within($min, Some($max))
    };
}

/// When a change to a setting applies: at once, unless it declares
/// `applies OnRestart`.
macro_rules! applies {
    () => {
        SettingApplies::Live
    };
    ($applies:ident) => {
        SettingApplies::$applies
    };
}

/// A setting's requirement, if it declares one.
macro_rules! requirement {
    () => {
        None
    };
    ($requirement:ident) => {
        Some(Requirement::$requirement)
    };
}

/// What a setting declares it keeps, with `keeps history` or
/// `keeps images`, if anything.
macro_rules! keeps {
    () => {
        None
    };
    (history) => {
        Some(Pruning::History)
    };
    (images) => {
        Some(Pruning::Images)
    };
}

/// What changing a setting interrupts, if it declares it.
macro_rules! interrupts {
    () => {
        None
    };
    ($effect:literal) => {
        Some($effect)
    };
}

/// Declares every daemon setting, grouped in sections, whose keys are
/// `section.field`:
///
/// ```text
/// /// The section's description.
/// section("Title") SectionType {
///     /// The setting's description.
///     field("Label"): type = default, key SECTION_FIELD, from min to max, needs Requirement,
///         keeps history, applies OnRestart, interrupts "What a change interrupts.";
/// }
/// ```
///
/// `key` declares a public constant of the given name, holding the setting's
/// key. An integer's range is optional, and may be open (`at least 1`); a
/// bound beyond `i32` needs a suffix, such as `_u64`. `needs` names a
/// [`Requirement`]. `keeps history` or `keeps images` marks a setting whose
/// lower value deletes what a higher one kept (see [`Pruning`]). `applies
/// OnRestart` marks one the daemon reads only when it starts. `interrupts`
/// says what a change interrupts, to confirm first. The type implements
/// [`SettingType`].
macro_rules! settings {
    ($(
        $(#[doc = $section_doc:literal])*
        $section:ident($title:literal) $Section:ident {
            $(
                $(#[doc = $doc:literal])*
                $field:ident($label:literal): $type:ty = $default:expr
                    $(, key $key:ident)?
                    $(, from $min:tt to $max:tt)? $(, at least $least:tt)?
                    $(, needs $requirement:ident)? $(, keeps $kept:ident)?
                    $(, applies $applies:ident)? $(, interrupts $effect:literal)?;
            )*
        }
    )*) => {
        $(
            $(#[doc = $section_doc])*
            #[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
            #[serde(default, deny_unknown_fields)]
            pub struct $Section {
                $(
                    $(#[doc = $doc])*
                    $(#[schema(minimum = $min, maximum = $max)])?
                    $(#[schema(minimum = $least)])?
                    pub $field: $type,
                )*
            }

            impl Default for $Section {
                fn default() -> Self {
                    Self { $($field: $default,)* }
                }
            }
        )*

        $($($(
            #[doc = concat!("The key of the setting `", stringify!($section), ".", stringify!($field), "`.")]
            pub const $key: &str = concat!(stringify!($section), ".", stringify!($field));
        )?)*)*

        /// Every daemon setting's value, by section. The configuration
        /// file's `[settings]` table pins the daemon settings it sets; one
        /// it omits takes the value set through the API, else the default
        /// listed here.
        #[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
        #[serde(deny_unknown_fields)]
        pub struct Settings {
            $(
                $(#[doc = $section_doc])*
                #[serde(default)]
                pub $section: $Section,
            )*
        }

        /// Every daemon setting, in declaration order.
        pub const SETTINGS: &[SettingSpec] = &[$($(
            SettingSpec {
                key: concat!(stringify!($section), ".", stringify!($field)),
                section: $title,
                label: $label,
                doc: concat!($($doc, "\n",)*),
                values: values!($type $(, $min, $max)? $(, $least)?),
                requires: requirement!($($requirement)?),
                prunes: keeps!($($kept)?),
                applies: applies!($($applies)?),
                interrupts: interrupts!($($effect)?),
                value: |settings| settings.$section.$field.to_json(),
                apply: |settings, value| {
                    settings.$section.$field = serde_json::from_value(value.clone())?;
                    Ok(())
                },
            },
        )*)*];
    };
}

settings! {
    /// Checks for newer piqueld builds, on the release channel's feed under
    /// `updates.feed_url` in the configuration file.
    updates("Updates") UpdatesSettings {
        /// Check the release channel for a newer build every
        /// `check_interval_minutes` minutes, and at once when an `updates`
        /// setting changes. The first check to find one notifies the
        /// `update_available` category.
        check("Check for updates"): bool = true;
        /// Minutes between checks of the release channel while `check` is on.
        /// After a failed check, the next comes after ten minutes, doubling
        /// with each failure in a row, and never later than this.
        check_interval_minutes("Check interval (minutes)"): u32 = 60, from 1 to 10_080;
        /// The release channel to follow: `stable`, the versions maintainers
        /// release, or `nightly`, a build of `main` every night. It starts as
        /// the channel this build was published on, else `stable`.
        channel("Release channel"): Channel = Channel::default(), key UPDATES_CHANNEL;
    }

    /// Registration with the push relay, `[push] relay_url` in the
    /// configuration file, which alerts phones. It is off by default.
    push("Push relay") PushSettings {
        /// Register this installation with the push relay, so its users can
        /// let their phones receive alerts. Registering sends nothing about the
        /// installation; the relay assigns it a random ID and secret. Turning
        /// this off removes the registration and every phone's subscription
        /// with it; turning it on again registers a new installation.
        enabled("Register with the push relay"): bool = false;
        /// Check in with the registered relay every minute. It alerts phones
        /// with system access when check-ins stop and again when they resume.
        /// Turning this off keeps event alerts.
        heartbeat("Send daemon heartbeats"): bool = false, key PUSH_HEARTBEAT;
        /// Stop check-ins and disarm the relay until you turn this off.
        heartbeat_paused("Pause heartbeats"): bool = false, key PUSH_HEARTBEAT_PAUSED;
        /// How many consecutive one-minute check-ins the daemon can miss
        /// before the relay alerts phones.
        heartbeat_misses("Misses before alerting"): u8 = 3, key PUSH_HEARTBEAT_MISSES, from 2 to 60;
    }

    /// API token and agent lifetimes.
    auth("Authentication") AuthSettings {
        /// The longest lifetime, in days, of new API tokens. When unset, tokens
        /// may have any lifetime, including none. Existing tokens keep theirs.
        max_token_days("Longest token lifetime (days)"): Option<u32> = None, at least 1;
        /// The longest lifetime, in days, of new agents. Agents always expire.
        /// Existing agents keep theirs.
        max_agent_days("Longest agent lifetime (days)"): u32 = 30, from 1 to 365;
    }

    /// How long history is kept. `0` keeps it forever.
    retention("History") RetentionConfig {
        /// Days finished operations are kept; `0` keeps them forever. Older ones
        /// are removed during reconciliation, except each environment's latest
        /// operation and those in its deployment history or with job cleanup
        /// pending.
        finished_operation_days("Finished operations (days)"): u64 = 10, keeps history;
        /// Days each environment's deployment history is kept; `0` keeps it
        /// forever. A deployment is removed once it is older than this and
        /// beyond the newest `deployments_per_environment`, never while its
        /// environment still needs it. Unless either setting is `0`, a preview
        /// keeps only its current, latest and latest successful deployments,
        /// and drops the others an hour after they finish.
        deployment_days("Deployment history (days)"): u64 = 90, keeps history;
        /// Deployments each environment keeps however old they are, previews
        /// excepted; `0` keeps every deployment, release and build record, as
        /// for `deployment_days`.
        deployments_per_environment("Deployments per environment"): u32 = 50, keeps history;
        /// Days application events are kept; `0` keeps them forever. Deleting an
        /// application also removes its events.
        event_days("Application events (days)"): u64 = 90, keeps history;
        /// Days events not tied to an application, such as those about shared
        /// infrastructure, are kept; `0` keeps them forever.
        daemon_event_days("Daemon events (days)"): u64 = 90, keeps history;
        /// Days the audit trail of API requests is kept; `0` keeps it forever.
        audit_days("Audit trail (days)"): u64 = 365, keeps history;
        /// Days each environment's traffic counts are kept; `0` keeps them
        /// forever. Deleting an environment also removes its counts.
        traffic_days("Traffic counts (days)"): u64 = 90, keeps history;
    }

    /// How much output of each build is kept, and for how long. Builds
    /// themselves are listed until deployment history pruning removes their
    /// operation.
    build_history("Build output") BuildHistoryConfig {
        /// The most output kept per build, in bytes. Output within it is kept
        /// whole. Of longer output, a build keeps the first half and the end,
        /// with a note of how many bytes it left out between them when the note
        /// fits.
        log_max_bytes("Output kept per build (bytes)"): u32 = 4 * 1024 * 1024, from 1 to 67_108_864;
        /// Days a build's output is kept after it finishes. The build stays
        /// listed, marked as expired.
        log_retention_days("Output kept (days)"): u32 = 30, from 1 to 3650, keeps history;
    }

    /// Where images build, and how many at once.
    build("Builds") BuildSettings {
        /// How many images build at once, on this host or the build machine.
        /// Further builds wait, environments' before previews', and the wait
        /// counts against `reconciliation.prepare_timeout_seconds`. Each build
        /// at once needs its own CPU, memory and disk, so raise it only as far
        /// as the builder can take. A change applies to the builds that start
        /// next: running builds finish, even beyond a lowered limit. The
        /// configuration file can pin it under `[settings.build]` or as
        /// `parallel` under `[build]`, but not both.
        parallel("Builds at once"): u8 = 1, key BUILD_PARALLEL, from 1 to 255;
        /// What happens when Buildx cannot register the saved build machine
        /// or the `BuildKit` node or registry fails its check. The default,
        /// `fail`, fails deployments that need a build with `builder_unavailable`.
        /// With `local`, builds run on this host's Docker Engine and compete
        /// with the applications it runs.
        unavailable("While the build machine is unavailable"): WhenUnavailable
            = WhenUnavailable::Fail, needs BuildMachine;
    }

    /// Cleanup of the images this installation builds. Cleanup keeps what every
    /// environment and preview runs or is deploying, and removes the rest. It
    /// never removes pulled images, images built by hand, or images other
    /// installations built on the same Docker Engine. With a build machine, it
    /// also deletes from the build registry the images this host's builds pushed
    /// that no deployment it keeps there uses.
    images("Images") ImagesConfig {
        /// How many of each environment's latest successful deployments also
        /// keep their images, so their releases can be deployed again.
        keep_deployments("Deployments kept per environment"): u32 = 3, keeps images;
        /// How many of each environment's latest successful deployments keep
        /// their images in the build registry, `build.repository`: never fewer
        /// than `keep_deployments`. Without a build machine, it does nothing.
        registry_keep_deployments("Deployments kept in the registry"): u32 = 10, keeps images;
        /// Seconds between cleanups. Cleanup also runs after each operation.
        cleanup_interval_seconds("Cleanup interval (seconds)"): u64 = 3600, from 1 to 86_400;
    }

    /// How many previews may exist, and what each preview service may use.
    ///
    /// Counts are checked when a preview is created, so lowering one below the
    /// current count keeps every existing preview running and only refuses new
    /// ones. Resource bounds apply when a preview's manifest is rendered, so a
    /// preview picks up changed bounds on its next deployment. Environments are
    /// never bounded.
    previews("Previews") PreviewLimits {
        /// Previews one application may have; creating more fails with
        /// `preview_limit_reached`. `0` refuses every new preview.
        max_per_application("Previews per application"): u32 = 10;
        /// Previews the whole installation may have; creating more fails with
        /// `preview_limit_reached`. `0` refuses every new preview.
        max_total("Previews in total"): u32 = 30;
        /// CPU limit, in millicores, of preview services that set none.
        default_cpu_millis("Default CPU (millicores)"): u32 = 500, from 1 to 1_048_576;
        /// Memory limit, in bytes, of preview services that set none.
        default_memory_bytes("Default memory (bytes)"): u64 = 512 * 1024 * 1024,
            from 1 to 9_223_372_036_854_775_807_u64;
        /// Most replicas a preview service runs; manifests asking for more are
        /// capped with a warning.
        max_replicas("Replicas per service"): u16 = 1, from 1 to 100;
    }

    /// How applications' routes are served. Public and private traffic are
    /// independent: piqueld runs its gateway while either is on.
    ingress("Ingress") IngressSettings {
        /// Serve public routes, and the webhook and MCP hostnames, on the
        /// host's ports 80 and 443, or through the selected Cloudflare Tunnel,
        /// which keeps those ports closed. Turning this off stops public routes
        /// and closes the ports; a saved tunnel stays for later. Formerly
        /// `ingress.enabled`.
        public("Public traffic"): bool = false, key INGRESS_PUBLIC;
        /// Serve private routes, and the private dashboard hostname, on your
        /// tailnet through the apps node, whether or not public traffic is on.
        /// Turning this off stops private routes and removes Tailscale Services
        /// managed by this installation. Formerly `ingress.private_enabled`.
        private("Private traffic"): bool = false, key INGRESS_PRIVATE;
        /// The apps node's name on your tailnet, a single DNS label, which
        /// becomes `<name>.<tailnet>.ts.net`. It must differ from the names
        /// of the dashboard node and of every private route's Tailscale
        /// Service, even while private traffic is off. Renaming restarts the
        /// apps node: private routes, and a dashboard on a private hostname,
        /// stop for a few seconds, then answer at the same addresses. The
        /// node keeps its login. If another device already has the name,
        /// Tailscale adds a number to it. The configuration file can pin it
        /// under `[settings.ingress]` or as `hostname` under
        /// `[ingress.private]`, but not both.
        apps_hostname("Apps node name"): AppsHostname = AppsHostname::default(), key APPS_HOSTNAME,
            interrupts "Renaming restarts the apps node: private routes, and a dashboard on a private hostname, stop for a few seconds. They keep their addresses, and the node keeps its login.";
        /// Count the requests each route serves, for each environment's
        /// traffic page, while public or private traffic is on. piqueld stores
        /// hourly totals, not the requests themselves or visitors' addresses.
        traffic("Count traffic"): bool = true;
    }

    /// How often piqueld checks that Docker matches what is deployed, and how
    /// long a deployment may take.
    reconciliation("Reconciliation") ReconciliationConfig {
        /// Seconds between full scans for drift between Docker and what is
        /// deployed.
        scan_interval_seconds("Scan interval (seconds)"): u64 = 60, from 1 to 86_400;
        /// Seconds a deployment may take to prepare: fetching its manifest,
        /// resolving images and building them, including the time spent waiting
        /// for a build slot.
        prepare_timeout_seconds("Preparation timeout (seconds)"): u64 = 300, from 1 to 86_400;
        /// Seconds a deployment may wait without any service converging. It
        /// restarts each time a service converges, so each link of a startup
        /// dependency chain gets the full timeout.
        convergence_timeout_seconds("Convergence timeout (seconds)"): u64 = 120, from 1 to 86_400;
    }

    /// The Git checkouts deployments read manifests from and build sources
    /// in, under `<data_dir>/checkouts`.
    checkouts("Git checkouts") CheckoutsSettings {
        /// The most bytes all finished checkouts may take together, including
        /// history and working trees. Up to four downloads can use extra space.
        /// Each keeps a cap of one quarter of the limit in effect when it
        /// started, even if you lower the limit. A checkout waits for room
        /// beside the others. Lowering the limit keeps held checkouts but
        /// refuses any waiting checkout larger than the new limit. Local
        /// snapshots must also fit within the limit. The configuration file can
        /// pin it under `[settings.checkouts]` or as `max_bytes` under
        /// `[checkouts]`, but not both.
        max_bytes("Largest total checkouts (bytes)"): u64 = 4 * 1024 * 1024 * 1024,
            key CHECKOUTS_MAX_BYTES, at least 1;
    }

    /// Uploads of local worktrees by `piquelctl preview deploy --local`.
    snapshots("Local snapshots") SnapshotsConfig {
        /// The largest Git bundle one upload may carry, in bytes. Larger uploads
        /// fail with `snapshot_too_large`.
        max_upload_bytes("Largest upload (bytes)"): u64 = 256 * 1024 * 1024, at least 1;
    }

    /// What piqueld exports along with its own traces, metrics and logs.
    telemetry("Telemetry") TelemetrySettings {
        /// Also export the output and resource usage of every container
        /// piqueld runs, to the collector and to granted receiving services. A
        /// receiving service's own output goes only to the collector. A change
        /// applies within seconds; turned off, export forgets where it stopped
        /// reading, so turning it on again starts from the present. The
        /// configuration file can pin it under `[settings.telemetry]` or as
        /// `containers` under `[telemetry]`, but not both.
        containers("Export containers' output and usage"): bool = true, key TELEMETRY_CONTAINERS;
    }
}

impl PushSettings {
    /// The alert threshold, or `None` if registration or monitoring is off
    /// or monitoring is paused.
    #[must_use]
    pub const fn heartbeat_threshold(&self) -> Option<u8> {
        if self.enabled && self.heartbeat && !self.heartbeat_paused {
            Some(self.heartbeat_misses)
        } else {
            None
        }
    }

    /// The key of [`Self::enabled`].
    pub const ENABLED: &str = "push.enabled";
}

/// The former keys of renamed settings, each with its key now.
pub(crate) const RENAMED: &[(&str, &str)] = &[
    ("ingress.enabled", INGRESS_PUBLIC),
    ("ingress.private_enabled", INGRESS_PRIVATE),
];

/// One daemon setting, as the `settings!` macro declares it.
#[derive(Debug)]
pub struct SettingSpec {
    /// Its key, `section.field`, as the API and `piquelctl settings` name it.
    pub key: &'static str,
    /// The title of its section.
    pub section: &'static str,
    /// A short name for forms and tables.
    pub label: &'static str,
    /// Its doc comment, one source line per line.
    doc: &'static str,
    /// The values it takes.
    pub values: Values,
    /// What it needs of the installation to apply, if anything.
    pub requires: Option<Requirement>,
    /// What it keeps, if a lower value deletes what a higher one kept.
    pub prunes: Option<Pruning>,
    /// When a change applies.
    pub applies: SettingApplies,
    /// What a change interrupts, if anything.
    pub interrupts: Option<&'static str>,
    /// Reads its value.
    value: fn(&Settings) -> Value,
    /// Sets its value, already [`Self::check`]ed.
    apply: fn(&mut Settings, &Value) -> Result<(), serde_json::Error>,
}

/// Why a setting can't take a value.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SettingError {
    /// No setting has this key.
    #[error("no daemon setting is named {0:?}")]
    Unknown(String),
    /// No section of settings has this name.
    #[error("no section of daemon settings is named {0:?}")]
    UnknownSection(String),
    /// The installation lacks what the setting needs, so it doesn't apply.
    #[error("{key} applies only with {needs}")]
    Unavailable {
        /// The setting.
        key: &'static str,
        /// What it needs.
        needs: Requirement,
    },
    /// The configuration file pins the setting in two places: under
    /// `[settings]` and at its path outside it.
    #[error("{key} is set both under [settings] and as {legacy}: keep one")]
    PinnedTwice {
        /// The setting.
        key: &'static str,
        /// Its place in the configuration file outside `[settings]`, as its
        /// table and field, such as `[ingress.private] enabled`.
        legacy: &'static str,
    },
    /// The configuration file pins the setting.
    #[error(
        "{0} is set in the daemon's configuration file: change it there, then restart the daemon"
    )]
    Configured(&'static str),
    /// The value is out of the setting's range, or of the wrong type.
    #[error("{key} must be {expected}")]
    Invalid {
        /// The setting.
        key: &'static str,
        /// What it takes, such as `an integer from 1 to 86400`.
        expected: String,
    },
}

impl SettingSpec {
    /// The setting named `key`. A renamed setting's former key also finds it.
    ///
    /// # Errors
    /// [`SettingError::Unknown`] when no setting has this key.
    pub fn find(key: &str) -> Result<&'static Self, SettingError> {
        let key = RENAMED
            .iter()
            .find_map(|&(former, now)| (former == key).then_some(now))
            .unwrap_or(key);
        SETTINGS
            .iter()
            .find(|spec| spec.key == key)
            .ok_or_else(|| SettingError::Unknown(key.to_owned()))
    }

    /// Its description: its doc comment as prose, a paragraph per line.
    #[must_use]
    pub(crate) fn description(&self) -> String {
        self.doc
            .split("\n\n")
            .map(|paragraph| paragraph.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The values it takes, as the API reports them.
    #[must_use]
    pub(crate) fn kind(&self) -> SettingKind {
        self.values.kind()
    }

    /// Its default value.
    #[must_use]
    pub fn default_value(&self) -> Value {
        self.value_in(&Settings::default())
    }

    /// Its value in `settings`.
    #[must_use]
    pub fn value_in(&self, settings: &Settings) -> Value {
        (self.value)(settings)
    }

    /// Checks that `value` is one this setting takes.
    ///
    /// # Errors
    /// [`SettingError::Invalid`], saying what it takes.
    pub fn check(&self, value: &Value) -> Result<(), SettingError> {
        if self.values.contain(value) {
            return Ok(());
        }
        Err(SettingError::Invalid {
            key: self.key,
            expected: self.kind().to_string(),
        })
    }

    /// Checks `value`, then sets it in `settings`.
    fn apply(&self, settings: &mut Settings, value: &Value) -> Result<(), SettingError> {
        self.check(value)?;
        (self.apply)(settings, value).map_err(|error| SettingError::Invalid {
            key: self.key,
            expected: format!("{}, of its type: {error}", self.kind()),
        })
    }
}

/// The daemon settings the configuration file pins, by key, which the API
/// can't change. The file's `[settings]` table holds them as the keys name
/// them: a table per section, such as `[settings.retention]`, with
/// `finished_operation_days = 30` in it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ConfiguredSettings(BTreeMap<String, BTreeMap<String, Value>>);

impl From<BTreeMap<String, BTreeMap<String, Value>>> for ConfiguredSettings {
    /// The values by section, then by field, as the file writes them:
    /// [`Self::NONE`] is `null` for a setting that takes it.
    fn from(mut sections: BTreeMap<String, BTreeMap<String, Value>>) -> Self {
        for (section, field) in Self::nullable() {
            if let Some(value) = sections
                .get_mut(section)
                .and_then(|fields| fields.get_mut(field))
                .filter(|value| **value == Self::NONE)
            {
                *value = Value::Null;
            }
        }
        Self(sections)
    }
}

impl ConfiguredSettings {
    /// How the configuration file, which has no `null`, writes no limit.
    const NONE: &str = "none";

    /// The section and field of each setting that takes `null`.
    fn nullable() -> impl Iterator<Item = (&'static str, &'static str)> {
        SETTINGS
            .iter()
            .filter(|spec| spec.values.contain(&Value::Null))
            .filter_map(|spec| spec.key.split_once('.'))
    }

    /// Makes `schema`, a standalone JSON Schema with a definition of
    /// [`Settings`], accept what the configuration file writes for no limit,
    /// `"none"`, in place of `null`, and say how that differs from omitting
    /// the setting.
    pub fn write_null_as_none(schema: &mut Value) {
        let definitions = &mut schema["definitions"];
        for (section, field) in Self::nullable() {
            let section = definitions["Settings"]["properties"][section]["$ref"]
                .as_str()
                .and_then(|reference| reference.strip_prefix("#/definitions/"))
                .map(str::to_owned);
            let Some(Value::Object(property)) =
                section.map(|section| &mut definitions[section]["properties"][field])
            else {
                continue;
            };
            let mut number = serde_json::Map::from_iter([("type".to_owned(), "integer".into())]);
            for keyword in ["format", "minimum", "maximum"] {
                number.extend(property.remove_entry(keyword));
            }
            property.remove("type");
            property.remove("default");
            if let Some(Value::String(description)) = property.get_mut("description") {
                description.push_str(
                    " Write `\"none\"` to unset it here: leaving it out keeps the limit set through the API.",
                );
            }
            property.insert("oneOf".into(), json!([number, { "const": Self::NONE }]));
        }
    }

    /// Pins `key`, `section.field`, to `value` when it is set at `legacy`,
    /// the setting's place in the configuration file outside `[settings]`,
    /// such as `[ingress.private] enabled` for `ingress.private`.
    /// `None`, an omitted value, pins nothing.
    ///
    /// # Errors
    /// [`SettingError::PinnedTwice`] when `[settings]` also sets `key`.
    pub fn pin_legacy(
        &mut self,
        key: &'static str,
        legacy: &'static str,
        value: Option<Value>,
    ) -> Result<(), SettingError> {
        let (Some(value), Some((section, field))) = (value, key.split_once('.')) else {
            return Ok(());
        };
        let fields = self.0.entry(section.into()).or_default();
        if fields.insert(field.into(), value).is_some() {
            return Err(SettingError::PinnedTwice { key, legacy });
        }
        Ok(())
    }

    /// Removes the value set for `key`, `section.field`, and returns it.
    pub fn take(&mut self, key: &str) -> Option<Value> {
        let (section, field) = key.split_once('.')?;
        self.0.get_mut(section)?.remove(field)
    }

    /// Sets `key`, `section.field`, to `value`, replacing any value set.
    pub fn set(&mut self, key: &str, value: Value) {
        if let Some((section, field)) = key.split_once('.') {
            self.0
                .entry(section.into())
                .or_default()
                .insert(field.into(), value);
        }
    }

    /// Whether the configuration file sets this key, even to false.
    #[must_use]
    pub fn pins(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Whether the configuration pins this switch on.
    #[must_use]
    pub fn enabled(&self, key: &str) -> bool {
        self.get(key).and_then(Value::as_bool) == Some(true)
    }

    /// The value set for `key`, `section.field`, if any.
    fn get(&self, key: &str) -> Option<&Value> {
        let (section, field) = key.split_once('.')?;
        self.0.get(section)?.get(field)
    }

    /// Checks each section and value as the API checks a change, on an
    /// installation that meets `met`.
    ///
    /// # Errors
    /// The first [`SettingError`]: no section or setting has its name, the
    /// setting doesn't take the value, or it needs what the installation
    /// lacks.
    pub fn check(&self, met: &BTreeSet<Requirement>) -> Result<(), SettingError> {
        let layers = SettingLayers {
            met: met.clone(),
            ..SettingLayers::default()
        };
        for (section, fields) in &self.0 {
            if !SETTINGS.iter().any(|spec| {
                spec.key
                    .split_once('.')
                    .is_some_and(|(name, _)| name == section)
            }) {
                return Err(SettingError::UnknownSection(section.clone()));
            }
            for (field, value) in fields {
                let spec = SettingSpec::find(&format!("{section}.{field}"))?;
                layers.check(spec, Some(value))?;
            }
        }
        Ok(())
    }
}

/// Where the effective settings come from: the values the configuration
/// file sets, over those set through the API, which the store keeps, over
/// the defaults.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SettingLayers {
    /// The values the configuration file sets, which the API can't change.
    /// A value stored through the API under one of their keys stays stored,
    /// and applies again once the file no longer sets it.
    pub configured: ConfiguredSettings,
    /// The values set through the API, by key. A value this version doesn't
    /// take, such as one a newer version stored before a downgrade, is
    /// ignored.
    pub stored: BTreeMap<String, Value>,
    /// The requirements the installation meets; settings needing another
    /// can't be changed.
    pub met: BTreeSet<Requirement>,
}

impl SettingLayers {
    /// Where `spec`'s effective value comes from, and that value: the first
    /// layer setting a value the setting takes.
    fn layer(&self, spec: &SettingSpec) -> (SettingSource, Value) {
        [
            (SettingSource::Configured, self.configured.get(spec.key)),
            (SettingSource::Changed, self.stored.get(spec.key)),
        ]
        .into_iter()
        .find_map(|(source, value)| {
            value
                .filter(|value| spec.check(value).is_ok())
                .map(|value| (source, value.clone()))
        })
        .unwrap_or_else(|| (SettingSource::Default, spec.default_value()))
    }

    /// The effective settings: each value the configuration file sets,
    /// else the one set through the API, else the default.
    #[must_use]
    pub fn effective(&self) -> Settings {
        let mut settings = Settings::default();
        for spec in SETTINGS {
            let (_, value) = self.layer(spec);
            let applied = spec.apply(&mut settings, &value);
            debug_assert!(applied.is_ok(), "{}: {applied:?}", spec.key);
        }
        settings
    }

    /// What `spec` needs that the installation lacks, if anything.
    fn unmet(&self, spec: &SettingSpec) -> Option<Requirement> {
        spec.requires.filter(|needs| !self.met.contains(needs))
    }

    /// Checks that `value` may replace `spec`'s, or reset it when `None`:
    /// the configuration file doesn't set it, and the setting takes the
    /// value, and applies here, unless it is reset, which a value stored
    /// before its requirement went needs.
    ///
    /// # Errors
    /// [`SettingError::Configured`], [`SettingError::Unavailable`] or
    /// [`SettingError::Invalid`].
    pub fn check(&self, spec: &SettingSpec, value: Option<&Value>) -> Result<(), SettingError> {
        if self.configured.get(spec.key).is_some() {
            return Err(SettingError::Configured(spec.key));
        }
        if let Some(needs) = self.unmet(spec).filter(|_| value.is_some()) {
            return Err(SettingError::Unavailable {
                key: spec.key,
                needs,
            });
        }
        value.map_or(Ok(()), |value| spec.check(value))
    }

    /// `spec` as the API reports it.
    #[must_use]
    pub fn view(&self, spec: &SettingSpec) -> Setting {
        let (source, value) = self.layer(spec);
        let configured = source == SettingSource::Configured;
        Setting {
            key: spec.key.to_owned(),
            section: spec.section.to_owned(),
            label: spec.label.to_owned(),
            description: spec.description(),
            value,
            default: spec.default_value(),
            source,
            overridden: self
                .stored
                .get(spec.key)
                .filter(|stored| configured && spec.check(stored).is_ok())
                .cloned(),
            editable: !configured && self.unmet(spec).is_none(),
            applies: spec.applies,
            kind: spec.kind(),
            needs: self.unmet(spec).map(|needs| needs.to_string()),
            prunes: spec.prunes,
            interrupts: spec.interrupts.map(str::to_owned),
        }
    }

    /// Moves each value stored under a setting's former key to its key now,
    /// unless a value is already stored there, and returns the former keys
    /// moved. `ingress.private_enabled` is removed instead, leaving
    /// `ingress.private` at its default, unless `ingress.enabled` was pinned
    /// or stored on.
    pub fn upgrade_renamed(&mut self) -> Vec<&'static str> {
        let on = Some(&Value::Bool(true));
        let public =
            self.configured.get(INGRESS_PUBLIC) == on || self.stored.get("ingress.enabled") == on;
        let mut moved = Vec::new();
        for &(former, now) in RENAMED {
            let Some(value) = self.stored.remove(former) else {
                continue;
            };
            if public || former != "ingress.private_enabled" {
                self.stored.entry(now.to_owned()).or_insert(value);
            }
            moved.push(former);
        }
        moved
    }

    /// Every setting as the API reports it, in declaration order.
    #[must_use]
    pub fn views(&self) -> Vec<Setting> {
        SETTINGS.iter().map(|spec| self.view(spec)).collect()
    }
}

impl IngressSettings {
    /// Whether the gateway runs: while public or private traffic is on.
    #[must_use]
    pub const fn serves(&self) -> bool {
        self.public || self.private
    }
}

impl BuildSettings {
    /// How many images build at once, never fewer than one.
    #[must_use]
    pub const fn parallel(&self) -> std::num::NonZeroU8 {
        match std::num::NonZeroU8::new(self.parallel) {
            Some(parallel) => parallel,
            None => std::num::NonZeroU8::MIN,
        }
    }
}

impl CheckoutsSettings {
    /// The most bytes all checkouts may take at once, never fewer than one.
    #[must_use]
    pub const fn max_bytes(&self) -> std::num::NonZeroU64 {
        match std::num::NonZeroU64::new(self.max_bytes) {
            Some(max_bytes) => max_bytes,
            None => std::num::NonZeroU64::MIN,
        }
    }
}

impl ReconciliationConfig {
    /// The time between full scans.
    #[must_use]
    pub const fn scan_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.scan_interval_seconds)
    }

    /// How long a deployment may take to prepare.
    #[must_use]
    pub const fn prepare_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.prepare_timeout_seconds)
    }

    /// How long a deployment may wait without a service converging.
    #[must_use]
    pub const fn convergence_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.convergence_timeout_seconds)
    }
}
