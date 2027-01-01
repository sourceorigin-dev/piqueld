//! Rolling the data directory back with `piqueld restore-compatible`, after
//! a newer piqueld migrated its database, so this older binary can start. On
//! NixOS the unit runs it before each start, so a system rollback also rolls
//! back the daemon's state.
//!
//! The data directory itself is the unit's `StateDirectory`, so it stays:
//! its contents but [`Backups::kept`] ones move into a `rolled-back-<ms>`
//! directory inside it, then the backup is restored around them.

use super::{BackupError, Result};
use super::{Backups, Manifest, PreMigration, Refusal, entries, millis_after};
use crate::ingress::IngressError;
use piqueld_config::directories::PrivateFileError;
use piqueld_core::{ErrorChain as _, InstanceId};
use piqueld_store::SCHEMA_VERSION;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

/// A directory a roll-back moved the state it replaced into,
/// `rolled-back-<ms>`. Roll-backs keep the newest [`Self::KEEP`].
pub(super) struct RolledBack;

impl RolledBack {
    /// The name prefix of these directories.
    const PREFIX: &str = "rolled-back-";
    /// How many generated directories the data directory keeps, the newest
    /// roll-back's included.
    const KEEP: usize = 3;

    /// Deletes all but the newest `keep` generated directories in
    /// `data_dir`. Others, such as one a person named, stay.
    fn prune(data_dir: &Path, keep: usize) -> Result<()> {
        let mut generated: Vec<_> = entries(data_dir, |_| true)?
            .into_iter()
            .filter_map(|name| Some((millis_after(&name, Self::PREFIX)?, name)))
            .collect();
        generated.sort_unstable_by(|left, right| right.cmp(left));
        for (_, name) in generated.into_iter().skip(keep) {
            let path = data_dir.join(name);
            fs::remove_dir_all(&path)
                .map_err(BackupError::io("delete the old rolled-back state", &path))?;
        }
        Ok(())
    }

    /// The directory's name for a roll-back at `at_ms`.
    pub(super) fn name(at_ms: i64) -> String {
        format!("{}{at_ms}", Self::PREFIX)
    }

    /// Whether the data directory's entry `name` is one of these.
    #[must_use]
    pub(super) fn is(name: &OsStr) -> bool {
        name.as_encoded_bytes().starts_with(Self::PREFIX.as_bytes())
    }
}

/// The backup a roll-back restores, rather than the newest this binary opens.
#[derive(Clone, Copy, Debug)]
pub struct Chosen<'a> {
    /// The pre-migration backup's name.
    pub backup: &'a str,
    /// Whether it may replace a damaged database, even one whose instance
    /// can't be read to check it against the backup's.
    pub replace_damaged: bool,
}

/// What [`Backups::restore_compatible`] did.
#[derive(Debug)]
pub enum CompatibleRestore {
    /// This binary opens the database, or there is none: nothing changed.
    Unneeded,
    /// An interrupted restore or roll-back was finished, rather than a new
    /// one started.
    Finished,
    /// The state was rolled back.
    Restored {
        /// The backup restored.
        backup: PathBuf,
        /// Its manifest.
        manifest: Manifest,
        /// The directory holding the state it replaced.
        aside: PathBuf,
        /// Why the database it replaced couldn't be read, if it was damaged.
        damage: Option<String>,
    },
}

/// What a roll-back did, left in the data directory for the daemon to report
/// once it starts on the restored state.
#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RollBackReport {
    /// The name of the backup restored.
    pub backup: String,
    /// The schema version of the database it replaced, or zero when that was
    /// damaged.
    pub from_schema: u64,
    /// The schema version it restored.
    pub to_schema: u64,
    /// The directory holding the state it replaced.
    pub replaced: PathBuf,
}

impl RollBackReport {
    /// Its file in the data directory, which restores and roll-backs leave
    /// in place.
    pub(super) const FILE: &str = "roll-back.json";

    /// What it says, for people.
    #[must_use]
    pub fn message(&self) -> String {
        let from = match self.from_schema {
            0 => "from a damaged database".to_owned(),
            schema => format!("from schema {schema}"),
        };
        format!(
            "piqueld rolled back to backup {}, {from} to schema {}; the state it replaced is in {}",
            self.backup,
            self.to_schema,
            self.replaced.display()
        )
    }

    /// Writes it into `data_dir`, privately and atomically.
    pub(super) async fn write(&self, data_dir: &Path) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(BackupError::EncodeReport)?;
        Ok(
            piqueld_config::directories::PrivateFile::at(data_dir.join(Self::FILE))
                .write(bytes)
                .await?,
        )
    }

    /// Removes the report in `data_dir`, durably, if there is one.
    async fn remove(data_dir: &Path) -> std::result::Result<(), PrivateFileError> {
        piqueld_config::directories::PrivateFile::at(data_dir.join(Self::FILE))
            .remove()
            .await
    }

    /// `error`, once the report in `data_dir` is removed, or with why it
    /// couldn't be.
    async fn remove_after(data_dir: &Path, error: BackupError) -> BackupError {
        match Self::remove(data_dir).await {
            Ok(()) => error,
            Err(removal) => BackupError::ReportNotRemoved {
                removal,
                source: Box::new(error),
            },
        }
    }

    /// The report in `data_dir`, if a roll-back left one.
    pub(super) async fn read(data_dir: &Path) -> Result<Option<Self>> {
        let path = data_dir.join(Self::FILE);
        let bytes = match tokio::fs::read(&path).await {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            read => read.map_err(BackupError::io("read", &path))?,
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|source| BackupError::Parse { path, source })
    }
}

impl Backups {
    /// Reports the roll-back that left a [`RollBackReport`] in the data
    /// directory, if any: logs a warning, and records a `daemon_rolled_back`
    /// event, which notifies, then removes the report. A report whose
    /// rolled-back directory is missing, left by a roll-back stopped before
    /// it began, is removed unsent. Call it once the daemon has started on
    /// the restored state.
    ///
    /// # Errors
    /// Returns the failed step, and the report stays, to be sent on the next
    /// start, unless it can't be parsed, which removes it. The daemon logs it
    /// rather than stopping: an unsent report must not keep it down.
    pub async fn report_roll_back(&self, store: &piqueld_store::Store) -> Result<()> {
        let report = match RollBackReport::read(&self.data_dir).await {
            Ok(Some(report)) => report,
            Ok(None) => return Ok(()),
            Err(error @ BackupError::Parse { .. }) => {
                let error = BackupError::UnparsableReport(Box::new(error));
                return Err(RollBackReport::remove_after(&self.data_dir, error).await);
            }
            Err(error) => return Err(error),
        };
        let replaced = &report.replaced;
        if !tokio::fs::try_exists(replaced)
            .await
            .map_err(BackupError::io("inspect", replaced))?
        {
            return Ok(RollBackReport::remove(&self.data_dir).await?);
        }
        let message = report.message();
        tracing::warn!(backup = %report.backup, replaced = %report.replaced.display(), "{message}");
        store
            .record_daemon_rolled_back(&report.backup, &message)
            .await
            .map_err(BackupError::RecordRollBack)?;
        Ok(RollBackReport::remove(&self.data_dir).await?)
    }

    /// Locks the data directory, finishes an unfinished restore, if any, and
    /// stops there unless `chosen` names another backup. Then rolls back to
    /// `chosen`, or, if a newer piqueld migrated the database, to the newest
    /// backup this binary opens: calls `stop_ingress` with the backup's instance,
    /// prunes the [`RolledBack`] directories and [finishes](Self::finish) it.
    ///
    /// # Errors
    /// A [`Refusal`] or why the database can't be read, before the roll-back
    /// changes anything, else the failed step. Once the roll-back moves state, a
    /// failure leaves it unfinished, for the next run to finish.
    pub async fn restore_compatible(
        &self,
        chosen: Option<Chosen<'_>>,
        stop_ingress: impl AsyncFnOnce(&InstanceId) -> std::result::Result<(), IngressError>,
    ) -> Result<CompatibleRestore> {
        let data_dir = &self.data_dir;
        if !data_dir
            .try_exists()
            .map_err(BackupError::io("inspect", data_dir))?
        {
            return Ok(CompatibleRestore::Unneeded);
        }
        let _lock = self.lock().await?;
        if let Some(staging) = self.unfinished()? {
            let restoring = match chosen {
                Some(_) => RollBackReport::read(data_dir).await.ok().flatten(),
                None => None,
            }
            .map(|report| report.backup);
            self.finish(staging)?;
            if chosen.is_none() || chosen.map(|chosen| chosen.backup) == restoring.as_deref() {
                return Ok(CompatibleRestore::Finished);
            }
        }
        let replace_damaged = chosen.is_some_and(|chosen| chosen.replace_damaged);
        let live = match self.inspect().await? {
            Some(Err(damage)) if !replace_damaged => return Err(damage.cause),
            Some(Err(damage)) => Err(damage),
            Some(Ok(live)) if chosen.is_some() || live.schema_version > SCHEMA_VERSION => Ok(live),
            _ if chosen.is_none() => return Ok(CompatibleRestore::Unneeded),
            _ => return Err(Refusal::NoDatabase(data_dir.clone()).into()),
        };
        let (from_schema, instance) = match &live {
            Ok(live) => (live.schema_version, Some(&live.instance_id)),
            Err(damage) => (0, damage.instance.as_ref()),
        };

        let directory = self.directory();
        let mut backups = PreMigration::list(&directory)?.into_iter();
        let Some(newest) = (match chosen {
            Some(chosen) => backups.find(|backup| backup.name() == chosen.backup),
            None => backups.find(|backup| backup.schema_version <= SCHEMA_VERSION),
        }) else {
            return Err(match chosen {
                Some(chosen) => Refusal::UnknownBackup(chosen.backup.to_owned()),
                None => Refusal::NoBackup {
                    schema: from_schema,
                    directory,
                },
            }
            .into());
        };
        let backup = directory.join(newest.name());
        let manifest = Self::manifest(&backup)?;
        if instance.is_some_and(|instance| instance.as_str() != manifest.instance_id) {
            return Err(Refusal::OtherInstance {
                backup: newest.name(),
                instance: manifest.instance_id,
            }
            .into());
        }
        let staged = self.copy_verified(&backup, &manifest).await?;
        let instance =
            InstanceId::parse(manifest.instance_id.clone()).map_err(BackupError::ParseInstance)?;
        stop_ingress(&instance).await?;
        RolledBack::prune(data_dir, RolledBack::KEEP - 1)?;

        let at_ms = piqueld_store::now_ms();
        let aside = data_dir.join(RolledBack::name(at_ms));
        RollBackReport {
            backup: newest.name(),
            from_schema,
            to_schema: manifest.schema_version,
            replaced: aside.clone(),
        }
        .write(data_dir)
        .await?;
        let staging = match self.mark(staged, at_ms) {
            Ok(staging) => staging,
            Err(error) => return Err(RollBackReport::remove_after(data_dir, error).await),
        };
        self.finish(staging)
            .map_err(|source| BackupError::RollBack {
                backup: backup.clone(),
                aside: aside.clone(),
                source: Box::new(source),
            })?;
        Ok(CompatibleRestore::Restored {
            backup,
            manifest,
            aside,
            damage: live.err().map(|damage| damage.cause.chain()),
        })
    }
}
