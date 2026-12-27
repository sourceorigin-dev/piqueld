//! Whether this installation's release channel has a newer build.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::names::{compared_as_string, string_enum};
use crate::version::{Feed, Version};

string_enum! {
    /// How piqueld was installed, which decides how to update it.
    pub enum InstallMethod {
        /// From a Nix package, such as the NixOS module's: update the flake
        /// input, then rebuild.
        Nix => "nix",
        /// Where piqueld's updater installs builds: hosts the install script
        /// set up, and NixOS's managed mode. It updates from piqueld.
        Script => "script",
        /// Some other way, such as `cargo install`.
        Other => "other",
    }
}
compared_as_string!(InstallMethod);

/// The channel an installation follows, and whether it has a newer build
/// than the running daemon. piqueld never updates on its own: updating is the
/// operator's choice, by [`InstallMethod`].
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct UpdateStatus {
    /// The running daemon's version.
    pub current: Version,
    /// The [`Channel`](crate::version::Channel) it follows: the daemon
    /// setting `updates.channel`.
    pub channel: String,
    /// Whether it checks its channel for newer builds: the daemon setting
    /// `updates.check`.
    pub checks: bool,
    /// Minutes between its checks: the daemon setting
    /// `updates.check_interval_minutes`. Daemons that predate the setting
    /// leave it out, and it reads as 360, the six hours they check at.
    #[serde(default = "UpdateStatus::predating_check_interval")]
    pub check_interval_minutes: u32,
    /// The [`InstallMethod`], which decides how to update.
    pub install: String,
    /// The channel's newest build, as of the last check that reached its
    /// feed; absent before one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<Feed>,
    /// Changes on this channel since the running build through `latest`,
    /// newest first. Empty when up to date or when notes are unavailable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub release_notes: Vec<ReleaseNotes>,
    /// Whether `latest` is newer than the running daemon.
    pub available: bool,
    /// When the channel was last checked, in Unix milliseconds; absent before
    /// the first check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at_ms: Option<i64>,
    /// Why the last check failed; absent when it succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The build `piqueld update rollback` returns to, on a host the install
    /// script set up or with NixOS's managed updates, where it is `package`,
    /// the module's package, after the first update; absent elsewhere, and
    /// before an update.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    /// The latest update, rollback or restore on this host, as the updater
    /// records it; absent before one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<UpdateRun>,
    /// The database's pre-migration backups, newest first, which a restore
    /// returns to.
    #[serde(default)]
    pub backups: Vec<DatabaseBackup>,
    /// The backup a rollback to `previous` restores, as a build newer than
    /// `previous` took it before updating the database, which `previous` can't read;
    /// absent when a rollback needs none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_restores: Option<String>,
}

/// One build's release notes from the channel history.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct ReleaseNotes {
    /// The build these changes shipped in.
    pub version: Version,
    /// The release's sections in publication order.
    pub sections: Vec<ReleaseSection>,
    /// GitHub's list of the release's pull requests as plain text, which a
    /// summary in `sections` collapses; empty when `sections` is that list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changelog: Vec<String>,
}

/// One group of changes in a release summary.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct ReleaseSection {
    /// The section title, absent for an ungrouped list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    /// The section's bullets as plain text, with a line break before each
    /// line of a code block. A standalone fix count has none.
    pub changes: Vec<String>,
}

/// A backup the daemon took of its data directory before a newer build
/// updated its database.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DatabaseBackup {
    /// Its name, such as `pre-41-1796300897000`, which a restore names.
    pub name: String,
    /// When it was taken, in Unix milliseconds: restoring it discards every
    /// change since.
    pub created_at_ms: i64,
    /// The schema version of its database.
    pub schema_version: u64,
    /// The version of piqueld that took it, before updating the database.
    pub taken_by: String,
}

/// A build an installation runs, as [`UpdateStatus::previous`] and
/// [`UpdateRun::version`] name it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstalledBuild<'a> {
    /// NixOS's managed mode module's package, which a rollback returns to
    /// after the first update, named `package`: no version starts with a
    /// letter.
    Package,
    /// A release, by its version.
    Release(&'a str),
}

impl<'a> From<&'a str> for InstalledBuild<'a> {
    fn from(name: &'a str) -> Self {
        if name == Self::Package.name() {
            Self::Package
        } else {
            Self::Release(name)
        }
    }
}

impl<'a> InstalledBuild<'a> {
    /// Its name: the version, or `package`.
    #[must_use]
    pub fn name(self) -> &'a str {
        match self {
            Self::Package => "package",
            Self::Release(version) => version,
        }
    }

    /// How people call it: `piqueld 0.4.0`, or the NixOS module's package.
    #[must_use]
    pub fn describe(self) -> String {
        match self {
            Self::Package => "the NixOS module's package".to_owned(),
            Self::Release(version) => format!("piqueld {version}"),
        }
    }
}

string_enum! {
    #[serde]
    /// What a run of the updater does.
    pub enum UpdateAction {
        /// Installs a newer build, then restarts piqueld on it.
        Update => "update",
        /// Returns to the build the last update replaced.
        Rollback => "rollback",
        /// Restores a pre-migration backup of the database, then starts the
        /// previous build when it can't read the database and the backup was
        /// taken before the update that made it so, else the running build,
        /// which updates the restored database again.
        Restore => "restore",
    }
}
compared_as_string!(UpdateAction);

string_enum! {
    #[serde]
    /// Where a run of the updater is.
    pub enum UpdateRunState {
        /// The daemon asked for it, and the updater hasn't started yet.
        Requested => "requested",
        /// The updater is installing the build or restarting piqueld.
        Running => "running",
        /// piqueld runs on the build.
        Succeeded => "succeeded",
        /// The run failed; its message says why, and what runs now.
        Failed => "failed",
    }
}
compared_as_string!(UpdateRunState);

string_enum! {
    #[serde]
    /// Which step an in-progress run of the updater is in.
    pub enum UpdateRunPhase {
        /// Downloading and unpacking the release archive.
        Downloading => "downloading",
        /// Restoring a pre-migration database backup.
        Restoring => "restoring",
        /// Switching builds, migrating if needed, and restarting piqueld.
        Restarting => "restarting",
        /// Returning to the previous build after the new one didn't start.
        RollingBack => "rolling_back",
    }
}
compared_as_string!(UpdateRunPhase);

impl UpdateRunPhase {
    /// How the CLI and the dashboard name it, e.g. `restarting`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Downloading => "downloading",
            Self::Restoring => "restoring the backup",
            Self::Restarting => "restarting",
            Self::RollingBack => "rolling back",
        }
    }
}

/// One run of the updater: an update, a rollback or a restore.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct UpdateRun {
    /// The [`UpdateAction`].
    pub action: String,
    /// The build it installs, or returns to; absent while the updater
    /// resolves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The [`UpdateRunState`].
    pub state: String,
    /// The [`UpdateRunPhase`] while the run is in progress; absent before
    /// the updater starts or once it finishes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// What happened, such as why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// When it was requested or started, in Unix milliseconds.
    pub started_at_ms: i64,
    /// When it finished, in Unix milliseconds; absent while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<i64>,
    /// The [`DatabaseBackup`] a restore returns to; absent for updates and
    /// rollbacks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
}

impl UpdateRun {
    /// Whether it hasn't finished: requested or running.
    #[must_use]
    pub fn in_progress(&self) -> bool {
        self.state == UpdateRunState::Requested || self.state == UpdateRunState::Running
    }

    /// What it does, for people: `update to piqueld 0.4.0`, `rollback`, or
    /// `restore of <backup>`, with the build once the updater resolves it.
    #[must_use]
    pub fn subject(&self) -> String {
        let action = match &self.backup {
            Some(backup) => format!("restore of {backup}"),
            None => self.action.clone(),
        };
        match self.version.as_deref().map(InstalledBuild::from) {
            Some(build) => format!("{action} to {}", build.describe()),
            None => action,
        }
    }
}

/// What the daemon asks the updater to do, through the request file the
/// `piqueld-update.path` unit watches. An update names the version, which
/// the updater downloads from its release itself, so the daemon chooses
/// neither the archive nor its checksum.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum UpdateRequest {
    /// Install this published version, newer than the running one.
    Update {
        /// Its version.
        version: String,
    },
    /// Return to the build the last update replaced.
    Rollback,
    /// Restore this pre-migration backup of the database.
    Restore {
        /// Its name, such as `pre-41-1796300897000`.
        backup: String,
    },
}

/// Restores a pre-migration backup of the database.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct RestoreBackupRequest {
    /// The [`DatabaseBackup`]'s name.
    pub backup: String,
}

impl UpdateStatus {
    /// The check interval, in minutes, of daemons that predate
    /// `updates.check_interval_minutes`.
    const fn predating_check_interval() -> u32 {
        360
    }

    /// How often the daemon checks its channel, for people, such as `every
    /// hour` or `every 90 minutes`; `None` while checks are off.
    #[must_use]
    pub fn check_schedule(&self) -> Option<String> {
        let minutes = self.check_interval_minutes;
        self.checks.then(|| match (minutes / 60, minutes % 60) {
            (1, 0) => "every hour".to_owned(),
            (hours, 0) => format!("every {hours} hours"),
            _ if minutes == 1 => "every minute".to_owned(),
            _ => format!("every {minutes} minutes"),
        })
    }

    /// The updater's run while it hasn't finished; `None` when idle.
    #[must_use]
    pub fn running(&self) -> Option<&UpdateRun> {
        self.run.as_ref().filter(|run| run.in_progress())
    }

    /// Whether the channel's newer build has a newer version number than the
    /// daemon, which an update needs; another takes `update --version`.
    #[must_use]
    pub fn installable(&self) -> bool {
        self.latest
            .as_ref()
            .filter(|_| self.available)
            .is_some_and(|latest| {
                Version::numbered(&latest.version.number)
                    .is_newer_than(&Version::numbered(&self.current.number))
            })
    }

    /// This status with `backups`, the data directory's pre-migration
    /// backups, newest first. A rollback restores the one named `migration`,
    /// taken before the newest update of the database that stands, when a
    /// build newer than `previous` took it. The NixOS module's package has no
    /// version here, so for it the running build must have.
    #[must_use]
    pub fn with_backups(mut self, backups: Vec<DatabaseBackup>, migration: Option<&str>) -> Self {
        let previous = self.previous.as_deref().map(InstalledBuild::from);
        self.rollback_restores = backups
            .iter()
            .find(|backup| Some(backup.name.as_str()) == migration)
            .filter(|backup| match previous {
                Some(InstalledBuild::Release(version)) => {
                    Version::numbered(&backup.taken_by).is_newer_than(&Version::numbered(version))
                }
                Some(InstalledBuild::Package) => backup.taken_by == self.current.number,
                None => false,
            })
            .map(|backup| backup.name.clone());
        self.backups = backups;
        self
    }

    /// The build a restore of the backup `name` starts: the previous one when
    /// a rollback restores that backup, else the current one.
    #[must_use]
    pub fn restores_to(&self, name: &str) -> String {
        match (&self.previous, &self.rollback_restores) {
            (Some(previous), Some(restores)) if restores == name => previous.clone(),
            _ => self.current.number.clone(),
        }
    }

    /// How to install the newer build, for people, by [`InstallMethod`];
    /// absent while none is available. It names the channel's tag, which a
    /// flake input must follow to get its builds.
    #[must_use]
    pub fn how_to_update(&self) -> Option<String> {
        let latest = self.latest.as_ref().filter(|_| self.available)?;
        let number = &latest.version.number;
        let install = InstallMethod::parse(&self.install).unwrap_or(InstallMethod::Other);
        Some(match install {
            InstallMethod::Nix => format!(
                "Point the piqueld flake input at github:sourceorigin-dev/piqueld/{}, then: nix flake update piqueld && sudo nixos-rebuild switch",
                self.channel
            ),
            InstallMethod::Script if !self.installable() => format!(
                "Install it on the host, which restarts piqueld: sudo piqueld update --version {number}"
            ),
            InstallMethod::Script => {
                "Install it with piquelctl update apply or the dashboard, or on the host: sudo piqueld update"
                    .to_owned()
            }
            InstallMethod::Other => {
                format!("Install piqueld {number} the way you installed this build.")
            }
        })
    }
}
