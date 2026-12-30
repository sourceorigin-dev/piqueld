//! Repository contents for one deployment. Hosting events never supply revisions.

use piqueld_core::{manifest::valid_repository_path, wait};
use piqueld_docker::{DockerError, command::OutputLog};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Mutex;

/// A verified hosting event that asks sync to check matching connections.
pub(crate) trait Notification {
    /// Whether this event concerns the configured repository.
    fn matches(&self, connection: &piqueld_core::manifest::RepositoryManifest) -> bool;
}

/// Reads a repository into a private directory at one immutable revision.
pub(crate) trait Provider {
    /// A repository at a moving reference or a fixed revision.
    type Source;
    /// The immutable identity read from the repository.
    type Revision: Clone;
    /// A failure to resolve or materialize the source.
    type Error;

    /// Repository and reference to resolve together, absent for fixed revisions.
    fn tracking(source: &Self::Source) -> Option<(&str, &str)>;

    /// Reads the requested revision, resolving a moving reference only when
    /// `pin` is absent. An unavailable pin fails the checkout.
    fn materialize(
        &self,
        source: &Self::Source,
        pin: Option<&Self::Revision>,
        log: Option<&dyn OutputLog>,
    ) -> impl Future<Output = Result<Checkout<Self::Revision>, Self::Error>> + Send;
}

/// Concurrent readers wait only for the first resolution of a reference.
type Pin<R> = Arc<Mutex<Option<R>>>;

/// The revisions shared by concurrent reads in a single preparation.
pub(crate) struct Revisions<R> {
    /// One writer per moving reference, until its first checkout succeeds.
    pins: parking_lot::Mutex<BTreeMap<(String, String), Pin<R>>>,
}

impl<R> Default for Revisions<R> {
    fn default() -> Self {
        Self {
            pins: parking_lot::Mutex::default(),
        }
    }
}

impl<R: Clone> Revisions<R> {
    /// Remembers a branch head already fetched or recovered from the journal.
    pub(crate) fn record(&mut self, repository: &str, reference: &str, revision: R) {
        self.pins.get_mut().insert(
            (repository.to_owned(), reference.to_owned()),
            Arc::new(Mutex::new(Some(revision))),
        );
    }

    /// Checks out `source` at its fixed or recorded revision. For a moving
    /// reference, locks the map briefly, then holds the reference's lock
    /// through the first checkout. A failure leaves it unpinned.
    pub(crate) async fn checkout<P: Provider<Revision = R>>(
        &self,
        provider: &P,
        source: &P::Source,
        log: Option<&dyn OutputLog>,
    ) -> Result<Checkout<R>, P::Error> {
        let Some((repository, reference)) = P::tracking(source) else {
            return provider.materialize(source, None, log).await;
        };
        let slot = Arc::clone(
            self.pins
                .lock()
                .entry((repository.to_owned(), reference.to_owned()))
                .or_default(),
        );
        let mut pin = slot.lock().await;
        if let Some(revision) = pin.clone() {
            drop(pin);
            return provider.materialize(source, Some(&revision), log).await;
        }
        let checkout = provider.materialize(source, None, log).await?;
        *pin = Some(checkout.revision.clone());
        Ok(checkout)
    }
}

/// A private temporary directory, removed with everything in it when
/// dropped. If something is still writing to it, a background task retries
/// the removal for about a second. A removal that fails is logged.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    /// Pause before each new attempt at a removal.
    const RETRY: Duration = Duration::from_millis(100);
    /// Most new attempts at a removal.
    const RETRIES: usize = 10;

    /// Creates a directory named `prefix` and a random suffix in `root`.
    pub(crate) fn create(root: &Path, prefix: &str) -> io::Result<Self> {
        let directory = tempfile::Builder::new().prefix(prefix).tempdir_in(root)?;
        Ok(Self(directory.keep()))
    }

    /// Where the directory is.
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// Waits [`Self::RETRY`] and tries again to remove `directory`, up to
    /// [`Self::RETRIES`] times while it is still written to. Logs a removal
    /// that fails.
    async fn retry(directory: PathBuf) {
        let mut retries = 0;
        loop {
            wait::pause(Self::RETRY).await;
            retries += 1;
            match tokio::fs::remove_dir_all(&directory).await {
                Err(error) if Self::written(&error) && retries < Self::RETRIES => {}
                removed => return Self::report(&directory, removed),
            }
        }
    }

    /// Whether a removal failed with `error` because files were added
    /// meanwhile.
    fn written(error: &io::Error) -> bool {
        error.kind() == io::ErrorKind::DirectoryNotEmpty
    }

    /// Logs why `directory` could not be `removed`, if it wasn't.
    fn report(directory: &Path, removed: io::Result<()>) {
        if let Err(error) = removed {
            log_error!(WARN, error, directory = %directory.display(), "removing a temporary directory failed");
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let removed = std::fs::remove_dir_all(&self.0);
        match (&removed, tokio::runtime::Handle::try_current()) {
            (Err(error), Ok(runtime)) if Self::written(error) => {
                drop(runtime.spawn(Self::retry(std::mem::take(&mut self.0))));
            }
            _ => Self::report(&self.0, removed),
        }
    }
}

/// A private working tree and the immutable revision it contains.
pub(crate) struct Checkout<R> {
    /// Temporary directory removed when the checkout is dropped.
    directory: Scratch,
    /// Disk reservation, released after `directory` is dropped.
    _disk: crate::git::DiskReservation,
    /// Revision actually checked out.
    pub(crate) revision: R,
}

/// Why a checked out tree could not be read or built.
#[derive(Debug, thiserror::Error)]
pub enum TreeError {
    /// The Docker build of the checkout failed.
    #[error("build source image")]
    Build(#[source] DockerError),
    /// A manifest path leaves the repository.
    #[error("path must remain within the repository root")]
    PathOutside,
    /// The checkout's root could not be resolved.
    #[error("locate checkout root")]
    LocateRoot(#[source] io::Error),
    /// A repository file could not be resolved.
    #[error("locate repository file")]
    LocateFile(#[source] io::Error),
    /// A path resolves outside the checkout, or into `.git`.
    #[error("repository path escapes the checkout")]
    PathEscapes,
}

impl TreeError {
    /// Whether the checkout root or a repository file was missing.
    #[must_use]
    pub(crate) fn not_found(&self) -> bool {
        matches!(
            self,
            Self::LocateRoot(error) | Self::LocateFile(error)
                if error.kind() == io::ErrorKind::NotFound
        )
    }
}

impl<R> Checkout<R> {
    /// Holds the directory and its disk reservation until the reader is done.
    pub(crate) fn new(directory: Scratch, disk: crate::git::DiskReservation, revision: R) -> Self {
        Self {
            directory,
            _disk: disk,
            revision,
        }
    }

    /// Builds the checkout's image, labelled for `owner`, queued with
    /// `priority`, and following `unavailable` while the build machine can't
    /// be reached, streaming Docker's output into `log` when supplied.
    /// Returns the built image, and how it was built.
    pub(crate) async fn build(
        &self,
        build: &piqueld_core::manifest::ValidatedBuild,
        (owner, priority, unavailable): (
            &piqueld_core::InstanceId,
            piqueld_docker::BuildPriority,
            piqueld_core::build_machine::WhenUnavailable,
        ),
        docker: &impl piqueld_docker::DockerApi,
        log: Option<&dyn OutputLog>,
    ) -> Result<piqueld_docker::Built, TreeError> {
        let piqueld_core::manifest::ValidatedBuild::Docker {
            dockerfile,
            context,
            args,
            target,
        } = build;
        let build = piqueld_docker::ImageBuild {
            owner,
            dockerfile: self.path(dockerfile).await?,
            context: self.path(context).await?,
            args,
            target: target.as_deref(),
            priority,
            unavailable,
        };
        docker
            .build_image(&build, log)
            .await
            .map_err(TreeError::Build)
    }

    /// Working tree root inside the temporary directory.
    pub(crate) fn root(&self) -> PathBuf {
        self.directory.path().join("repository")
    }

    /// Resolves a repository-relative path to an existing canonical path inside
    /// the working tree. Rejects paths that escape it or resolve into `.git`.
    ///
    /// ```text
    /// "./Dockerfile"       -> <checkout>/repository/Dockerfile
    /// "../Dockerfile"      -> error (leaves the repository)
    /// "link-to-etc/passwd" -> error (symlink escapes the checkout)
    /// ```
    pub(crate) async fn path(&self, relative: &str) -> Result<PathBuf, TreeError> {
        if !valid_repository_path(relative) {
            return Err(TreeError::PathOutside);
        }
        let root = tokio::fs::canonicalize(self.root())
            .await
            .map_err(TreeError::LocateRoot)?;
        let path = tokio::fs::canonicalize(root.join(relative))
            .await
            .map_err(TreeError::LocateFile)?;
        if !path.starts_with(&root) || path.starts_with(root.join(".git")) {
            return Err(TreeError::PathEscapes);
        }
        Ok(path)
    }
}
