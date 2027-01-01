//! Control-plane backups. Before the daemon migrates its database it writes the
//! state it is about to change into `<data_dir>/backups/pre-<schema>-<ms>`:
//!
//! - `piqueld.db`, a consistent snapshot that passes its integrity check;
//! - `secrets.key`, when present, proven to decrypt the snapshot's secrets;
//! - `tailscale/` and `ingress/`, the tailnet node's and gateway's state, without
//!   the gateway's runtime sockets;
//! - `backup.json`, the [`Manifest`] describing it.
//!
//! [`Backups::restore`] puts a backup back into an empty data directory, and
//! [`Backups::restore_compatible`] the newest one this binary opens.

mod error;
mod restore;
mod roll_back;
mod rotation;
mod staging;
#[cfg(test)]
mod tests;
mod way_back;

pub use error::{BackupError, StagingKept};
use piqueld_core::InstanceId;
use piqueld_store::{DatabaseCopy, DatabaseFile, DatabaseIdentity, SCHEMA_VERSION};
pub use restore::Refusal;

/// What a backup operation returns.
type Result<T> = std::result::Result<T, BackupError>;
use roll_back::RolledBack;
pub use roll_back::{Chosen, CompatibleRestore, RollBackReport};
pub use rotation::PreMigration;
use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags};
use serde::{Deserialize, Serialize};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
};
pub use way_back::{Compatibility, WayBack};

/// The backup layout [`Manifest::format`] names.
const FORMAT: u32 = 1;
/// The manifest's file in a backup.
const MANIFEST: &str = "backup.json";
/// The database, in the data directory and in a backup.
const DATABASE: &str = "piqueld.db";
/// The secret master key, beside the database.
const SECRET_KEY: &str = "secrets.key";
/// Directories copied whole: the tailnet node's and the ingress gateway's.
const TREES: [&str; 2] = ["tailscale", "ingress"];
/// The gateway's runtime sockets, left out of `ingress/`.
const INGRESS_CONTROL: &str = "ingress/control";
/// The data directory's subdirectory holding pre-migration backups.
const BACKUPS: &str = "backups";
/// The data directory's entries that restores and roll-backs leave in place:
/// a roll-back's report, the updater's run, the backups, the telemetry
/// receivers' sockets, which their collectors keep listening on, and what
/// the daemon reuses whatever its database: Git checkouts, local-change
/// snapshots and the build machine's registration.
const KEPT: [&str; 7] = [
    RollBackReport::FILE,
    crate::updater::RUN_FILE,
    BACKUPS,
    crate::telemetry::Sockets::DIRECTORY,
    crate::git::Sources::CHECKOUTS,
    crate::git::Sources::SNAPSHOTS,
    piqueld_docker::RemoteBuilder::DIRECTORY,
];
/// How many pre-migration backups the daemon keeps.
const PRE_MIGRATION_KEEP: usize = 3;

/// What a backup holds, written into it as `backup.json`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Manifest {
    /// The backup's layout version.
    pub format: u32,
    /// The schema version of the backed-up database.
    pub schema_version: u64,
    /// The version of the daemon that wrote the backup.
    pub daemon_version: String,
    /// The control-plane instance the database belongs to.
    pub instance_id: String,
    /// When the backup was taken, in Unix milliseconds.
    pub created_at_ms: i64,
}

/// The backups of one data directory.
pub struct Backups {
    /// The daemon's data directory, `server.data_dir`.
    data_dir: PathBuf,
}

/// Why the data directory's database can't be read, when its contents are the
/// cause ([`StoreError::is_damage`](piqueld_store::StoreError::is_damage)).
struct Damage {
    /// The failed read.
    cause: BackupError,
    /// The instance it belongs to, unless the damage hides that too.
    instance: Option<InstanceId>,
}

impl Backups {
    /// The backups of the data directory `data_dir`.
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
        }
    }

    /// The directory holding pre-migration backups.
    fn directory(&self) -> PathBuf {
        self.data_dir.join(BACKUPS)
    }

    /// Backs up the data directory when its database is older than this
    /// binary, so the daemon is about to migrate it, keeping the newest
    /// [`PRE_MIGRATION_KEEP`] such backups. Call it with the data directory
    /// locked, before anything writes to it. Returns the new backup's path.
    ///
    /// # Errors
    /// Returns the failed step. A failed backup leaves nothing behind.
    pub async fn before_migration(&self) -> Result<Option<PathBuf>> {
        if self
            .identity()
            .await?
            .is_none_or(|identity| identity.schema_version >= SCHEMA_VERSION)
        {
            return Ok(None);
        }

        let directory = self.directory();
        create_private_dir(&directory)?;
        sync(&self.data_dir)?;
        let staging = tempfile::Builder::new()
            .prefix(PreMigration::PARTIAL)
            .tempdir_in(&directory)
            .map_err(BackupError::io("create a backup in", &directory))?;
        let manifest = self.stage(staging.path()).await?;
        let backup = directory.join(PreMigration::from(&manifest).name());
        fs::rename(staging.path(), &backup)
            .map_err(BackupError::io("move the backup to", &backup))?;
        drop(staging);
        sync(&directory)?;
        PreMigration::prune(&directory, PRE_MIGRATION_KEEP)?;
        Ok(Some(backup))
    }

    /// The identity of the data directory's database, without migrating it:
    /// `None` when there is none, or it has no schema yet.
    async fn identity(&self) -> Result<Option<DatabaseIdentity>> {
        let identity = self.inspect().await?.transpose();
        identity.map_err(|damage| damage.cause)
    }

    /// What [`Self::identity`] returns, or the [`Damage`] that hides it.
    async fn inspect(&self) -> Result<Option<std::result::Result<DatabaseIdentity, Damage>>> {
        let database = self.data_dir.join(DATABASE);
        if !database
            .try_exists()
            .map_err(BackupError::io("inspect", &database))?
        {
            return Ok(None);
        }
        let mut live = DatabaseFile::open(&database)
            .await
            .map_err(BackupError::database("open", &database))?;
        let identity = match live.identity().await {
            Ok(identity) => identity.map(Ok),
            Err(source) => {
                let damaged = source.is_damage();
                let cause = BackupError::live("read the database's schema")(source);
                if !damaged {
                    return Err(cause);
                }
                let instance = match live.instance_id().await {
                    Ok(instance) => Some(instance),
                    Err(source) if source.is_damage() => None,
                    Err(source) => {
                        return Err(BackupError::live("read the database's instance")(source));
                    }
                };
                Some(Err(Damage { cause, instance }))
            }
        };
        live.close()
            .await
            .map_err(BackupError::live("close the database"))?;
        Ok(identity)
    }

    /// The newest pre-migration backup, if any.
    ///
    /// # Errors
    /// Returns the error listing the backups directory.
    pub fn latest_before_migration(&self) -> Result<Option<(PathBuf, PreMigration)>> {
        let directory = self.directory();
        Ok(PreMigration::list(&directory)?
            .into_iter()
            .next()
            .map(|backup| (directory.join(backup.name()), backup)))
    }

    /// The newest pre-migration backup with its manifest, or `None` without
    /// one.
    ///
    /// # Errors
    /// Returns the error listing the backups or reading the manifest, or why
    /// this binary can't restore it.
    pub fn newest(&self) -> Result<Option<(PreMigration, Manifest)>> {
        self.latest_before_migration()?
            .map(|(path, backup)| Ok((backup, Self::manifest(&path)?)))
            .transpose()
    }

    /// The pre-migration backups, newest first, with their manifests. One
    /// whose manifest doesn't read, or that this binary can't restore, is
    /// left out.
    ///
    /// # Errors
    /// Returns the error listing the backups directory.
    pub fn list(&self) -> Result<Vec<(PreMigration, Manifest)>> {
        let directory = self.directory();
        Ok(PreMigration::list(&directory)?
            .into_iter()
            .filter_map(|backup| {
                Self::manifest(&directory.join(backup.name()))
                    .inspect_err(|error| {
                        log_error!(WARN, *error, backup = backup.name(), "unreadable backup");
                    })
                    .ok()
                    .map(|manifest| (backup, manifest))
            })
            .collect())
    }

    /// The schema version of the data directory's database, zero without one.
    ///
    /// # Errors
    /// Fails when the database can't be read, or a restore is unfinished.
    pub async fn schema_version(&self) -> Result<u64> {
        self.ensure_restore_complete()?;
        Ok(self
            .identity()
            .await?
            .map_or(0, |identity| identity.schema_version))
    }

    /// Writes a backup of the data directory into `destination`, an empty
    /// private directory: a snapshot of the database first, then the secret
    /// key and the state directories, all synced to disk. The manifest is
    /// written only once the snapshot passes [`verify`].
    async fn stage(&self, destination: &Path) -> Result<Manifest> {
        let database = destination.join(DATABASE);
        let mut live = DatabaseFile::open(&self.data_dir.join(DATABASE))
            .await
            .map_err(BackupError::live("open the database"))?;
        live.snapshot_into(&database)
            .await
            .map_err(BackupError::live("snapshot the database"))?;
        live.close()
            .await
            .map_err(BackupError::live("close the database"))?;

        let data_dir = self.data_dir.clone();
        let staged = destination.to_path_buf();
        let key = tokio::task::spawn_blocking(move || {
            let key = staged.join(SECRET_KEY);
            let source = data_dir.join(SECRET_KEY);
            let copied = copy_file(CWD, &source, &source, &key)?;
            let control = data_dir.join(INGRESS_CONTROL);
            for tree in TREES {
                let source = data_dir.join(tree);
                copy_tree(CWD, &source, &source, &staged.join(tree), Some(&control))?;
            }
            Ok::<_, BackupError>(copied.then_some(key))
        })
        .await
        .map_err(|source| BackupError::CopyTask {
            action: "copy the data directory",
            source,
        })??;

        let identity = verify(&database, key.as_deref()).await?;

        let manifest = Manifest {
            format: FORMAT,
            schema_version: identity.schema_version,
            daemon_version: piqueld_core::version::NUMBER.to_owned(),
            instance_id: identity.instance_id.as_str().to_owned(),
            created_at_ms: piqueld_store::now_ms(),
        };
        let path = destination.join(MANIFEST);
        let mut file = create_private(&path)?;
        serde_json::to_writer_pretty(&mut file, &manifest).map_err(|source| {
            BackupError::WriteManifest {
                path: path.clone(),
                source,
            }
        })?;
        file.sync_all().map_err(BackupError::io("sync", &path))?;
        sync(destination)?;
        Ok(manifest)
    }
}

/// A database that failed `PRAGMA integrity_check`, with the problems it
/// found. VACUUM copies rows without checking their constraints, so a
/// snapshot can hold what a later migration trips on.
#[derive(Debug, thiserror::Error)]
#[error("the database failed its integrity check: {}", .0.join("; "))]
pub struct Damaged(pub Vec<String>);

/// Checks the database copy at `database` before anything relies on it: its
/// integrity, its schema, and that the key copied to `key`, or none, is the
/// one its secrets need. Returns its identity.
async fn verify(database: &Path, key: Option<&Path>) -> Result<DatabaseIdentity> {
    let mut copy = DatabaseCopy::open(database)
        .await
        .map_err(BackupError::database("open", database))?;
    let problems = copy
        .integrity_problems()
        .await
        .map_err(BackupError::database("check", database))?;
    if !problems.is_empty() {
        return Err(Damaged(problems).into());
    }
    let identity = copy
        .identity()
        .await
        .map_err(BackupError::database("read the schema of", database))?
        .ok_or(BackupError::NoSchema)?;
    copy.verify_key(key)
        .await
        .map_err(BackupError::KeyMismatch)?;
    copy.close()
        .await
        .map_err(BackupError::database("close", database))?;
    Ok(identity)
}

/// Creates the private file `path`, which must not exist.
fn create_private(path: &Path) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(BackupError::io("create", path))
}

/// Creates the private directory `path`, unless it already exists.
fn create_private_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .mode(0o700)
        .create(path)
        .or_else(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => Ok(()),
            _ => Err(error),
        })
        .map_err(BackupError::io("create", path))
}

/// Opens `name`, relative to the directory `at`, read-only and never
/// through a symlink: a directory when `directory`, else without blocking,
/// so a FIFO swapped in can't stall the copy.
fn open_at(at: BorrowedFd<'_>, name: &Path, directory: bool) -> io::Result<File> {
    let kind = if directory {
        OFlags::DIRECTORY
    } else {
        OFlags::NONBLOCK
    };
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | kind;
    Ok(File::from(rustix::fs::openat(
        at,
        name,
        flags,
        Mode::empty(),
    )?))
}

/// Copies the regular file `name` in the directory `at`, which messages
/// call `shown`, to `target`, private and synced. Returns whether it
/// existed.
fn copy_file(at: BorrowedFd<'_>, name: &Path, shown: &Path, target: &Path) -> Result<bool> {
    let mut from = match open_at(at, name, false) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        opened => opened.map_err(BackupError::io("open", shown))?,
    };
    let metadata = from.metadata().map_err(BackupError::io("inspect", shown))?;
    if !metadata.is_file() {
        return Err(BackupError::NotRegularFile(shown.to_path_buf()));
    }
    let mut to = create_private(target)?;
    io::copy(&mut from, &mut to).map_err(|source| BackupError::Copy {
        from: shown.to_path_buf(),
        to: target.to_path_buf(),
        source,
    })?;
    to.sync_all().map_err(BackupError::io("sync", target))?;
    Ok(true)
}

/// Copies the directory `name` in the directory `at`, which messages call
/// `shown`, to `target`, private and synced, keeping only regular files and
/// directories and leaving out `skip`. It walks open directories, so it
/// never follows a symlink, even one swapped in while it copies. Entries
/// removed meanwhile, as the gateway may, are left out.
fn copy_tree(
    at: BorrowedFd<'_>,
    name: &Path,
    shown: &Path,
    target: &Path,
    skip: Option<&Path>,
) -> Result<()> {
    let directory = match open_at(at, name, true) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        opened => opened.map_err(BackupError::io("open", shown))?,
    };
    let entries = Dir::read_from(&directory).map_err(BackupError::io("read", shown))?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(target)
        .map_err(BackupError::io("create", target))?;
    for entry in entries {
        let entry = entry.map_err(BackupError::io("read", shown))?;
        let name = Path::new(OsStr::from_bytes(entry.file_name().to_bytes()));
        if name == Path::new(".") || name == Path::new("..") {
            continue;
        }
        let (from, to) = (shown.join(name), target.join(name));
        let kind = match entry.file_type() {
            FileType::Unknown => {
                match rustix::fs::statat(&directory, name, AtFlags::SYMLINK_NOFOLLOW) {
                    Err(rustix::io::Errno::NOENT) => continue,
                    stat => FileType::from_raw_mode(
                        stat.map_err(BackupError::io("inspect", &from))?.st_mode,
                    ),
                }
            }
            kind => kind,
        };
        match kind {
            FileType::Directory if skip != Some(from.as_path()) => {
                copy_tree(directory.as_fd(), name, &from, &to, skip)?;
            }
            FileType::RegularFile => {
                copy_file(directory.as_fd(), name, &from, &to)?;
            }
            _ => {}
        }
    }
    sync(target)
}

/// Syncs the directory `path`'s entries to disk.
fn sync(path: &Path) -> Result<()> {
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(BackupError::io("sync", path))
}

/// The names of the entries in the directory `path` that `keep` keeps,
/// sorted.
fn entries(path: &Path, keep: impl Fn(&OsStr) -> bool) -> Result<Vec<OsString>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(path).map_err(BackupError::io("read", path))? {
        let name = entry.map_err(BackupError::io("read", path))?.file_name();
        if keep(&name) {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// Moves the entries `names` of the directory `from` into the directory
/// `to`, on the same filesystem, in order, never over an entry `to` already
/// has, then syncs both. A failed move stops there, leaving the entries
/// still to move in `from`.
fn move_entries(from: &Path, to: &Path, names: &[OsString]) -> Result<()> {
    for name in names {
        rename(&from.join(name), &to.join(name)).map_err(|source| BackupError::Move {
            from: from.join(name),
            to: to.to_path_buf(),
            source,
        })?;
    }
    sync(to)?;
    sync(from)
}

/// The Unix milliseconds in the generated name `name`, `prefix` followed by
/// digits only, if it is one.
fn millis_after(name: &OsStr, prefix: &str) -> Option<i64> {
    let digits = name.to_str()?.strip_prefix(prefix)?;
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Renames `from` to `to`, refusing to replace an entry at `to`.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    rustix::fs::renameat_with(CWD, from, CWD, to, rustix::fs::RenameFlags::NOREPLACE)
        .map_err(io::Error::from)
}
