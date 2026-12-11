//! Editing repository-backed applications.

use super::{EditFlags, RepositoryPathArgs, RepositoryUrlArgs, SyncMode};
use crate::{error::Result, output::Console};
use clap::{Args, Subcommand};
use piqueld_client::{
    Client, GitRepository, RepositoryManifest, edit::ApplicationEdit, sync::RepositorySync,
};

/// An application's repository connection, and how its edit is saved.
#[derive(Debug, Args)]
pub(crate) struct RepositoryTarget {
    /// Application name or stable ID.
    app: String,
    /// How to check, confirm and save the edit.
    #[command(flatten)]
    flags: EditFlags,
}
/// `piquelctl app repository` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum RepositoryCommand {
    /// Connect the application to a manifest file in a Git repository.
    ///
    /// Deployments then fetch the manifest from the repository. Every
    /// environment follows `--branch`, as do environments created later
    /// without their own, unless the manifest declares the environment's
    /// branch. Change an environment's branch with `env branch`. You can
    /// still edit the application: deployments of the connection's branch
    /// deploy your edits until a push changes the manifest file.
    Connect {
        /// The application to connect.
        #[command(flatten)]
        target: RepositoryTarget,
        /// Git clone URL, or a path on the daemon's host.
        #[arg(id = "repository_url", value_name = "URL")]
        url: String,
        /// Path of the manifest file, relative to the repository root.
        path: String,
        /// Branch the environments follow.
        #[arg(long, default_value = "main")]
        branch: String,
        /// Pin this full commit hash instead of following the branch.
        #[arg(long)]
        commit: Option<String>,
        /// Whether the connection deploys pushes.
        #[command(flatten)]
        sync: ConnectSync,
    },
    /// Stop reading the manifest from Git, keeping the saved manifest.
    ///
    /// Edits are kept, and environments that followed a branch deploy the
    /// saved manifest. Declared environments lose their `branch`, `commit`
    /// and `sync`. It
    /// fails while services mount files from the repository: give them
    /// inline content first.
    Disconnect(RepositoryTarget),
    /// Change the repository every environment fetches the manifest from.
    Url(RepositoryUrlArgs),
    /// Change the manifest file every environment reads.
    Path(RepositoryPathArgs),
    /// Choose whether environments and previews deploy pushes.
    ///
    /// While sync is on, every preview, and every environment that opted in
    /// with `env sync` and follows an unpinned branch, redeploys when its
    /// branch moves past the head of its last deployment.
    Sync {
        /// The application to change.
        #[command(flatten)]
        target: RepositoryTarget,
        /// How pushes are detected.
        #[command(flatten)]
        sync: SyncSetting,
    },
    /// Discard the edits made since the manifest was last read from the
    /// repository, saving that manifest again.
    ///
    /// `app show` lists the edits. Deployments of the connection's branch
    /// then deploy the manifest as read, until a push changes it.
    Reset(RepositoryTarget),
}

/// Flags that choose how `connect` detects pushes.
#[derive(Debug, Args)]
struct ConnectSyncFlags {
    /// Whether to deploy pushes, as `app repository sync` sets it.
    #[arg(
        long = "sync",
        value_name = "MODE",
        value_parser = SyncMode::parser(),
        default_value = "off"
    )]
    mode: SyncMode,
    /// Seconds between polls with `--sync poll`, from 60 to 86400. By
    /// default, 300.
    #[arg(long, value_name = "SECONDS")]
    interval: Option<u32>,
}
/// The push setting `connect` saves with the connection.
#[derive(Debug)]
pub(crate) struct ConnectSync(RepositorySync);
crate::cli::parsed_args!(ConnectSync, ConnectSyncFlags, |flags: ConnectSyncFlags| {
    flags.mode.with_interval(flags.interval).map(ConnectSync)
});
/// Flags that choose how `sync` detects pushes.
#[derive(Debug, Args)]
struct SyncFlags {
    /// How to detect pushes.
    #[arg(value_parser = SyncMode::parser())]
    mode: SyncMode,
    /// Seconds between polls with `poll`, from 60 to 86400. By default,
    /// 300.
    #[arg(long, value_name = "SECONDS")]
    interval: Option<u32>,
}
/// The push setting `sync` saves.
#[derive(Debug)]
pub(crate) struct SyncSetting(RepositorySync);
crate::cli::parsed_args!(SyncSetting, SyncFlags, |flags: SyncFlags| {
    flags.mode.with_interval(flags.interval).map(SyncSetting)
});

impl RepositoryCommand {
    /// Saves a manifest repository connection, disconnection, or single-field change.
    pub(crate) async fn run(&self, client: &Client, console: &mut Console) -> Result<()> {
        let (target, edit) = match self {
            Self::Connect {
                target,
                url,
                path,
                branch,
                commit,
                sync: ConnectSync(sync),
            } => (
                target,
                ApplicationEdit::Repository(Some(RepositoryManifest {
                    repository: GitRepository {
                        url: url.clone(),
                        branch: branch.clone(),
                        commit: commit.clone(),
                    },
                    path: path.clone(),
                    sync: *sync,
                })),
            ),
            Self::Sync {
                target,
                sync: SyncSetting(sync),
            } => (target, ApplicationEdit::RepositorySync(*sync)),
            Self::Reset(target) => return target.flags.reset(client, console, &target.app).await,
            Self::Disconnect(target) => (target, ApplicationEdit::Repository(None)),
            Self::Url(args) => (
                &args.target,
                ApplicationEdit::RepositoryUrl(args.value.clone()),
            ),
            Self::Path(args) => (
                &args.target,
                ApplicationEdit::RepositoryPath(args.value.clone()),
            ),
        };
        target.flags.save(client, console, &target.app, &edit).await
    }
}
