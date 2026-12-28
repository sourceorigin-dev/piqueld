//! Backup repositories on disk, in restic's repository format through
//! `rustic_core`. `rustic_core` blocks on its I/O, so callers run these
//! methods on a blocking thread.

use piqueld_core::backup::RepositoryLocation;
use rustic_backend::LocalBackend;
use rustic_core::{
    CheckOptions, ConfigOptions, Credentials, KeyOptions, Repository, RepositoryBackends,
    RepositoryOptions, RusticError,
};
use std::{fs, io, os::unix::fs::MetadataExt as _, path::Path, sync::Arc};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

/// The bytes of randomness in each key piqueld generates.
const KEY_BYTES: usize = 32;
/// The host name each key piqueld adds records, as `restic key list` shows it.
const KEY_HOST: &str = "piqueld";
/// The file at a repository's root that makes it one.
const CONFIG: &str = "config";
/// The directory of a repository's keys.
const KEYS: &str = "keys";
/// The directory of a repository's packs, in subdirectories restic creates.
const DATA: &str = "data";
/// What restic writes at a repository's root, which a failed creation removes.
const LAYOUT: [&str; 6] = [CONFIG, KEYS, DATA, "index", "snapshots", "locks"];

/// What a key piqueld adds records about itself: `piqueld` as its host, and
/// `user` (`daemon` or `recovery`) as its user, as `restic key list` shows.
fn key_options(user: &str) -> KeyOptions {
    KeyOptions::default()
        .hostname(Some(KEY_HOST.to_owned()))
        .username(Some(user.to_owned()))
}

/// Why a repository couldn't be created or opened.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// A new repository's directory holds files already.
    #[error("{0} holds files already; a new repository needs a missing or empty directory")]
    NotEmpty(String),
    /// Another directory, such as a disk mounted there, took the path while
    /// piqueld checked that it was empty.
    #[error("{0} changed while piqueld checked that it was empty")]
    Replaced(String),
    /// The directory couldn't be created, read or synced.
    #[error("can't use {path}")]
    Io {
        /// The directory.
        path: String,
        /// Why.
        #[source]
        source: io::Error,
    },
    /// `rustic_core` refused, such as for a wrong key or an unwritable
    /// directory: its message and cause, on one line.
    #[error("{0}")]
    Repository(String),
    /// The system's randomness failed while generating a key.
    #[error("could not generate a repository key")]
    Random(#[source] getrandom::Error),
    /// The blocking work stopped before finishing.
    #[error("the repository work stopped before finishing")]
    Stopped(#[from] tokio::task::JoinError),
}

impl From<Box<RusticError>> for EngineError {
    /// Keeps `rustic_core`'s one-line form of `error`, which names its kind,
    /// code and cause, without its multi-line help, and escapes the line
    /// breaks a path in it may hold.
    fn from(error: Box<RusticError>) -> Self {
        let line = error.display_log();
        let line = line.strip_prefix("Error: ").unwrap_or(&line);
        Self::Repository(line.replace('\n', "\\n"))
    }
}

/// The directory a creation writes its repository into, by identity, so
/// its cleanup never reaches another directory mounted at the same path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Directory {
    /// The device holding it.
    device: u64,
    /// Its inode on that device.
    inode: u64,
}

impl Directory {
    /// The directory at `path`.
    ///
    /// # Errors
    /// Returns why `path` couldn't be inspected.
    pub(super) fn at(path: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(path)?;
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
}

/// Where a [`Creation`] stands.
enum Stage {
    /// Writing the repository on a blocking thread, which runs to its end
    /// even when nothing waits for it.
    Running(JoinHandle<Result<Directory, EngineError>>),
    /// Written into the directory, and not yet kept or discarded.
    Created(Directory),
    /// Kept, discarded, or failed, which removes what it wrote itself.
    Settled,
}

/// A repository being created, until piqueld records it with
/// [`Self::keep`] or removes it with [`Self::discard`]. Dropped before
/// either, such as when its request is cancelled, it removes the
/// repository once the creation ends, so none is left that piqueld never
/// recorded. It holds `H`, such as an admission permit, until it is kept,
/// or until what it wrote is removed.
pub struct Creation<H: Send + 'static> {
    /// What it holds, until it is kept or removed.
    held: Option<H>,
    /// Where it stands.
    stage: Stage,
    /// Where the repository is created.
    location: RepositoryLocation,
    /// piqueld's key, which [`RepositoryAccess`] is built with.
    key: Zeroizing<String>,
}

impl<H: Send + 'static> Creation<H> {
    /// Starts creating the repository at `location` with `key` and
    /// `recovery_key`, as [`RepositoryAccess::create`] does, holding `held`.
    #[must_use]
    pub fn start(
        location: RepositoryLocation,
        key: Zeroizing<String>,
        recovery_key: Zeroizing<String>,
        held: H,
    ) -> Self {
        let (at, with) = (location.clone(), key.clone());
        let task = tokio::task::spawn_blocking(move || {
            RepositoryAccess::new(&at, &with).create(&recovery_key)
        });
        Self {
            held: Some(held),
            stage: Stage::Running(task),
            location,
            key,
        }
    }

    /// Waits for the repository to be written.
    ///
    /// # Errors
    /// Returns why it couldn't be, as [`RepositoryAccess::create`] does, or
    /// that its thread stopped.
    pub async fn created(&mut self) -> Result<(), EngineError> {
        let Stage::Running(task) = &mut self.stage else {
            return Ok(());
        };
        let created = task
            .await
            .map_err(EngineError::from)
            .and_then(|created| created);
        self.stage = match &created {
            Ok(directory) => Stage::Created(*directory),
            Err(_) => Stage::Settled,
        };
        created.map(drop)
    }

    /// Keeps the repository, once piqueld recorded it, and lets go of what
    /// it held.
    pub fn keep(mut self) {
        self.stage = Stage::Settled;
    }

    /// Removes the repository, after piqueld refused to record it, then
    /// lets go of what it held, even when nothing waits for the removal.
    pub async fn discard(mut self) {
        let held = self.held.take();
        let Stage::Created(directory) = std::mem::replace(&mut self.stage, Stage::Settled) else {
            return;
        };
        let (location, key) = (self.location.clone(), self.key.clone());
        let discard = move || {
            let _held = held;
            RepositoryAccess::new(&location, &key).discard(directory);
        };
        if let Err(error) = tokio::task::spawn_blocking(discard).await {
            log_error!(
                WARN,
                error,
                "could not remove a repository piqueld refused to record"
            );
        }
    }
}

impl<H: Send + 'static> Drop for Creation<H> {
    /// Removes the repository once its creation ends, unless it was kept or
    /// already removed, holding what it held until then.
    fn drop(&mut self) {
        let stage = std::mem::replace(&mut self.stage, Stage::Settled);
        if matches!(stage, Stage::Settled) {
            return;
        }
        let (location, key) = (self.location.clone(), self.key.clone());
        let held = self.held.take();
        tokio::spawn(async move {
            let _held = held;
            let directory = match stage {
                Stage::Running(task) => match task.await {
                    Ok(Ok(directory)) => directory,
                    _ => return,
                },
                Stage::Created(directory) => directory,
                Stage::Settled => return,
            };
            let discard = move || RepositoryAccess::new(&location, &key).discard(directory);
            if let Err(error) = tokio::task::spawn_blocking(discard).await {
                log_error!(
                    WARN,
                    error,
                    "could not remove a cancelled repository creation"
                );
            }
        });
    }
}

/// A backup repository at its location, opened with one of its keys.
pub struct RepositoryAccess<'a> {
    /// Where the repository is.
    location: &'a RepositoryLocation,
    /// The key it opens with: a restic password.
    key: &'a str,
}

impl<'a> RepositoryAccess<'a> {
    /// The repository at `location`, opened with `key`.
    #[must_use]
    pub const fn new(location: &'a RepositoryLocation, key: &'a str) -> Self {
        Self { location, key }
    }

    /// A new random key: hex, so it can be typed into `restic`.
    ///
    /// # Errors
    /// Returns the system's randomness failure.
    pub fn generate_key() -> Result<Zeroizing<String>, EngineError> {
        let mut bytes = Zeroizing::new([0_u8; KEY_BYTES]);
        getrandom::fill(bytes.as_mut_slice()).map_err(EngineError::Random)?;
        Ok(Zeroizing::new(hex::encode(bytes.as_slice())))
    }

    /// The repository's backends, without a local cache: the daemon's user
    /// may have no home directory.
    fn repository(&self) -> Result<Repository<()>, EngineError> {
        let backend = match self.location {
            RepositoryLocation::Local { path } => {
                LocalBackend::new(path.as_str(), std::iter::empty())?
            }
        };
        let backends = RepositoryBackends::new(Arc::new(backend), None);
        let options = RepositoryOptions::default().no_cache(true);
        Ok(Repository::new(&options, &backends)?)
    }

    /// The repository's root directory.
    fn root(&self) -> &Path {
        let RepositoryLocation::Local { path } = self.location;
        Path::new(path.as_str())
    }

    /// `source`, failing at `path`.
    fn failed(path: &Path, source: io::Error) -> EngineError {
        EngineError::Io {
            path: path.display().to_string(),
            source,
        }
    }

    /// Creates the repository with this key, and `recovery_key` as its
    /// second key, in a missing or empty directory, and returns that
    /// directory once the repository is on disk.
    ///
    /// # Errors
    /// Returns [`EngineError::NotEmpty`] for a directory holding files, or
    /// why the repository couldn't be written. A failure removes what it
    /// wrote, but never a repository that was there before it.
    pub fn create(&self, recovery_key: &str) -> Result<Directory, EngineError> {
        let directory = self.prepare()?;
        self.initialize(directory, recovery_key)?;
        Ok(directory)
    }

    /// Creates the root directory, and its missing ancestors, durably if it
    /// is missing, refuses one that holds files or that another directory
    /// replaced while it was looked at, and returns it.
    fn prepare(&self) -> Result<Directory, EngineError> {
        let root = self.root();
        let missing: Vec<&Path> = root
            .ancestors()
            .take_while(|ancestor| matches!(ancestor.try_exists(), Ok(false)))
            .collect();
        fs::create_dir_all(root).map_err(|source| Self::failed(root, source))?;
        missing
            .into_iter()
            .filter_map(Path::parent)
            .try_for_each(Self::sync_directory)?;
        let identify = || Directory::at(root).map_err(|source| Self::failed(root, source));
        let directory = identify()?;
        let mut entries = fs::read_dir(root).map_err(|source| Self::failed(root, source))?;
        if entries.next().is_some() {
            return Err(EngineError::NotEmpty(root.display().to_string()));
        }
        if identify()? != directory {
            return Err(EngineError::Replaced(root.display().to_string()));
        }
        Ok(directory)
    }

    /// Writes the repository into `directory`, which restic refuses where
    /// one already is, then makes it durable.
    ///
    /// # Errors
    /// Returns why the repository couldn't be written, after
    /// [`Self::discard`] removed what this wrote: nothing when restic
    /// refused because a repository is there, or might be.
    pub(super) fn initialize(
        &self,
        directory: Directory,
        recovery_key: &str,
    ) -> Result<(), EngineError> {
        let credentials = Credentials::password(self.key);
        let config = ConfigOptions::default();
        let config_path = self.root().join(CONFIG);
        let open = self
            .repository()?
            .init(&credentials, &key_options("daemon"), &config)
            .inspect_err(|_| {
                if matches!(config_path.try_exists(), Ok(false)) {
                    self.discard(directory);
                }
            })?;
        open.add_key(recovery_key, &key_options("recovery"))
            .map_err(EngineError::from)
            .and_then(|_| self.sync())
            .inspect_err(|_| self.discard(directory))
    }

    /// Makes the repository's new directories, and the renames restic wrote
    /// its keys and `config` with, durable, before piqueld records it.
    fn sync(&self) -> Result<(), EngineError> {
        let root = self.root();
        let (keys, data) = (root.join(KEYS), root.join(DATA));
        [root, keys.as_path(), data.as_path()]
            .into_iter()
            .try_for_each(Self::sync_directory)
    }

    /// Makes the entries of `directory` durable.
    fn sync_directory(directory: &Path) -> Result<(), EngineError> {
        fs::File::open(directory)
            .and_then(|directory| directory.sync_all())
            .map_err(|source| Self::failed(directory, source))
    }

    /// Removes what a creation wrote into `directory`, after it or
    /// recording it failed: only restic's own files, keeping the directory,
    /// which may be a mount point, and nothing once another directory is at
    /// the path, such as a disk mounted meanwhile. Best effort, since the
    /// creation's own error is the one to report.
    pub fn discard(&self, directory: Directory) {
        let root = self.root();
        if Directory::at(root).ok() != Some(directory) {
            tracing::warn!(path = %root.display(), "kept the files of a directory mounted after its creation began");
            return;
        }
        for entry in LAYOUT {
            let entry = root.join(entry);
            let removed = if entry.is_dir() {
                fs::remove_dir_all(&entry)
            } else {
                fs::remove_file(&entry)
            };
            if let Err(error) = removed
                && error.kind() != io::ErrorKind::NotFound
            {
                log_error!(WARN, error, path = %entry.display(), "could not remove a failed repository's file");
            }
        }
    }

    /// Checks the repository's structure, without reading its data: whether
    /// it opens with this key and its index, packs and snapshots agree.
    /// Returns what it found wrong, or `None` when it passed.
    ///
    /// # Errors
    /// Returns why the repository couldn't be opened, such as a wrong key or
    /// a missing directory.
    pub fn check(&self) -> Result<Option<String>, EngineError> {
        let repository = self.repository()?.open(&Credentials::password(self.key))?;
        let results = repository.check(CheckOptions::default())?;
        if results.is_ok().is_ok() {
            return Ok(None);
        }
        let problems: Vec<String> = results
            .0
            .iter()
            .map(|(_, error)| error.to_string())
            .collect();
        Ok((!problems.is_empty()).then(|| problems.join("; ")))
    }
}
