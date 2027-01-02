//! Isolated, bounded Git checkouts (see [`Checkouts`]) and branch listings,
//! and the snapshots of local worktrees deployments check out instead (see
//! [`snapshot`]). No shared mutable repository or credential store.

mod budget;
mod error;
pub(crate) mod snapshot;
pub(crate) mod ssh;

use crate::repository::Scratch;
pub(crate) use budget::DiskReservation;
pub use error::{GitError, ModeError, SourcesError};
use piqueld_core::api::BranchState;
use piqueld_core::manifest::{GitRepository, GitTransport};
use piqueld_core::wait;
use piqueld_core::{GitCommit, ValidationErrors};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{collections::BTreeMap, time::Duration};
use tokio::process::Command;
use tokio::sync::Semaphore;

/// The credentials for one Git command.
pub(crate) enum GitAccess {
    /// An installation token when available, otherwise Git's usual credentials.
    Github(crate::github::GitAccess),
    /// The managed key and trusted host keys.
    Ssh(ssh::SshIdentity),
}

impl GitAccess {
    /// Sets the authentication environment for this command.
    fn apply(&self, command: &mut Command) {
        match self {
            Self::Github(access) => access.apply(command),
            Self::Ssh(identity) => identity.apply(command),
        }
    }
}

/// Where deployments get their Git sources: the checkouts they read
/// manifests from and build in, and the snapshots uploaded from local
/// worktrees, in the daemon's data directory. One per daemon, shared by the
/// API service, which receives snapshots, and the controller.
pub struct Sources {
    /// Admission for every Git checkout, made in `checkouts/`.
    checkouts: Arc<Checkouts>,
    /// Snapshots uploaded from local worktrees, kept in `snapshots/`.
    snapshots: snapshot::Snapshots,
    /// The GitHub App, which Git reads private repositories as.
    github: Arc<crate::github::Github>,
    /// The SSH hosts Git signs in to with their own key.
    ssh: Arc<ssh::SshHosts>,
}

impl Sources {
    /// The data directory's entry holding Git checkouts, a cache of the
    /// repositories applications build from.
    pub const CHECKOUTS: &str = "checkouts";
    /// The data directory's entry holding the snapshots of local changes that
    /// previews deploy.
    pub const SNAPSHOTS: &str = "snapshots";

    /// Opens `checkouts/` and `snapshots/` in `directory`, removing what a
    /// previous process left in progress, with checkouts within `store`'s
    /// `checkouts.max_bytes` now ([`Checkouts::resize`] changes it). Git
    /// reads the github.com repositories the GitHub App connected in `store`
    /// is installed on as the app.
    ///
    /// # Errors
    /// Returns the file system error preparing either directory, or the
    /// GitHub client's initialization error.
    pub async fn open(
        directory: &Path,
        store: Arc<piqueld_store::Store>,
    ) -> Result<Self, SourcesError> {
        Self::open_with_ssh(
            directory,
            store,
            &piqueld_config::CheckoutsConfig::default(),
        )
        .await
    }

    /// Opens the checkout and snapshot directories with the configured SSH hosts.
    pub(crate) async fn open_with_ssh(
        directory: &Path,
        store: Arc<piqueld_store::Store>,
        hosts: &piqueld_config::CheckoutsConfig,
    ) -> Result<Self, SourcesError> {
        let max_bytes = store.settings().checkouts.max_bytes();
        let github = Arc::new(crate::github::Github::new(Arc::clone(&store))?);
        let ssh = Arc::new(ssh::SshHosts::new(store, hosts).await?);
        let checkouts = Checkouts::open(directory.join(Self::CHECKOUTS), max_bytes)
            .await?
            .with_github(Arc::clone(&github))
            .with_ssh(Arc::clone(&ssh));
        Ok(Self {
            checkouts: Arc::new(checkouts),
            snapshots: snapshot::Snapshots::open(directory.join(Self::SNAPSHOTS)).await?,
            github,
            ssh,
        })
    }

    /// The SSH hosts Git signs in to with their own key.
    pub(crate) const fn ssh(&self) -> &Arc<ssh::SshHosts> {
        &self.ssh
    }

    /// The same sources, with `github` as [`Self::github`]. Checkouts keep the
    /// client they were opened with.
    #[cfg(test)]
    pub(crate) fn with_github(self, github: Arc<crate::github::Github>) -> Self {
        Self { github, ..self }
    }

    /// Routes the browser fixture's GitHub App requests to its loopback server.
    #[cfg(feature = "fake-docker")]
    #[must_use]
    pub fn with_local_github(mut self, port: u16, store: Arc<piqueld_store::Store>) -> Self {
        self.github = Arc::new(crate::github::Github::with_api(
            reqwest::Client::new(),
            format!("http://127.0.0.1:{port}"),
            store,
        ));
        self
    }

    /// The GitHub App.
    pub(crate) const fn github(&self) -> &Arc<crate::github::Github> {
        &self.github
    }

    /// Admission for every Git checkout.
    pub(crate) const fn checkouts(&self) -> &Arc<Checkouts> {
        &self.checkouts
    }

    /// Snapshots uploaded from local worktrees.
    pub(crate) const fn snapshots(&self) -> &snapshot::Snapshots {
        &self.snapshots
    }

    /// Removes the snapshots no preview's latest deployment uses, finding
    /// those that are in `store` while no upload is being accepted.
    ///
    /// # Errors
    /// Returns a storage or file system error.
    pub(crate) async fn prune_snapshots(
        &self,
        store: &piqueld_store::Store,
    ) -> Result<(), piqueld_store::StoreError> {
        self.snapshots.prune(store.local_snapshot_commits()).await
    }
}

/// Repository inputs shared by a deployment's manifest and service builds.
#[derive(Default)]
pub(crate) struct DeploymentSources {
    /// A preview's local repository, used only for the uploaded commit.
    pub(crate) snapshot: Option<snapshot::SnapshotSource>,
    /// Branch heads shared by this preparation, including any restored on retry.
    pub(crate) revisions: crate::repository::Revisions<GitCommit>,
}

impl DeploymentSources {
    /// Reads a service's source, or the manifest, at its deployment revision.
    pub(crate) async fn checkout(
        &self,
        provider: &Checkouts,
        repository: &GitRepository,
        log: Option<&dyn piqueld_docker::command::OutputLog>,
    ) -> Result<Checkout, GitError> {
        let repository = snapshot::SnapshotSource::checkout(self.snapshot.as_ref(), repository);
        self.revisions.checkout(provider, repository, log).await
    }
}

/// The branch heads of a remote repository, listed with `git ls-remote`.
pub(crate) struct Heads {
    /// The repository listed.
    url: String,
    /// Head commit of each branch.
    branches: BTreeMap<String, String>,
}

impl Heads {
    /// Longest a listing may take, with the GitHub App's token, before it
    /// counts as failed, well within a client's 30-second request budget so
    /// it still gets `unknown` branch states. Its process group, Git's
    /// helpers included, is then killed.
    const TIMEOUT: Duration = Duration::from_secs(10);
    /// Most output a listing may produce: tens of thousands of branches.
    const OUTPUT_LIMIT: usize = 16 * 1024 * 1024;

    /// Lists every branch of `url` with its head commit, with `access`. Any
    /// repository, network, or authentication failure is an error, never an
    /// empty listing, so a branch only counts as gone when the repository
    /// answered.
    async fn list(url: &str, access: &GitAccess) -> Result<Self, GitError> {
        let mut command = Checkout::command();
        access.apply(&mut command);
        command.args(["ls-remote", "--heads", "--"]).arg(url);
        let output = piqueld_docker::command::LoggedCommand::output(
            &mut command,
            "list Git branches",
            Self::OUTPUT_LIMIT,
        )
        .await
        .map_err(|error| {
            log_error!(WARN, error, "git ls-remote failed");
            match error.failure() {
                Some(failure) => GitError::ListFailed {
                    status: failure.status,
                },
                None => GitError::ListNotRun,
            }
        })?;
        let mut heads = BTreeMap::new();
        for line in String::from_utf8(output)
            .map_err(GitError::DecodeListing)?
            .lines()
        {
            let (commit, reference) = line.split_once('\t').ok_or(GitError::ParseListing)?;
            if let Some(branch) = reference.strip_prefix("refs/heads/") {
                heads.insert(branch.to_owned(), commit.to_owned());
            }
        }
        Ok(Self {
            url: url.to_owned(),
            branches: heads,
        })
    }

    /// Heads listed some other way, for tests.
    #[cfg(test)]
    pub(crate) fn new(url: &str, branches: impl IntoIterator<Item = (String, String)>) -> Self {
        Self {
            url: url.to_owned(),
            branches: branches.into_iter().collect(),
        }
    }

    /// The repository listed, which a branch state only describes.
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// The commit at `branch`'s head, unless the repository has no such branch.
    pub(crate) fn head(&self, branch: &str) -> Option<&str> {
        self.branches.get(branch).map(String::as_str)
    }

    /// Where `branch` is compared with `fetched`, the commit a preview last
    /// fetched its manifest from.
    pub(crate) fn state(&self, branch: &str, fetched: Option<&str>) -> BranchState {
        match (self.head(branch), fetched) {
            (None, _) => BranchState::Gone,
            (Some(head), Some(deployed)) if head != deployed => BranchState::Moved {
                head: head.to_owned(),
                deployed: deployed.to_owned(),
            },
            (Some(head), _) => BranchState::Exists {
                head: head.to_owned(),
            },
        }
    }
}

/// Branch listings for reads: one `git ls-remote` per repository at a
/// time, shared by every read that arrived while it ran, and at most
/// [`Self::LISTING`] at once, so frequent reads never fork a process each.
/// A listing is never reused once a later read arrives, so it is never
/// staler than the read itself, and is dropped once no read waits for it.
pub(crate) struct Listings {
    /// Lists repositories.
    checkouts: Arc<Checkouts>,
    /// Each repository being listed, with its last listing and when it
    /// finished.
    repositories: parking_lot::Mutex<BTreeMap<String, Arc<Repository>>>,
    /// Permits to list.
    listing: Semaphore,
}

/// A finished listing.
type Listed = (std::time::Instant, Arc<Result<Heads, GitError>>);

impl Listings {
    /// Repositories listed at once.
    const LISTING: usize = 4;

    /// Listings made by `checkouts`.
    pub(crate) fn new(checkouts: Arc<Checkouts>) -> Self {
        Self {
            checkouts,
            repositories: parking_lot::Mutex::default(),
            listing: Semaphore::new(Self::LISTING),
        }
    }

    /// Lists `url`'s branches (see [`Checkouts::heads`]), or shares the
    /// listing of a read that was already listing them.
    pub(crate) async fn list(&self, url: &str) -> Arc<Result<Heads, GitError>> {
        let requested = std::time::Instant::now();
        let reader = Reader {
            listings: self,
            url,
            repository: Some(Arc::clone(
                self.repositories.lock().entry(url.to_owned()).or_default(),
            )),
        };
        let mut last = reader.repository().lock().await;
        if let Some((finished, heads)) = &*last
            && *finished > requested
        {
            return Arc::clone(heads);
        }
        let heads = match self.listing.acquire().await {
            Ok(_listing) => self.checkouts.heads(url).await,
            Err(error) => Err(error.into()),
        };
        let heads = Arc::new(heads);
        *last = Some((std::time::Instant::now(), Arc::clone(&heads)));
        heads
    }
}

/// A repository's last listing, and when it finished.
type Repository = tokio::sync::Mutex<Option<Listed>>;

/// A read of [`Listings`], which removes its repository's entry when it
/// is the last to finish, or is cancelled.
struct Reader<'a> {
    /// The listings the read belongs to.
    listings: &'a Listings,
    /// URL of the repository read.
    url: &'a str,
    /// Taken only when dropped.
    repository: Option<Arc<Repository>>,
}

impl Reader<'_> {
    /// The repository being read.
    #[expect(clippy::expect_used, reason = "Only `Drop` takes the repository.")]
    fn repository(&self) -> &Repository {
        self.repository
            .as_deref()
            .expect("taken only when the reader is dropped")
    }
}

impl Drop for Reader<'_> {
    fn drop(&mut self) {
        let mut repositories = self.listings.repositories.lock();
        if let Some(repository) = self.repository.take()
            && Arc::strong_count(&repository) == 2
        {
            drop(repository);
            repositories.remove(self.url);
        }
    }
}

/// Admission for Git checkouts, which every clone goes through: at most
/// [`Self::CLONING`] clones at once, and the files of every checkout held
/// at once, history and working tree, within `checkouts.max_bytes`. A
/// clone is stopped once it downloads more than its share of the budget
/// (see [`Self::bounded`]); its tree is then measured before its files are
/// written. A checkout waits until it fits, and one that can't fit, or has
/// more than [`Self::FILES`] files, is refused. Clones in progress are not
/// counted, so checkouts take at most twice `max_bytes`. A lower
/// `max_bytes` (see [`Self::resize`]) keeps every checkout held, and
/// applies as they are released.
pub(crate) struct Checkouts {
    /// Where checkouts are made: `<data_dir>/checkouts`, emptied at startup.
    root: PathBuf,
    /// Permits to clone, held until the clone is checked out, even while it
    /// waits for `disk`: its download isn't counted there yet, so these
    /// bound what waiting clones take.
    cloning: Semaphore,
    /// The bytes of history and working tree each [`Checkout`] holds.
    disk: Arc<budget::DiskBudget>,
    /// The GitHub App Git reads github.com repositories as; without it,
    /// every repository is read anonymously.
    github: Option<Arc<crate::github::Github>>,
    /// The SSH hosts Git signs in to with their own key.
    ssh: Option<Arc<ssh::SshHosts>>,
}

/// A checkout, or a download, larger than [`Checkouts`] admits.
#[derive(Debug, thiserror::Error)]
#[error("it takes more than {limit} bytes, or has more than {files} files", files = Checkouts::FILES)]
pub struct TreeTooLarge {
    /// `checkouts.max_bytes`.
    pub(crate) limit: u64,
}

impl Checkouts {
    /// Clones at once, each downloading at most this share of `max_bytes`.
    const CLONING: usize = 4;
    /// How often a download's size is checked.
    const WATCH: Duration = Duration::from_millis(100);
    /// Applied before checking out, overriding the repository's own
    /// attributes so files are checked out as committed: no filter driver,
    /// encoding, line-ending, or `ident` conversion runs or grows them.
    const ATTRIBUTES: &str = "* -text -filter -working-tree-encoding -ident\n";
    /// Most files one working tree may have.
    pub(crate) const FILES: usize = 500_000;

    /// Opens `root`, removing checkouts a previous process left behind, with
    /// checkouts within `max_bytes`.
    pub(crate) async fn open(
        root: PathBuf,
        max_bytes: std::num::NonZeroU64,
    ) -> std::io::Result<Self> {
        Self::recreate(&root).await?;
        Ok(Self::new(root, max_bytes))
    }

    /// Checkouts in `root` within `max_bytes`.
    fn new(root: PathBuf, max_bytes: std::num::NonZeroU64) -> Self {
        Self {
            root,
            cloning: Semaphore::new(Self::CLONING),
            disk: budget::DiskBudget::new(max_bytes),
            github: None,
            ssh: None,
        }
    }

    /// Empties `directory`, removing whatever a previous process left in it,
    /// and creates it, with its parents, when missing.
    pub(crate) async fn recreate(directory: &Path) -> std::io::Result<()> {
        match tokio::fs::remove_dir_all(directory).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        tokio::fs::create_dir_all(directory).await
    }

    /// Sets the disk limit without evicting held checkouts. Requests larger
    /// than `max_bytes` fail. The rest proceed in order as space permits.
    pub(crate) fn resize(&self, max_bytes: std::num::NonZeroU64) {
        self.disk.resize(max_bytes);
    }

    /// The same checkouts, reading github.com repositories as `github`'s app.
    #[must_use]
    pub(crate) fn with_github(self, github: Arc<crate::github::Github>) -> Self {
        Self {
            github: Some(github),
            ..self
        }
    }

    /// The same checkouts, signing in to SSH hosts `ssh` sets with their key.
    #[must_use]
    pub(crate) fn with_ssh(self, ssh: Arc<ssh::SshHosts>) -> Self {
        Self {
            ssh: Some(ssh),
            ..self
        }
    }

    /// Chooses credentials for `url` using the same Git context as the transfer.
    async fn access(&self, url: &str, context: Command) -> Result<GitAccess, GitError> {
        if let Some(ssh) = &self.ssh
            && let Some(identity) = ssh.identity(&self.root, url, context).await?
        {
            return Ok(GitAccess::Ssh(identity));
        }
        let github = match &self.github {
            Some(github) => {
                let access: futures_util::future::BoxFuture<'_, _> = Box::pin(github.access(url));
                access.await
            }
            None => crate::github::GitAccess::default(),
        };
        Ok(GitAccess::Github(github))
    }

    /// Lists every branch of `url` with its head commit, within
    /// [`Heads::TIMEOUT`]. Any repository, network, or authentication failure
    /// is an error, never an empty listing, so a branch only counts as gone
    /// when the repository answered.
    pub(crate) async fn heads(&self, url: &str) -> Result<Heads, GitError> {
        tokio::time::timeout(Heads::TIMEOUT, async {
            Heads::list(url, &self.access(url, Checkout::command()).await?).await
        })
        .await
        .map_err(GitError::ListTimedOut)?
    }

    /// Lists branches only for a managed SSH host, returning None otherwise.
    pub(crate) async fn ssh_heads(&self, url: &str) -> Result<Option<Heads>, GitError> {
        tokio::time::timeout(Heads::TIMEOUT, async {
            let access = self.access(url, Checkout::command()).await?;
            match access {
                GitAccess::Ssh(_) => Heads::list(url, &access).await.map(Some),
                GitAccess::Github(_) => Ok(None),
            }
        })
        .await
        .map_err(GitError::ListTimedOut)?
    }

    /// The most bytes all checkouts may take at once now.
    pub(crate) fn max_bytes(&self) -> u64 {
        self.disk.limit()
    }

    /// The refusal of a checkout or download larger than `max_bytes`.
    fn too_large(&self) -> TreeTooLarge {
        TreeTooLarge {
            limit: self.max_bytes(),
        }
    }

    /// Checks out the pinned commit or branch tip in a new directory once it
    /// fits, streaming Git output into `log` when supplied. Records the
    /// commit Git resolved as `HEAD`.
    ///
    /// # Errors
    /// Returns a Git failure, or [`TreeTooLarge`].
    async fn checkout(
        &self,
        repository: &GitRepository,
        log: Option<&dyn piqueld_docker::command::OutputLog>,
    ) -> Result<Checkout, GitError> {
        let mut errors = Vec::new();
        repository.validate("repository", &mut errors);
        if !errors.is_empty() {
            return Err(GitError::InvalidRepository(ValidationErrors(errors)));
        }
        let _cloning = self.cloning.acquire().await?;
        let directory =
            Scratch::create(&self.root, "checkout-").map_err(GitError::CreateDirectory)?;
        let root = directory.path().join("repository");
        let download = Box::pin(self.download(repository, &root, log));
        let share = self.max_bytes() / Self::CLONING as u64;
        Self::bounded(directory.path(), share, download).await?;
        let revision = repository.commit.as_deref().unwrap_or("HEAD");
        let tree = self.measure(&root, revision).await?;
        let bytes = tree.saturating_add(Self::disk_usage(directory.path()).await?);
        let disk = self.disk.reserve(bytes).await?;
        let info = root.join(".git/info");
        tokio::fs::create_dir_all(&info)
            .await
            .map_err(GitError::CreateInfo)?;
        tokio::fs::write(info.join("attributes"), Self::ATTRIBUTES)
            .await
            .map_err(GitError::WriteAttributes)?;
        piqueld_docker::command::LoggedCommand::run_recorded(
            Checkout::command_in(&root).args(["checkout", "--detach", revision, "--"]),
            "checkout Git commit",
            log,
        )
        .await?;
        let commit = Checkout::head(&root).await?;
        let disk = Self::settle(directory.path(), disk).await?;
        let checkout = Checkout::new(directory, disk, commit);
        checkout.restore_modes().await?;
        Ok(checkout)
    }

    /// Checks the disk a checkout in `directory` takes against `disk`, its
    /// reservation, which an estimate may fall short of: it is topped up
    /// without waiting, or the checkout is refused.
    async fn settle(
        directory: &Path,
        mut disk: DiskReservation,
    ) -> Result<DiskReservation, GitError> {
        let needed = Self::disk_usage(directory).await?;
        if let Some(more) = needed.checked_sub(disk.bytes()).filter(|more| *more > 0) {
            disk.grow(more)?;
        }
        Ok(disk)
    }

    /// The bytes `revision`'s working tree takes in the repository at
    /// `repository`, each file and directory charged
    /// `SnapshotLimits::file_cost`, read from object headers without
    /// writing a file.
    ///
    /// # Errors
    /// Returns a Git failure, or [`TreeTooLarge`] when it takes more than
    /// `checkouts.max_bytes` or has more than [`Self::FILES`] files.
    pub(crate) async fn measure(&self, repository: &Path, revision: &str) -> Result<u64, GitError> {
        let mut command = Checkout::command_in(repository);
        command.args([
            "ls-tree",
            "-r",
            "-t",
            "--format=%(objecttype) %(objectsize)",
            "--end-of-options",
            revision,
        ]);
        let output = piqueld_docker::command::LoggedCommand::output(
            &mut command,
            "measure Git tree",
            Self::FILES * 28,
        )
        .await
        .map_err(|error| match error.limit() {
            Some(_) => self.too_large().into(),
            None => GitError::Command(error),
        })?;
        let output = String::from_utf8(output).map_err(GitError::DecodeSizes)?;
        let (mut bytes, limit) = (0_u64, self.max_bytes());
        for (files, entry) in output.lines().enumerate() {
            let size = match entry.split_once(' ') {
                Some(("blob", size)) => size.parse().map_err(GitError::ParseSize)?,
                _ => 0,
            };
            let cost = piqueld_core::api::SnapshotLimits::file_cost(size);
            bytes = bytes.saturating_add(cost);
            if files >= Self::FILES || bytes > limit {
                return Err(self.too_large().into());
            }
        }
        Ok(bytes)
    }

    /// Downloads the branch tip or pinned commit into `root` without checking
    /// it out. If fetching the pin fails, fetches all branch histories.
    /// The caller checks that the requested commit is present.
    async fn download(
        &self,
        repository: &GitRepository,
        root: &Path,
        log: Option<&dyn piqueld_docker::command::OutputLog>,
    ) -> Result<(), GitError> {
        use piqueld_docker::command::LoggedCommand;

        let Some(commit) = &repository.commit else {
            tokio::fs::create_dir(root)
                .await
                .map_err(GitError::CreateDirectory)?;
            let access = self
                .access(
                    &repository.url,
                    Checkout::clone_context(root, &repository.url),
                )
                .await?;
            let mut clone = Checkout::command();
            access.apply(&mut clone);
            clone
                .args([
                    "clone",
                    "--no-checkout",
                    "--single-branch",
                    "--depth=1",
                    "--no-local",
                    "--branch",
                    &repository.branch,
                    "--",
                    &repository.url,
                ])
                .arg(root);
            LoggedCommand::run_recorded(&mut clone, "clone Git repository", log).await?;
            return Ok(());
        };
        let format = if commit.len() == 64 {
            "--object-format=sha256"
        } else {
            "--object-format=sha1"
        };
        let mut init = Checkout::command();
        init.args(["init", "--quiet", format, "--"]).arg(root);
        LoggedCommand::run_recorded(&mut init, "initialize Git repository", log).await?;
        let access = self
            .access(&repository.url, Checkout::with_git_dir(root))
            .await?;
        let fetch = |options: &[&str], revision: &str| {
            let mut fetch = Checkout::with_git_dir(root);
            access.apply(&mut fetch);
            fetch
                .arg("fetch")
                .args(options)
                .args(["--", &repository.url, revision]);
            fetch
        };
        let pin = "refs/piqueld/pin";
        let pinned = LoggedCommand::run_recorded(
            &mut fetch(&["--depth=1"], &format!("+{commit}:{pin}")),
            "fetch pinned Git commit",
            log,
        )
        .await;
        if pinned.is_ok() {
            LoggedCommand::run_recorded(
                Checkout::command_in(root).args(["update-ref", "-d", pin]),
                "remove temporary Git reference",
                log,
            )
            .await?;
        } else {
            LoggedCommand::run_recorded(
                &mut fetch(&[], "+refs/heads/*:refs/remotes/origin/*"),
                "fetch Git history",
                log,
            )
            .await?;
        }
        let mut remote = Checkout::command_in(root);
        remote.args(["remote", "add", "--", "origin"]);
        if matches!(GitTransport::of(&repository.url), Ok(GitTransport::File))
            && !repository.url.starts_with("file://")
            && let Ok(path) = std::path::absolute(&repository.url)
        {
            remote.arg(path);
        } else {
            remote.arg(&repository.url);
        }
        LoggedCommand::run_recorded(&mut remote, "configure Git remote", log)
            .await
            .map_err(GitError::Command)
    }

    /// Runs `transfer`, which downloads into `directory`, and stops it,
    /// with its process group, once the directory takes more than `limit`
    /// bytes; one that finishes larger fails too.
    ///
    /// # Errors
    /// Returns `transfer`'s error, or [`TreeTooLarge`].
    pub(crate) async fn bounded<T, E: From<TreeTooLarge>>(
        directory: &Path,
        limit: u64,
        transfer: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let watch = async {
            loop {
                wait::pause(Self::WATCH).await;
                if Self::measured(directory)
                    .await
                    .is_some_and(|bytes| bytes > limit)
                {
                    return TreeTooLarge { limit };
                }
            }
        };
        let transferred = tokio::select! {
            result = transfer => result?,
            too_large = watch => return Err(too_large.into()),
        };
        match Self::measured(directory).await {
            Some(bytes) if bytes <= limit => Ok(transferred),
            _ => Err(TreeTooLarge { limit }.into()),
        }
    }

    /// The [disk usage](Self::disk_usage) of a download in `directory`, or
    /// none, logged, when it can't be measured.
    async fn measured(directory: &Path) -> Option<u64> {
        Self::disk_usage(directory)
            .await
            .inspect_err(|error| log_error!(WARN, *error, "measuring a Git download failed"))
            .ok()
    }

    /// The disk allocated to `directory` and everything under it, which
    /// Git may be writing.
    async fn disk_usage(directory: &Path) -> Result<u64, GitError> {
        let directory = directory.to_owned();
        tokio::task::spawn_blocking(move || {
            use std::os::unix::fs::MetadataExt;
            let gone = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
            let (mut bytes, mut directories) = (0_u64, vec![directory]);
            while let Some(directory) = directories.pop() {
                let entries = match std::fs::read_dir(&directory) {
                    Err(error) if gone(&error) => continue,
                    entries => entries?,
                };
                for entry in entries {
                    let metadata =
                        match entry.and_then(|entry| Ok((entry.path(), entry.metadata()?))) {
                            Err(error) if gone(&error) => continue,
                            metadata => metadata?,
                        };
                    let (path, metadata) = metadata;
                    bytes = bytes.saturating_add(metadata.blocks().saturating_mul(512));
                    if metadata.is_dir() {
                        directories.push(path);
                    }
                }
            }
            Ok(bytes)
        })
        .await
        .map_err(GitError::MeasureTask)?
        .map_err(GitError::DiskUsage)
    }
}

/// A Git working tree at its resolved commit.
pub(crate) type Checkout = crate::repository::Checkout<GitCommit>;

impl crate::repository::Provider for Checkouts {
    type Source = GitRepository;
    type Revision = GitCommit;
    type Error = GitError;

    fn tracking(source: &GitRepository) -> Option<(&str, &str)> {
        source
            .commit
            .is_none()
            .then_some((&source.url, &source.branch))
    }

    async fn materialize(
        &self,
        source: &GitRepository,
        pin: Option<&GitCommit>,
        log: Option<&dyn piqueld_docker::command::OutputLog>,
    ) -> Result<Checkout, GitError> {
        let pinned = pin.map(|commit| {
            source.at(&piqueld_core::manifest::ManifestRevision::Commit(
                commit.to_string(),
            ))
        });
        self.checkout(pinned.as_ref().unwrap_or(source), log).await
    }
}

impl Checkout {
    /// Most memory one Git allocation may take, such as an object being
    /// inflated or resolved from its deltas: a small pack can describe huge
    /// objects. Larger files are streamed instead (`core.bigFileThreshold`).
    const ALLOC_LIMIT: &str = "1g";

    /// Builds a hardened `git` command: restricted transports, no interactive
    /// prompts, hooks disabled, system configuration ignored, allocations within
    /// [`Self::ALLOC_LIMIT`], and killed if the future is dropped.
    fn command() -> Command {
        let mut command = Command::new("git");
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", GitTransport::allow_protocol())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .env("GIT_ALLOC_LIMIT", Self::ALLOC_LIMIT);
        command.args(["-c", "core.hooksPath=/dev/null"]);
        command.kill_on_drop(true);
        command
    }

    /// Selects the checkout's Git directory for fetches and conditional
    /// configuration, including before clone when only `root` exists.
    fn with_git_dir(root: &Path) -> Command {
        let mut command = Self::command();
        command.arg("--git-dir").arg(root.join(".git"));
        command
    }

    /// Includes the origin URL that clone writes before reading conditional
    /// configuration for the transfer.
    fn clone_context(root: &Path, url: &str) -> Command {
        let mut command = Self::with_git_dir(root);
        command.arg("-c").arg(format!("remote.origin.url={url}"));
        command
    }

    /// A hardened `git` command (see [`Self::command`]) run in the
    /// repository at `directory`.
    pub(crate) fn command_in(directory: &Path) -> Command {
        let mut command = Self::command();
        command.arg("-C").arg(directory);
        command
    }

    /// The full commit hash `HEAD` resolves to in the repository at `root`.
    async fn head(root: &Path) -> Result<GitCommit, GitError> {
        let output = Self::command_in(root)
            .args(["rev-parse", "HEAD"])
            .output()
            .await
            .map_err(GitError::ResolveCommit)?;
        if !output.status.success() {
            return Err(GitError::NoCommit);
        }
        let commit = String::from_utf8(output.stdout).map_err(GitError::DecodeCommit)?;
        GitCommit::parse(commit.trim()).map_err(GitError::InvalidCommit)
    }

    /// Gives the working tree the modes Git records, whatever the daemon's
    /// umask (`UMask=0077` in the NixOS module checks files out `0600`):
    /// directories and executables `0755`, other files `0644`. Images copy
    /// these modes, so a service running as an unprivileged user can read
    /// the files it was built with. The checkout's temporary directory stays
    /// private, and so does `.git`; symlinks are left alone.
    async fn restore_modes(&self) -> Result<(), GitError> {
        let root = self.root();
        tokio::task::spawn_blocking(move || {
            use std::os::unix::fs::PermissionsExt;
            let set = |path: &Path, mode| {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(
                    |source| ModeError {
                        action: "set the mode of",
                        path: path.to_owned(),
                        source,
                    },
                )
            };
            let mut directories = vec![root.clone()];
            while let Some(directory) = directories.pop() {
                set(&directory, 0o755)?;
                let read = |source| ModeError {
                    action: "read",
                    path: directory.clone(),
                    source,
                };
                let entries = std::fs::read_dir(&directory).map_err(read)?;
                for entry in entries {
                    let entry = entry.map_err(read)?;
                    let path = entry.path();
                    let metadata = entry.metadata().map_err(|source| ModeError {
                        action: "read the mode of",
                        path: path.clone(),
                        source,
                    })?;
                    if metadata.is_dir() && path != root.join(".git") {
                        directories.push(path);
                    } else if metadata.is_file() {
                        let executable = metadata.permissions().mode() & 0o100 != 0;
                        set(&path, if executable { 0o755 } else { 0o644 })?;
                    }
                }
            }
            Ok(())
        })
        .await
        .map_err(GitError::RestoreTask)?
        .map_err(GitError::RestoreModes)
    }
}

#[cfg(test)]
mod tests;
