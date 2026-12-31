//! What a rollback to the previous build does with the database, which an
//! older build can't read once a newer one updated it.

use super::{Manifest, PreMigration};
use piqueld_core::api::InstalledBuild;
use piqueld_core::version::Version;

/// What tells whether the previous build reads the database.
#[derive(Clone, Debug)]
pub enum Compatibility<'a> {
    /// The schema versions.
    Schemas {
        /// The database's.
        database: u64,
        /// The newest one the previous build reads.
        previous: u64,
    },
    /// The versions of the builds, when one was released before
    /// `piqueld schema-version`.
    Versions {
        /// The version of the build that runs.
        running: String,
        /// The previous build.
        previous: InstalledBuild<'a>,
    },
}

/// What a rollback to the previous build does with the database.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WayBack {
    /// Nothing: the previous build reads it.
    Keep,
    /// It can't go ahead without restoring this backup, the newest one the
    /// previous build reads.
    Restore(PreMigration),
    /// It can't go ahead: the previous build reads neither the database nor
    /// any backup.
    Stranded,
}

impl WayBack {
    /// Why a plain rollback to `previous` is refused, and what to do instead;
    /// `None` when it isn't.
    #[must_use]
    pub fn refusal(self, previous: InstalledBuild<'_>) -> Option<String> {
        let target = previous.describe();
        let instead = match self {
            Self::Keep => return None,
            Self::Restore(backup) => format!(
                "to go back to it, restore the newest backup it can read with piqueld update restore {}, which discards every change since",
                backup.name()
            ),
            Self::Stranded => "and no pre-migration backup is old enough for it".to_owned(),
        };
        Some(format!(
            "a newer piqueld updated the database, which {target} can't read: {instead}; to go to a newer build, run piqueld update --version <version>"
        ))
    }
}

impl Compatibility<'_> {
    /// What a rollback to the previous build does with the database, given the
    /// pre-migration `backups`, newest first ([`super::Backups::list`]). For
    /// [`Self::Versions`], it is [`WayBack::Restore`] with the newest one if the
    /// build that runs took it and is newer than the previous one, else
    /// [`WayBack::Keep`].
    #[must_use]
    pub fn way_back(&self, backups: &[(PreMigration, Manifest)]) -> WayBack {
        let restore = |(backup, _): &(PreMigration, Manifest)| WayBack::Restore(*backup);
        match self {
            Self::Schemas { database, previous } if database <= previous => WayBack::Keep,
            Self::Schemas { previous, .. } => backups
                .iter()
                .find(|(_, manifest)| manifest.schema_version <= *previous)
                .map_or(WayBack::Stranded, restore),
            Self::Versions { running, previous } => backups
                .first()
                .filter(|(_, manifest)| {
                    manifest.daemon_version == *running
                        && Version::numbered(running).is_newer_than_build(*previous)
                })
                .map_or(WayBack::Keep, restore),
        }
    }
}

impl PreMigration {
    /// Why a restore of the backup `name` is refused when the build to start
    /// on it can't be told, and how to restore it for the one that runs.
    #[must_use]
    pub fn untold(name: &str) -> String {
        format!(
            "couldn't tell which build to start on {name}, so nothing was restored; to restore it for the version that runs, run sudo piqueld update restore {name} --current"
        )
    }
}
