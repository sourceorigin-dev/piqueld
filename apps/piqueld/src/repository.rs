//! Repository contents for one deployment.

use piqueld_core::manifest::valid_repository_path;
use piqueld_docker::{DockerError, command::OutputLog};
use std::{io, path::PathBuf};

/// A private working tree and the immutable revision it contains.
pub(crate) struct Checkout<R> {
    /// Temporary directory removed when the checkout is dropped.
    directory: tempfile::TempDir,
    /// Disk reservation released after the directory is removed.
    _disk: tokio::sync::OwnedSemaphorePermit,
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
    pub(crate) fn new(
        directory: tempfile::TempDir,
        disk: tokio::sync::OwnedSemaphorePermit,
        revision: R,
    ) -> Self {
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
