//! Why a Git listing or checkout fails.

use super::TreeTooLarge;
use piqueld_core::{GitCommitError, ValidationErrors};
use piqueld_docker::command::CommandError;
use std::{io, num::ParseIntError, path::PathBuf, process::ExitStatus, string::FromUtf8Error};
use thiserror::Error;
use tokio::{sync::AcquireError, task::JoinError, time::error::Elapsed};

/// A step of restoring a checkout's modes that failed.
#[derive(Debug, Error)]
#[error("{action} {}", path.display())]
pub struct ModeError {
    /// What was attempted, such as `set the mode of`.
    pub(super) action: &'static str,
    /// The file or directory.
    pub(super) path: PathBuf,
    /// The file system failure.
    #[source]
    pub(super) source: io::Error,
}

/// Why the Git sources could not be opened.
#[derive(Debug, Error)]
pub enum SourcesError {
    /// A configured repository's deploy key could not be read.
    #[error("read the deploy key for SSH repository {0}")]
    SshKey(
        Box<piqueld_core::api::SshRepository>,
        #[source] super::ssh::OpenSshError,
    ),
    /// The checkouts or snapshots directory could not be prepared.
    #[error("failed to prepare the Git checkouts and snapshots directories")]
    Directory(#[from] io::Error),
    /// The GitHub API client could not be built.
    #[error("initialize the GitHub API client")]
    GithubClient(#[from] reqwest::Error),
}

/// Why a Git listing or checkout failed.
#[derive(Debug, Error)]
pub enum GitError {
    /// Git returned an unreadable repository URL.
    #[error("could not resolve Git repository URL")]
    ResolveUrl,
    /// The configured host was removed without saved server keys.
    #[error("verify the SSH host keys before reading this repository")]
    MissingTrust,
    /// A Git rewrite would change the managed SSH endpoint.
    #[error("Git rewrites the repository URL away from its managed SSH repository")]
    SshRewrite,
    /// The saved SSH key could not be opened.
    #[error("could not read the managed SSH key")]
    SshKey(#[source] Box<piqueld_store::StoreError>),
    /// A managed SSH identity could not be prepared.
    #[error("could not prepare the managed SSH key")]
    SshIdentity(#[source] io::Error),
    /// `git ls-remote`, with the GitHub App's token, outlived
    /// [`Heads::TIMEOUT`](super::Heads).
    #[error("git ls-remote timed out")]
    ListTimedOut(#[source] Elapsed),
    /// `git ls-remote` exited unsuccessfully. Git's output, which can name
    /// the repository's credentials, is logged and never carried here.
    #[error("git ls-remote failed ({status})")]
    ListFailed {
        /// How it exited.
        status: ExitStatus,
    },
    /// `git ls-remote` did not run to completion. The cause is logged and
    /// never carried here.
    #[error("git ls-remote could not run")]
    ListNotRun,
    /// The listing is not UTF-8.
    #[error("decode git ls-remote output")]
    DecodeListing(#[source] FromUtf8Error),
    /// A listing line has no tab between its commit and reference.
    #[error("parse git ls-remote output")]
    ParseListing,
    /// The application has no manifest repository to list.
    #[error("the application has no manifest repository")]
    NoManifestRepository,
    /// The repository configuration fails validation.
    #[error("invalid Git repository configuration")]
    InvalidRepository(#[source] ValidationErrors),
    /// The checkout or listing semaphore was closed.
    #[error("{0}")]
    Admission(#[from] AcquireError),
    /// The checkout's temporary directory could not be created.
    #[error("create Git checkout directory")]
    CreateDirectory(#[source] io::Error),
    /// A Git command failed.
    #[error("{0}")]
    Command(#[from] CommandError),
    /// The checkout is larger than admitted.
    #[error("{0}")]
    TooLarge(#[from] TreeTooLarge),
    /// `.git/info` could not be created.
    #[error("create Git info directory")]
    CreateInfo(#[source] io::Error),
    /// The checkout attributes could not be written.
    #[error("write Git checkout attributes")]
    WriteAttributes(#[source] io::Error),
    /// The tree sizes are not UTF-8.
    #[error("decode Git tree sizes")]
    DecodeSizes(#[source] FromUtf8Error),
    /// A blob size is not a number.
    #[error("parse a Git blob size")]
    ParseSize(#[source] ParseIntError),
    /// Walking the checkout to measure it failed.
    #[error("{0}")]
    DiskUsage(#[source] io::Error),
    /// The measuring task failed.
    #[error("measure Git checkout")]
    MeasureTask(#[source] JoinError),
    /// `git rev-parse HEAD` could not run.
    #[error("resolve Git commit")]
    ResolveCommit(#[source] io::Error),
    /// `git rev-parse HEAD` printed something that is not UTF-8.
    #[error("decode Git commit")]
    DecodeCommit(#[source] FromUtf8Error),
    /// `git rev-parse HEAD` exited unsuccessfully.
    #[error("Git did not resolve a full commit hash")]
    NoCommit,
    /// `HEAD` resolved to something that is not a full commit hash.
    #[error("Git did not resolve a full commit hash")]
    InvalidCommit(#[source] GitCommitError),
    /// The checkout's modes could not be restored.
    #[error("restore Git checkout modes")]
    RestoreModes(#[source] ModeError),
    /// The mode-restoring task failed.
    #[error("join the Git checkout mode restoration")]
    RestoreTask(#[source] JoinError),
}
