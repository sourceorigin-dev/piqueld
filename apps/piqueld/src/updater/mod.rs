//! `piqueld update`: installs a published build on a host the install script
//! set up, or with NixOS's managed updates ([`Layout::managed`]), and rolls
//! it back, as root. It reports each step as a `tracing` event, and records
//! each run in [`RUN_FILE`], which the daemon reports.
//!
//! Each build lives in its own directory, such as
//! `/usr/local/lib/piqueld/0.3.0`. The `current` link names the one that
//! runs, and `previous` the one it replaced, for rollback. The daemon asks
//! for a run with an [`UpdateRequest`] in [`REQUEST_FILE`], which the
//! `piqueld-update.path` unit watches ([`Updater::take_request`]).

use crate::backup::Backups;
use anyhow::{Context, Result, bail, ensure};
use piqueld_config::DaemonConfig;
use piqueld_core::api::{
    InstalledBuild, UpdateAction, UpdateRequest, UpdateRun, UpdateRunPhase, UpdateRunState,
};
use piqueld_core::version::{REPOSITORY_URL, Version};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// The service the install script installs.
const SERVICE: &str = "piqueld";
/// The systemd units each build ships, which the updater installs from it:
/// the service, and the path unit that starts the updater, with its service.
const UNITS: [&str; 3] = [
    "piqueld.service",
    "piqueld-update.service",
    "piqueld-update.path",
];
/// The request file, in the runtime directory, through which the daemon
/// asks for an update or rollback.
pub const REQUEST_FILE: &str = "update-request";
/// The file, in the data directory, where the updater records its latest
/// run.
pub const RUN_FILE: &str = "update.json";
/// The most bytes of a request the updater reads.
const REQUEST_LIMIT: u64 = 4096;
/// Time the restarted daemon may take to answer, migrations included.
const START_TIMEOUT: Duration = Duration::from_mins(3);
/// Time between attempts to reach the restarted daemon.
const START_POLL: Duration = Duration::from_secs(2);
/// Time the daemon may take to answer, longer than a check of its channel.
const DAEMON_TIMEOUT: Duration = Duration::from_mins(1);
/// Time a download may take.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_mins(10);

/// How to change the links by hand, when the updater refuses to.
const BY_HAND_URL: &str = "https://docs.piqueld.dev/user/operations/updates.html#go-back-by-hand";

/// The variable that names the builds directory of NixOS's managed mode
/// (`services.piqueld.managedUpdates`), which the module's launcher sets
/// for the build it runs, or for its package before the first update.
pub const MANAGED_BUILDS: &str = "PIQUELD_MANAGED_BUILDS";
/// The variable that names the managed mode module's package's `piqueld`,
/// which the module's launcher sets too.
pub const MANAGED_PACKAGE: &str = "PIQUELD_MANAGED_PACKAGE";

/// Where builds, the links to them and the service's units are.
#[derive(Clone, Debug)]
pub struct Layout {
    /// The directory holding each build, `current` and `previous`.
    builds: PathBuf,
    /// What the install script's layout adds; absent in NixOS's managed
    /// mode, whose module owns the units and binaries in the `PATH`.
    host: Option<HostFiles>,
    /// The managed mode module's package's `piqueld`, for
    /// [`InstalledBuild::Package`].
    package: Option<PathBuf>,
    /// This process's binary, which the managed mode's launcher chose as it
    /// does the daemon's.
    binary: Option<PathBuf>,
    /// The `systemctl` that controls the service and its units.
    systemctl: PathBuf,
    /// The `setpriv` that restores a backup as the daemon's user.
    setpriv: PathBuf,
    /// Exchanges two paths in one step, if their filesystem can.
    exchange: fn(&Path, &Path) -> std::io::Result<()>,
}

/// The build the managed mode's launcher runs, from [`Layout::launched`].
#[derive(Debug)]
pub struct Launch {
    /// The directory of its `piqueld` and `piquelctl`.
    pub directory: PathBuf,
    /// Why the current build doesn't run, when the package runs instead.
    pub skipped: Option<anyhow::Error>,
}

/// The binaries and units of a host the install script set up, which the
/// updater keeps pointing at the current build.
#[derive(Clone, Debug)]
struct HostFiles {
    /// The directory linking `piqueld` and `piquelctl` to the current build.
    bin: PathBuf,
    /// The directory of systemd units, whose [`UNITS`] each build replaces.
    units: PathBuf,
}

impl Layout {
    /// The install script's: builds in `/usr/local/lib/piqueld`, linked
    /// from `/usr/local/bin`, and units in `/etc/systemd/system`.
    #[must_use]
    pub fn script() -> Self {
        Self {
            builds: PathBuf::from("/usr/local/lib/piqueld"),
            host: Some(HostFiles {
                bin: PathBuf::from("/usr/local/bin"),
                units: PathBuf::from("/etc/systemd/system"),
            }),
            package: None,
            binary: std::env::current_exe().ok(),
            systemctl: PathBuf::from("systemctl"),
            setpriv: PathBuf::from("setpriv"),
            exchange,
        }
    }

    /// NixOS's managed mode's: builds in `builds`, the module's directory.
    /// The module owns the units and binaries, and its package, whose
    /// `piqueld` is `package` when known, runs before the first update.
    #[must_use]
    pub fn managed(builds: PathBuf, package: Option<PathBuf>) -> Self {
        Self {
            builds,
            host: None,
            package,
            binary: std::env::current_exe().ok(),
            systemctl: PathBuf::from("systemctl"),
            setpriv: PathBuf::from("setpriv"),
            exchange,
        }
    }

    /// This process's: the managed mode's when the module's launcher started
    /// it and named its builds in [`MANAGED_BUILDS`], and its package in
    /// [`MANAGED_PACKAGE`], else the install script's.
    #[must_use]
    pub fn detect() -> Self {
        match std::env::var_os(MANAGED_BUILDS) {
            Some(builds) => Self::managed(
                PathBuf::from(builds),
                std::env::var_os(MANAGED_PACKAGE).map(PathBuf::from),
            ),
            None => Self::script(),
        }
    }

    /// Whether the module of NixOS's managed mode owns this host's units and
    /// binaries.
    #[must_use]
    pub fn is_managed(&self) -> bool {
        self.host.is_none()
    }

    /// The directory of the build `version`.
    fn build(&self, version: &str) -> PathBuf {
        self.builds.join(version)
    }

    /// The `piqueld` of the build named `build`, a version or the managed
    /// mode module's package.
    ///
    /// # Errors
    /// Fails for the package when the launcher named none.
    fn daemon(&self, build: &str) -> Result<PathBuf> {
        match InstalledBuild::from(build) {
            InstalledBuild::Package => self
                .package
                .clone()
                .with_context(|| format!("{MANAGED_PACKAGE} names no package")),
            InstalledBuild::Release(version) => Ok(self.build(version).join("piqueld")),
        }
    }

    /// The build a link of [`Self::builds`], `current` or `previous`, names.
    pub(crate) fn linked(&self, link: &str) -> Option<String> {
        fs::read_link(self.builds.join(link))
            .ok()
            .and_then(|target| target.file_name()?.to_str().map(str::to_owned))
    }

    /// The version the build `build`'s daemon reports, which names the
    /// backups it takes.
    fn reported_version(&self, build: &str) -> Result<String> {
        let daemon = self.daemon(build)?;
        let output = Command::new(&daemon)
            .arg("--version")
            .output()
            .with_context(|| format!("run {} --version", daemon.display()))?;
        ensure!(
            output.status.success(),
            "{} --version failed ({}): {}",
            daemon.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let printed = String::from_utf8_lossy(&output.stdout);
        Ok(printed
            .split_whitespace()
            .nth(1)
            .with_context(|| format!("{} printed no version: {printed}", daemon.display()))?
            .to_owned())
    }

    /// Runs the build `build`'s `piqueld check-config` on the daemon's
    /// configuration, `config`.
    fn check_config(&self, build: &str, config: &Path) -> Result<()> {
        let daemon = self.daemon(build)?;
        run(Command::new(&daemon)
            .arg("check-config")
            .arg("--config")
            .arg(config))
        .with_context(|| format!("piqueld {build} rejects {}", config.display()))
    }

    /// Ensures the service would run the build `build`: the module's package
    /// doesn't run instead ([`Self::ensure_current`]), and it accepts the
    /// daemon's configuration, `config`.
    ///
    /// # Errors
    /// Says why the build wouldn't run.
    fn ensure_runs(&self, build: &str, config: &Path) -> Result<()> {
        self.ensure_current(build)?;
        self.check_config(build, config)
    }

    /// Ensures the managed mode's module package doesn't run instead of the
    /// build `build`, as it does when it is newer by version number.
    ///
    /// # Errors
    /// Says that the package is newer, or why its version is unknown.
    fn ensure_current(&self, build: &str) -> Result<()> {
        let InstalledBuild::Release(version) = InstalledBuild::from(build) else {
            return Ok(());
        };
        if !self.is_managed() {
            return Ok(());
        }
        let package = self.reported_version(InstalledBuild::Package.name())?;
        ensure!(
            !Version::numbered(&package).is_newer_than(&Version::numbered(version)),
            "the NixOS module's package, piqueld {package}, is newer than piqueld {version}, which the service wouldn't run"
        );
        Ok(())
    }

    /// The build the managed mode's launcher runs: `current`, unless it
    /// wouldn't run ([`Self::ensure_runs`]), or the module's package before
    /// the first update.
    ///
    /// # Errors
    /// Fails outside the managed mode, or when the launcher named no
    /// package.
    pub fn launched(&self, config: &Path) -> Result<Launch> {
        ensure!(
            self.is_managed(),
            "only NixOS's managed updates launch piqueld through its updater"
        );
        let package = self
            .package
            .as_deref()
            .and_then(Path::parent)
            .with_context(|| format!("{MANAGED_PACKAGE} names no package"))?;
        let Some(current) = self.linked("current") else {
            return Ok(Launch {
                directory: package.to_owned(),
                skipped: None,
            });
        };
        Ok(match self.ensure_runs(&current, config) {
            Ok(()) => Launch {
                directory: self.build(&current),
                skipped: None,
            },
            Err(error) => Launch {
                directory: package.to_owned(),
                skipped: Some(error),
            },
        })
    }

    /// The build that runs: `current`, or `None` for the managed mode's
    /// module package, which runs before the first update and when the
    /// launcher runs it instead ([`Self::launched`]). The daemon and the
    /// updater both start through the launcher, so in the managed mode it is
    /// the build of this process's binary.
    pub(crate) fn running(&self) -> Option<String> {
        let current = self.linked("current")?;
        if !self.is_managed() {
            return Some(current);
        }
        let binary = self.binary.as_ref()?.canonicalize().ok()?;
        let build = self.build(&current).canonicalize().ok()?;
        binary.starts_with(build).then_some(current)
    }

    /// The name of the build that runs ([`Self::running`]), the module's
    /// package when it isn't `current`.
    fn running_build(&self) -> String {
        self.running()
            .unwrap_or_else(|| InstalledBuild::Package.name().to_owned())
    }

    /// The build a rollback returns to: `previous`, while the current build
    /// runs ([`Self::running`]); when the module's package runs instead,
    /// rolling the system back returns to an older one.
    pub(crate) fn previous(&self) -> Option<String> {
        self.running()?;
        self.linked("previous")
    }

    /// Points the link `link` at `target`, a build's name, in one step, unless
    /// it already is.
    fn link(&self, link: &str, target: impl AsRef<Path>) -> Result<()> {
        let target = target.as_ref();
        if fs::read_link(self.builds.join(link)).is_ok_and(|linked| linked == target) {
            return Ok(());
        }
        replace(&self.builds, link, |staged| {
            std::os::unix::fs::symlink(target, staged)
        })
    }

    /// Exchanges the links `first` and `second` in one step.
    fn exchange(&self, first: &str, second: &str) -> Result<()> {
        (self.exchange)(&self.builds.join(first), &self.builds.join(second)).with_context(|| {
            format!(
                "exchange two links in {}, which ZFS before 2.2 can't",
                self.builds.display()
            )
        })
    }

    /// Tries [`Self::exchange`] on two links of its own.
    ///
    /// # Errors
    /// Says why the builds' filesystem can't, or why the links can't be made.
    fn ensure_exchange(&self) -> Result<()> {
        let links = [".exchange-a", ".exchange-b"];
        let tried = links
            .iter()
            .try_for_each(|link| self.link(link, "nothing"))
            .and_then(|()| self.exchange(links[0], links[1]));
        for link in links {
            remove(&self.builds.join(link))?;
        }
        tried
    }

    /// Points `previous` at `ran`, the build that runs, before `version`
    /// replaces it as `current`. When `previous` names `version`, it exchanges
    /// the links, or leaves `current` to the caller where it can't.
    ///
    /// # Errors
    /// Fails, changing nothing, when `previous` can't be written, or when the
    /// links can't be exchanged and `ran` doesn't answer (`answers`), as
    /// stopping between the links could then lose the last build that worked.
    fn leave(&self, ran: &str, version: &str, answers: bool) -> Result<()> {
        if self.linked("previous").as_deref() == Some(version)
            && self.linked("current").as_deref() == Some(ran)
        {
            match self.exchange("current", "previous") {
                Ok(()) => return Ok(()),
                Err(error) if !answers => {
                    return Err(error.context(format!(
                        "piqueld {ran} doesn't answer, so piqueld didn't switch to piqueld {version}: stopping part way could lose one of them. See {BY_HAND_URL}"
                    )));
                }
                Err(error) => {
                    log_error!(
                        WARN,
                        *error,
                        "couldn't exchange the current and previous builds"
                    );
                }
            }
        }
        self.link("previous", ran)
    }

    /// Points `current` back at `ran` after [`Self::leave`], then `previous`
    /// at `previous`, or removes that link for `None`.
    ///
    /// # Errors
    /// Fails, leaving `previous` as it was, when `current` can't be changed.
    /// A failure to change `previous` is only logged.
    fn go_back(&self, ran: &str, previous: Option<&Path>) -> Result<()> {
        let exchanged = self.linked("previous").as_deref() == Some(ran)
            && self
                .exchange("current", "previous")
                .inspect_err(|error| {
                    log_error!(
                        WARN,
                        **error,
                        "couldn't exchange the current and previous builds"
                    );
                })
                .is_ok();
        if !exchanged {
            self.link("current", ran)?;
        }
        let restored = match previous {
            Some(previous) => self.link("previous", previous),
            None => remove(&self.builds.join("previous")),
        };
        if let Err(error) = restored {
            log_error!(WARN, *error, "couldn't change the previous build");
        }
        Ok(())
    }

    /// Links `piqueld` and `piquelctl` to the current build, unless they
    /// already are, replacing the files an older install script copied there;
    /// the managed mode's module provides its own.
    fn link_binaries(&self) -> Result<()> {
        let Some(host) = &self.host else {
            return Ok(());
        };
        for binary in ["piqueld", "piquelctl"] {
            let target = self.builds.join("current").join(binary);
            if fs::read_link(host.bin.join(binary)).is_ok_and(|linked| linked == target) {
                continue;
            }
            replace(&host.bin, binary, |staged| {
                std::os::unix::fs::symlink(target, staged)
            })?;
        }
        Ok(())
    }

    /// Locks the builds directory, so no two updates run at once, and keeps
    /// it readable by the service's user whatever root's umask.
    fn lock(&self) -> Result<fs::File> {
        use std::os::unix::fs::PermissionsExt;
        let remedy = if self.is_managed() {
            "enable services.piqueld.managedUpdates and rebuild"
        } else {
            "piqueld update updates hosts the install script set up: run the script instead"
        };
        ensure!(
            self.builds.is_dir(),
            "{} doesn't exist; {remedy}",
            self.builds.display()
        );
        fs::set_permissions(&self.builds, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("open up {}", self.builds.display()))?;
        let path = self.builds.join(".lock");
        let lock = fs::File::create(&path).with_context(|| format!("open {}", path.display()))?;
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)
            .context("another piqueld update is running")?;
        Ok(lock)
    }

    /// Runs the layout's `systemctl` with `args`, failing with its output
    /// unless it succeeds.
    fn systemctl(&self, args: &[&str]) -> Result<()> {
        run(Command::new(&self.systemctl).args(args))
    }

    /// Installs the build `version`'s units that differ, reloads systemd if
    /// one did, and enables the updater's path unit when the build has it;
    /// the managed mode's module defines its own. A build too old to have it
    /// can't run what it starts, so it loses the updater's units, as with the
    /// install script.
    fn install_units(&self, version: &str) -> Result<()> {
        let Some(host) = &self.host else {
            return Ok(());
        };
        let mut changed = false;
        for name in UNITS {
            let unit = self.build(version).join(name);
            let Ok(wanted) = fs::read(&unit) else {
                continue;
            };
            if fs::read(host.units.join(name)).ok().as_deref() != Some(wanted.as_slice()) {
                replace(&host.units, name, |staged| {
                    fs::write(staged, wanted)?;
                    fs::set_permissions(
                        staged,
                        std::os::unix::fs::PermissionsExt::from_mode(0o644),
                    )?;
                    fs::File::open(staged)?.sync_all()
                })?;
                changed = true;
            }
        }
        let updates = self.build(version).join("piqueld-update.path").exists();
        if !updates && host.units.join("piqueld-update.path").exists() {
            self.systemctl(&["disable", "--now", "piqueld-update.path"])?;
            for name in ["piqueld-update.path", "piqueld-update.service"] {
                remove(&host.units.join(name))?;
            }
            changed = true;
        }
        if changed {
            self.systemctl(&["daemon-reload"])?;
        }
        if updates {
            self.systemctl(&["enable", "--now", "piqueld-update.path"])?;
        }
        Ok(())
    }

    /// The names, sorted, of the build directories that neither `current` nor
    /// `previous` names, and of what an interrupted update left, which starts
    /// with a dot.
    fn unused(&self) -> Result<Vec<String>> {
        let keep = [self.linked("current"), self.linked("previous")];
        let mut unused = Vec::new();
        for entry in
            fs::read_dir(&self.builds).with_context(|| format!("list {}", self.builds.display()))?
        {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type()?.is_dir() && !keep.iter().flatten().any(|kept| *kept == name) {
                unused.push(name);
            }
        }
        unused.sort();
        Ok(unused)
    }

    /// Deletes every build but the current and previous ones, and what an
    /// interrupted update left.
    fn prune(&self) -> Result<()> {
        for name in self.unused()? {
            let directory = self.builds.join(name);
            fs::remove_dir_all(&directory)
                .with_context(|| format!("delete {}", directory.display()))?;
        }
        Ok(())
    }
}

/// A published build to install: its version, and where its archive and
/// that archive's SHA-256 come from.
#[derive(Debug)]
pub struct Build {
    /// Its version, which names its directory.
    version: String,
    /// Where its archive comes from.
    archive: Archive,
    /// The archive's SHA-256, in hex.
    sha256: String,
}

/// Where a build's archive comes from.
#[derive(Debug)]
enum Archive {
    /// An HTTPS URL, such as its GitHub release's.
    Url(String),
    /// A file, for an offline install.
    File(PathBuf),
}

impl std::fmt::Display for Archive {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Url(url) => formatter.write_str(url),
            Self::File(path) => path.display().fmt(formatter),
        }
    }
}

impl Build {
    /// `version` without a leading `v`, checked to name a build directory: a
    /// version's characters only, not starting with a dot, and not one of
    /// the links.
    fn version(version: &str) -> Result<&str> {
        let version = version.strip_prefix('v').unwrap_or(version);
        ensure!(
            version.starts_with(|c: char| c.is_ascii_digit())
                && version
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')),
            "{version:?} isn't a piqueld version"
        );
        Ok(version)
    }

    /// The newest build of a channel, as its feed names it. Its archive, like
    /// every download, is fetched over HTTPS only.
    fn from_feed(feed: piqueld_core::version::Feed) -> Result<Self> {
        Ok(Self {
            version: Self::version(&feed.version.number)?.to_owned(),
            archive: Archive::Url(feed.archive_url),
            sha256: feed.archive_sha256,
        })
    }

    /// The build `version`, as its GitHub release publishes it, or as
    /// `from`, a directory holding the release's archive and `SHA256SUMS`,
    /// holds it.
    async fn published(version: &str, from: Option<&Path>, http: &reqwest::Client) -> Result<Self> {
        let version = Self::version(version)?;
        let name = format!("piqueld-{version}-x86_64-linux.tar.gz");
        let (archive, sums) = if let Some(from) = from {
            let sums = from.join("SHA256SUMS");
            let read =
                fs::read_to_string(&sums).with_context(|| format!("read {}", sums.display()))?;
            (Archive::File(from.join(&name)), read)
        } else {
            let release = format!("{REPOSITORY_URL}/releases/download/v{version}");
            let sums = format!("{release}/SHA256SUMS");
            let read = http
                .get(&sums)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .with_context(|| format!("download {sums}"))?
                .text()
                .await
                .with_context(|| format!("download {sums}"))?;
            (Archive::Url(format!("{release}/{name}")), read)
        };
        let sha256 = sums
            .lines()
            .find_map(|line| line.strip_suffix(&format!("  {name}")))
            .with_context(|| format!("SHA256SUMS has no checksum for {name}"))?
            .to_owned();
        Ok(Self {
            version: version.to_owned(),
            archive,
            sha256,
        })
    }

    /// The archive's bytes, checked against its SHA-256.
    async fn fetch(&self, http: &reqwest::Client) -> Result<Vec<u8>> {
        let bytes = match &self.archive {
            Archive::Url(url) => http
                .get(url)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .with_context(|| format!("download {url}"))?
                .bytes()
                .await
                .with_context(|| format!("download {url}"))?
                .to_vec(),
            Archive::File(path) => {
                fs::read(path).with_context(|| format!("read {}", path.display()))?
            }
        };
        let digest = format!("{:x}", Sha256::digest(&bytes));
        ensure!(
            digest == self.sha256,
            "{} doesn't match its SHA-256: expected {}, got {digest}",
            self.archive,
            self.sha256
        );
        Ok(bytes)
    }
}

/// Updates and rolls back the service of the host it runs on, as root.
pub struct Updater {
    /// Where the builds, links and unit are.
    layout: Layout,
    /// The daemon's configuration file, which a build must accept.
    config_path: PathBuf,
    /// That configuration, read without its credential files.
    config: DaemonConfig,
    /// Downloads archives and checksums, over HTTPS only.
    http: reqwest::Client,
}

impl Updater {
    /// Updates `layout`'s service, whose daemon reads `config_path`. It reads
    /// the configuration without its credential files, systemd credentials
    /// only the service can read, which the updater needs none of.
    ///
    /// # Errors
    /// Fails unless it runs as root, or when the configuration can't be read.
    pub fn new(layout: Layout, config_path: PathBuf) -> Result<Self> {
        ensure!(
            rustix::process::geteuid().is_root(),
            "piqueld update changes the host's piqueld: run it as root, such as with sudo"
        );
        let config = DaemonConfig::load_structural(&config_path)
            .with_context(|| format!("read {}", config_path.display()))?;
        let http = reqwest::Client::builder()
            .timeout(DOWNLOAD_TIMEOUT)
            .https_only(true)
            .user_agent(format!("piqueld/{}", piqueld_core::version::NUMBER))
            .build()
            .context("build the download client")?;
        Ok(Self {
            layout,
            config_path,
            config,
            http,
        })
    }

    /// Runs `action`, recording its progress in [`RUN_FILE`] for the daemon
    /// to report: an update to `target`, a version, or the channel's newest
    /// build, a rollback, or a restore of the backup `target`. It locks the
    /// builds before the first record, so a second updater doesn't overwrite
    /// it.
    ///
    /// # Errors
    /// Fails as [`Self::update`], [`Self::rollback`] and [`Self::restore`]
    /// do.
    pub async fn run(
        &self,
        action: UpdateAction,
        target: Option<&str>,
        from: Option<&Path>,
    ) -> Result<()> {
        let _lock = self.layout.lock()?;
        let restore = action == UpdateAction::Restore;
        let mut run = UpdateRun {
            action: action.into(),
            version: target.filter(|_| !restore).map(str::to_owned),
            state: UpdateRunState::Running.into(),
            phase: None,
            message: None,
            started_at_ms: piqueld_store::now_ms(),
            finished_at_ms: None,
            backup: target.filter(|_| restore).map(str::to_owned),
        };
        self.record(&run);
        let result = match action {
            UpdateAction::Update => match self.target(target, from).await {
                Ok(build) => {
                    run.version = Some(build.version.clone());
                    self.record(&run);
                    self.update(&build, &mut run).await
                }
                Err(error) => Err(error),
            },
            UpdateAction::Rollback => {
                run.version = self.layout.previous();
                self.record(&run);
                self.rollback(&mut run).await
            }
            UpdateAction::Restore => match target.context("a restore names its backup") {
                Ok(backup) => match self.restore_target(backup) {
                    Ok(build) => {
                        run.version = Some(build.clone());
                        self.record(&run);
                        self.restore(backup, &build, &mut run).await
                    }
                    Err(error) => Err(error),
                },
                Err(error) => Err(error),
            },
        };
        run.phase = None;
        run.finished_at_ms = Some(piqueld_store::now_ms());
        match &result {
            Ok(()) => run.state = UpdateRunState::Succeeded.into(),
            Err(error) => {
                run.state = UpdateRunState::Failed.into();
                run.message = Some(format!("{error:#}"));
            }
        }
        self.record(&run);
        result
    }

    /// Reads and deletes the [`UpdateRequest`] the daemon wrote to `path`,
    /// before anything else can fail, so the path unit doesn't start the
    /// updater again. The daemon's user owns the directory, so it reads only
    /// a regular file, not through a link, without waiting on a FIFO, and
    /// only so much of it.
    ///
    /// # Errors
    /// Fails when the request can't be read or parsed.
    pub fn take_request(path: &Path) -> Result<UpdateRequest> {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(flags.bits().cast_signed())
            .open(path)
            .with_context(|| format!("open {}", path.display()));
        let directory = fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir());
        if directory {
            fs::remove_dir(path)
        } else {
            fs::remove_file(path)
        }
        .with_context(|| format!("delete {}", path.display()))?;
        let file = file?;
        ensure!(
            file.metadata()?.is_file(),
            "{} isn't a file",
            path.display()
        );
        let mut bytes = Vec::new();
        file.take(REQUEST_LIMIT)
            .read_to_end(&mut bytes)
            .with_context(|| format!("read {}", path.display()))?;
        serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))
    }

    /// Runs `request`. An update must name a version newer than the one
    /// that runs, so the daemon can't downgrade its host. It records a
    /// refused one, holding the lock as `run` does, so the daemon reports why
    /// rather than a run that never started.
    ///
    /// # Errors
    /// Fails for an older version, then as [`Self::run`] does.
    pub async fn requested(&self, request: UpdateRequest) -> Result<()> {
        match request {
            UpdateRequest::Update { version } => {
                let lock = self.layout.lock()?;
                if let Err(error) = self.check_newer(&version) {
                    self.record(&UpdateRun {
                        action: UpdateAction::Update.into(),
                        version: Some(version),
                        state: UpdateRunState::Failed.into(),
                        phase: None,
                        message: Some(format!("{error:#}")),
                        started_at_ms: piqueld_store::now_ms(),
                        finished_at_ms: Some(piqueld_store::now_ms()),
                        backup: None,
                    });
                    return Err(error);
                }
                drop(lock);
                self.run(UpdateAction::Update, Some(&version), None).await
            }
            UpdateRequest::Rollback => self.run(UpdateAction::Rollback, None, None).await,
            UpdateRequest::Restore { backup } => {
                self.run(UpdateAction::Restore, Some(&backup), None).await
            }
        }
    }

    /// Fails unless `version` is newer, by its number, than the build that
    /// runs.
    fn check_newer(&self, version: &str) -> Result<()> {
        let running = self.running_version()?;
        ensure!(
            Version::numbered(version).is_newer_than(&Version::numbered(&running)),
            "the daemon asked for piqueld {version}, which isn't newer than piqueld {running}; install it on the host with sudo piqueld update --version {version}"
        );
        Ok(())
    }

    /// Advances `run` to `phase` and records it, as [`Self::record`] does.
    fn set_phase(&self, run: &mut UpdateRun, phase: UpdateRunPhase) {
        run.phase = Some(phase.into());
        self.record(run);
    }

    /// Records `run` to [`RUN_FILE`] for the daemon to report. A failed
    /// write is only logged.
    fn record(&self, run: &UpdateRun) {
        if let Err(error) = self.write_run(run) {
            log_error!(WARN, *error, "couldn't record the updater's run");
        }
    }

    /// Writes `run` to [`RUN_FILE`], owned by the data directory's owner,
    /// the daemon's user, which reads and replaces it. The directory is the
    /// daemon's, so the staged file is created anew, never through a link,
    /// and given away through its descriptor.
    fn write_run(&self, run: &UpdateRun) -> Result<()> {
        use std::io::Write;
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let data_dir = &self.config.server.data_dir;
        let owner =
            fs::metadata(data_dir).with_context(|| format!("read {}", data_dir.display()))?;
        let path = data_dir.join(RUN_FILE);
        let staged = data_dir.join(format!(".{RUN_FILE}.new"));
        remove(&staged)?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
            .open(&staged)
            .with_context(|| format!("create {}", staged.display()))?;
        file.write_all(&serde_json::to_vec(run).context("serialize the run")?)
            .with_context(|| format!("write {}", staged.display()))?;
        rustix::fs::fchown(
            &file,
            Some(rustix::fs::Uid::from_raw(owner.uid())),
            Some(rustix::fs::Gid::from_raw(owner.gid())),
        )
        .with_context(|| format!("give {} to the daemon's user", staged.display()))?;
        fs::rename(&staged, &path).with_context(|| format!("replace {}", path.display()))
    }

    /// A client of the daemon's socket, which root reaches as the host
    /// operator.
    fn daemon(&self) -> Result<piqueld_client::Client> {
        let socket = self
            .config
            .server
            .runtime_dir
            .join(piqueld_config::runtime_dir::SOCKET_NAME);
        piqueld_client::Client::unix(&socket)
            .map(|client| client.with_timeout(DAEMON_TIMEOUT))
            .with_context(|| format!("connect to {}", socket.display()))
    }

    /// The build to install: `version`, or the newest build of the channel
    /// the daemon follows, which it last checked.
    ///
    /// # Errors
    /// Fails when the daemon knows of no newer build, or can't be reached
    /// without `version`.
    pub async fn target(&self, version: Option<&str>, from: Option<&Path>) -> Result<Build> {
        if let Some(version) = version {
            return Build::published(version, from, &self.http).await;
        }
        let status = self.daemon()?.check_for_updates().await.context(
            "ask the daemon for its channel's newest build; to install one anyway, pass --version",
        )?;
        if let Some(error) = status.error {
            bail!("couldn't check the {} channel: {error}", status.channel);
        }
        match status.latest {
            Some(latest) if status.available => match from {
                Some(_) => Build::published(&latest.version.number, from, &self.http).await,
                None => Build::from_feed(latest),
            },
            _ => bail!(
                "piqueld {} is the newest build of the {} channel",
                status.current.number,
                status.channel
            ),
        }
    }

    /// Installs `build`, then restarts the daemon on it. What ran
    /// ([`Layout::running`]) becomes `previous`. Once `build` runs, it tries
    /// to delete every other build. If what ran didn't answer before, it keeps
    /// and logs them instead, as one may be the last that worked.
    ///
    /// # Errors
    /// Fails, leaving `current` and `previous` as they were, when the build
    /// can't be fetched or rejects the configuration, or when
    /// [`Layout::leave`] refuses. Also fails when the daemon doesn't start on
    /// it, after trying to go back ([`Self::recover`],
    /// [`Self::back_to_package`]).
    async fn update(&self, build: &Build, run: &mut UpdateRun) -> Result<()> {
        let layout = &self.layout;
        let ran = layout.running();
        if ran.is_none() && layout.host.is_some() {
            bail!(
                "piqueld update updates hosts the install script set up, and {} names no build; run the script instead",
                layout.builds.join("current").display()
            );
        }
        ensure!(
            ran.as_deref() != Some(build.version.as_str()),
            "piqueld {} is already installed",
            build.version
        );
        layout.ensure_current(&build.version)?;
        self.set_phase(run, UpdateRunPhase::Downloading);
        self.unpack(build).await?;
        layout.check_config(&build.version, &self.config_path)?;
        let previous = fs::read_link(layout.builds.join("previous")).ok();
        let replaced = ran.as_deref().unwrap_or(InstalledBuild::Package.name());
        let answered = self.running_answers().await;
        layout.leave(replaced, &build.version, answered)?;
        self.set_phase(run, UpdateRunPhase::Restarting);
        tracing::info!("Starting piqueld {}", build.version);
        let started = self.switch(&build.version).await;
        if !started.healthy {
            self.set_phase(run, UpdateRunPhase::RollingBack);
            return match &ran {
                Some(ran) => {
                    self.recover(&build.version, ran, previous.as_deref(), started.since_ms)
                        .await
                }
                None => {
                    self.back_to_package(&build.version, Some(started.since_ms))
                        .await
                }
            };
        }
        let cleaned = if answered {
            layout.prune()
        } else {
            layout.unused().map(|unused| {
                if !unused.is_empty() {
                    tracing::warn!(
                        "Kept the older builds in {} ({}), as {} didn't answer before this update",
                        layout.builds.display(),
                        unused.join(", "),
                        InstalledBuild::from(replaced).describe()
                    );
                }
            })
        };
        if let Err(error) = cleaned {
            log_error!(WARN, *error, "couldn't delete old builds");
        }
        tracing::info!("piqueld {} is running", build.version);
        Ok(())
    }

    /// Goes back to the previous build, unless the current one updated the
    /// database since it was installed: it did if it took the newest
    /// pre-migration backup, and an older previous build can't read that
    /// database; a newer one, after a rollback, can. After the managed mode's
    /// first update, the previous build is the module's package
    /// ([`InstalledBuild::Package`]).
    ///
    /// # Errors
    /// Fails when there is no previous build, when the database was
    /// updated, when [`Layout::leave`] refuses, and when the previous build
    /// doesn't start.
    async fn rollback(&self, run: &mut UpdateRun) -> Result<()> {
        let layout = &self.layout;
        let (Some(current), Some(previous)) = (layout.running(), layout.previous()) else {
            bail!("there is no previous build to roll back to");
        };
        if InstalledBuild::from(previous.as_str()) == InstalledBuild::Package {
            self.refuse_migrated(&current, &previous)?;
            self.set_phase(run, UpdateRunPhase::Restarting);
            tracing::info!("Starting the module's package");
            return self.back_to_package(&current, None).await;
        }
        ensure!(
            current != previous,
            "piqueld {current} is both the current and the previous build: there is nothing to roll back to"
        );
        self.refuse_migrated(&current, &previous)?;
        layout.ensure_runs(&previous, &self.config_path)?;
        layout.leave(&current, &previous, self.running_answers().await)?;
        self.set_phase(run, UpdateRunPhase::Restarting);
        tracing::info!("Starting piqueld {previous}");
        let started = self.switch(&previous).await;
        if !started.healthy {
            self.set_phase(run, UpdateRunPhase::RollingBack);
            return self
                .recover(
                    &previous,
                    &current,
                    Some(previous.as_ref()),
                    started.since_ms,
                )
                .await;
        }
        tracing::info!("piqueld {previous} is running");
        Ok(())
    }

    /// The version the build that runs ([`Layout::running`]) reports.
    fn running_version(&self) -> Result<String> {
        self.layout.reported_version(&self.layout.running_build())
    }

    /// Refuses a rollback from `current` to the build named `previous`, when the daemon that runs took the newest
    /// pre-migration backup and `previous` is older: it updated the database,
    /// which older builds can't read. A newer previous build, after a
    /// rollback, reads it.
    fn refuse_migrated(&self, current: &str, previous: &str) -> Result<()> {
        let running = self.running_version()?;
        let previous = InstalledBuild::from(previous);
        if Version::numbered(&running).is_newer_than_build(previous)
            && let Some((backup, migrated_by)) =
                Backups::new(&self.config.server.data_dir).latest_migration()?
            && migrated_by == running
        {
            let target = previous.describe();
            let name = backup.file_name().map_or_else(
                || backup.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            bail!(
                "rollback only returns to builds older than piqueld {current}, which updated the database: to go to a newer build, run piqueld update --version <version>; to go back to {target}, restore the backup it took before with piqueld update restore {name}, which discards every change since"
            );
        }
        Ok(())
    }

    /// The build a restore of `backup` starts: the previous build when
    /// `backup` is the newest, the one that runs took it before updating the
    /// database, and the previous build is older, as a rollback does, else
    /// the one that runs, which updates it again. In the managed mode, that
    /// may be the module's package ([`Layout::running`]).
    ///
    /// # Errors
    /// Fails when there is no pre-migration backup named `backup`.
    fn restore_target(&self, backup: &str) -> Result<String> {
        let backups = Backups::new(&self.config.server.data_dir).list()?;
        let (position, (_, manifest)) = backups
            .iter()
            .enumerate()
            .find(|(_, (listed, _))| listed.name() == backup)
            .with_context(|| format!("there is no pre-migration backup named {backup}"))?;
        let current = self.layout.running_build();
        Ok(match self.layout.previous() {
            Some(previous)
                if position == 0
                    && manifest.daemon_version == self.running_version()?
                    && Version::numbered(&manifest.daemon_version)
                        .is_newer_than_build(previous.as_str().into()) =>
            {
                previous
            }
            _ => current,
        })
    }

    /// Restores the pre-migration backup `backup` with the current build,
    /// which lists it, then starts `build` ([`Self::restore_target`]) on it,
    /// keeping the replaced state aside. A replaced `current` becomes
    /// `previous`; the managed mode's package has none once it runs. If the
    /// restore fails, or `current` can't be changed, it tries to start the
    /// current build again.
    ///
    /// # Errors
    /// Fails, changing nothing, when `build` rejects the configuration or the
    /// links can't be exchanged; also when the restore fails, or the daemon
    /// doesn't start on it.
    async fn restore(&self, backup: &str, build: &str, run: &mut UpdateRun) -> Result<()> {
        let current = self.layout.running_build();
        let target = InstalledBuild::from(build);
        self.layout.ensure_runs(build, &self.config_path)?;
        if build != current && target != InstalledBuild::Package {
            self.layout.ensure_exchange().with_context(|| {
                format!("piqueld can't switch safely from piqueld {current} to the older piqueld {build}, which this backup needs; nothing was changed. See {BY_HAND_URL}")
            })?;
        }
        self.set_phase(run, UpdateRunPhase::Restoring);
        tracing::info!("Restoring {backup} for {}", target.describe());
        if let Err(error) = self.restore_compatible(&current, Some(Path::new(backup))) {
            let again = self.start_again(&current).await;
            return Err(error.context(format!("couldn't restore {backup}; {again}")));
        }
        self.set_phase(run, UpdateRunPhase::Restarting);
        let switched = match target {
            _ if build == current => Ok(()),
            InstalledBuild::Package => remove(&self.layout.builds.join("current")),
            InstalledBuild::Release(version) => self.layout.leave(&current, version, false),
        };
        if let Err(error) = switched {
            let again = self.start_again(&current).await;
            return Err(error.context(format!(
                "couldn't go back to {} after restoring {backup}; {again}",
                target.describe()
            )));
        }
        let (healthy, back) = match target {
            InstalledBuild::Package => (
                self.layout.systemctl(&["restart", SERVICE]).is_ok() && self.answers().await,
                format!(", and sudo piqueld update --version {current} returns to it"),
            ),
            InstalledBuild::Release(version) => (
                self.switch(version).await.healthy,
                format!(", and sudo piqueld update rollback returns to piqueld {current}"),
            ),
        };
        let back = if build == current { "" } else { &back };
        ensure!(
            healthy,
            "{} didn't start on the restored {backup}; the state it replaced is in a rolled-back-<time> directory in the data directory{back}. See: journalctl -u piqueld",
            target.describe()
        );
        if target == InstalledBuild::Package && build != current {
            remove(&self.layout.builds.join("previous"))?;
        }
        tracing::info!("{} runs on {backup}", target.describe());
        Ok(())
    }

    /// Starts the stopped service on `current`, the build it ran, and says
    /// whether it answers.
    async fn start_again(&self, current: &str) -> String {
        let build = InstalledBuild::from(current).describe();
        if self.layout.systemctl(&["start", SERVICE]).is_ok() && self.answers().await {
            format!("{build} runs again")
        } else {
            format!("{build} didn't start again; see: journalctl -u piqueld")
        }
    }

    /// Goes back from `from` to the managed mode module's package, by
    /// removing `current`: a rollback, or after an update that didn't start
    /// since `failed_since_ms`, which fails either way. An update that changed
    /// the database first has `from` restore the backup it took before
    /// ([`Self::restore_compatible`]); if that fails, `from` stays `current`,
    /// and `update restore` of that backup goes back to the package. A
    /// rollback whose package doesn't start goes back to `from`, restoring
    /// the backup the package took if it changed the database. A rollback
    /// that succeeds removes `previous`.
    async fn back_to_package(&self, from: &str, failed_since_ms: Option<i64>) -> Result<()> {
        let restored = match failed_since_ms {
            Some(since_ms) => self.migrated_since(since_ms)?,
            None => None,
        };
        if let Some(backup) = &restored
            && let Err(error) = self.restore_compatible(from, Some(backup))
        {
            bail!(
                "piqueld {from} didn't start after updating the database, and restoring the backup taken before failed: {error:#}. See: journalctl -u piqueld. Once you fix the cause, sudo piqueld update restore {} restores it and goes back to the module's package",
                Path::new(backup.file_name().unwrap_or(backup.as_os_str())).display()
            );
        }
        let current = self.layout.builds.join("current");
        remove(&current)?;
        let started_ms = piqueld_store::now_ms();
        let healthy = self.layout.systemctl(&["restart", SERVICE]).is_ok() && self.answers().await;
        if !healthy {
            ensure!(
                failed_since_ms.is_none(),
                "neither piqueld {from} nor the module's package started; see: journalctl -u piqueld"
            );
            if let Some(backup) = self.migrated_since(started_ms)? {
                self.restore_compatible(from, None).with_context(|| {
                    format!(
                        "the module's package didn't start after updating the database; to go back to piqueld {from}, restore {}: https://docs.piqueld.dev/user/operations/backups.html#roll-back",
                        backup.display()
                    )
                })?;
            }
            ensure!(
                self.switch(from).await.healthy,
                "neither the module's package nor piqueld {from} started; see: journalctl -u piqueld"
            );
            bail!(
                "the module's package didn't start, so piqueld {from} runs again; see: journalctl -u piqueld"
            );
        }
        if failed_since_ms.is_none() {
            let previous = self.layout.builds.join("previous");
            fs::remove_file(&previous).with_context(|| format!("delete {}", previous.display()))?;
            tracing::info!("The module's package is running");
            return Ok(());
        }
        match restored {
            Some(backup) => bail!(
                "piqueld {from} didn't start after updating the database, so the module's package runs again on the backup taken before, {}; the state it replaced is in a rolled-back-<time> directory in the data directory. See: journalctl -u piqueld",
                backup.display()
            ),
            None => bail!(
                "piqueld {from} didn't start, so the module's package runs again; see: journalctl -u piqueld"
            ),
        }
    }

    /// Downloads, checks and unpacks `build` into its directory, unless it
    /// is already there as the current or previous build, such as after a
    /// rollback; a failed attempt's is replaced. Whatever root's umask and the
    /// archive's modes, the service's user can run its binaries and read the
    /// rest.
    async fn unpack(&self, build: &Build) -> Result<()> {
        let directory = self.layout.build(&build.version);
        let linked = ["current", "previous"]
            .iter()
            .any(|link| self.layout.linked(link).as_deref() == Some(build.version.as_str()));
        if linked && directory.join("piqueld").exists() {
            tracing::info!(
                "Using piqueld {}, already unpacked in {}",
                build.version,
                directory.display()
            );
            return Ok(());
        }
        tracing::info!(
            "Downloading piqueld {} from {}",
            build.version,
            build.archive
        );
        let archive = build.fetch(&self.http).await?;
        let staging = self
            .layout
            .builds
            .join(format!(".{}.partial", build.version));
        remove(&staging)?;
        fs::create_dir_all(&staging).with_context(|| format!("create {}", staging.display()))?;
        let file = staging.join("archive.tar.gz");
        fs::write(&file, archive).with_context(|| format!("write {}", file.display()))?;
        let files = staging.join("files");
        std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o755)
            .create(&files)
            .with_context(|| format!("create {}", files.display()))?;
        fs::set_permissions(&files, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .with_context(|| format!("open up {}", files.display()))?;
        run(Command::new("tar")
            .args([
                "--extract",
                "--gzip",
                "--strip-components=1",
                "--no-same-owner",
            ])
            .arg("--file")
            .arg(&file)
            .arg("--directory")
            .arg(&files))?;
        ensure!(
            files.join("piqueld").exists() && files.join("piqueld.service").exists(),
            "{} isn't a piqueld release archive",
            build.archive
        );
        let binaries = [files.join("piqueld"), files.join("piquelctl")];
        for entry in fs::read_dir(&files).with_context(|| format!("list {}", files.display()))? {
            let path = entry?.path();
            let executable = path.is_dir() || binaries.contains(&path);
            let mode = if executable { 0o755 } else { 0o644 };
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(mode))
                .with_context(|| format!("open up {}", path.display()))?;
        }
        remove(&directory)?;
        fs::rename(&files, &directory)
            .with_context(|| format!("move the build to {}", directory.display()))?;
        fs::remove_dir_all(&staging).with_context(|| format!("delete {}", staging.display()))
    }

    /// Installs the units of the build `version`, points `current` at it, then
    /// restarts the service and waits for the daemon to answer. A step that
    /// fails is logged, and counts as a daemon that didn't start.
    async fn switch(&self, version: &str) -> Started {
        let layout = &self.layout;
        let since_ms = piqueld_store::now_ms();
        let switched = layout
            .install_units(version)
            .and_then(|()| layout.link("current", version))
            .and_then(|()| layout.link_binaries())
            .and_then(|()| layout.systemctl(&["restart", SERVICE]));
        let healthy = match switched {
            Ok(()) => self.answers().await,
            Err(error) => {
                log_error!(WARN, *error, "couldn't start piqueld {version}");
                false
            }
        };
        Started { healthy, since_ms }
    }

    /// Whether the daemon answers on its socket within [`START_TIMEOUT`].
    async fn answers(&self) -> bool {
        let Ok(daemon) = self.daemon() else {
            return false;
        };
        piqueld_core::wait::poll_until(START_TIMEOUT, START_POLL, || async {
            daemon.system_status().await.ok()
        })
        .await
        .is_some()
    }

    /// Whether the build that runs ([`Layout::running`]) answers now. After an
    /// interrupted update, the daemon that answers may be another build's.
    async fn running_answers(&self) -> bool {
        let (Ok(daemon), Ok(version)) = (self.daemon(), self.running_version()) else {
            return false;
        };
        daemon
            .system_status()
            .await
            .is_ok_and(|status| status.daemon_version == version)
    }

    /// Goes back from `failed`, which didn't start, to `ran`, with `previous`
    /// as the target of its `previous` link, or none, then fails either way.
    /// When `failed` updated the database since `since_ms`, it first has
    /// `failed` restore the backup it took before
    /// ([`Self::restore_compatible`]). If that fails, `failed` stays
    /// `current`, and the error says how `update restore` of that backup
    /// returns to `ran`.
    async fn recover(
        &self,
        failed: &str,
        ran: &str,
        previous: Option<&Path>,
        since_ms: i64,
    ) -> Result<()> {
        let restored = self.migrated_since(since_ms)?;
        if let Some(backup) = &restored {
            tracing::warn!(
                "piqueld {failed} didn't start after updating the database; restoring {} for piqueld {ran}",
                backup.display()
            );
            if let Err(error) = self.restore_compatible(failed, Some(backup)) {
                let first = if self.layout.ensure_exchange().is_ok() {
                    String::new()
                } else {
                    let current = self.layout.builds.join("current");
                    format!("run sudo ln -sfn {ran} {} first: ", current.display())
                };
                bail!(
                    "piqueld {failed} didn't start after updating the database, and restoring the backup taken before failed: {error:#}. See: journalctl -u piqueld. Once you fix the cause, {first}sudo piqueld update restore {} restores it and goes back to piqueld {ran}",
                    Path::new(backup.file_name().unwrap_or(backup.as_os_str())).display()
                );
            }
        } else {
            tracing::warn!("piqueld {failed} didn't start; going back to piqueld {ran}");
        }
        let healthy = match self.layout.go_back(ran, previous) {
            Ok(()) => self.switch(ran).await.healthy,
            Err(error) => {
                log_error!(WARN, *error, "couldn't go back to piqueld {ran}");
                false
            }
        };
        ensure!(
            healthy,
            "neither piqueld {failed} nor piqueld {ran} started; see: journalctl -u piqueld"
        );
        match restored {
            Some(backup) => bail!(
                "piqueld {failed} didn't start after updating the database, so piqueld {ran} runs again on the backup taken before, {}; the state it replaced is in a rolled-back-<time> directory in the data directory. See: journalctl -u piqueld",
                backup.display()
            ),
            None => bail!(
                "piqueld {failed} didn't start, so piqueld {ran} runs again; see: journalctl -u piqueld"
            ),
        }
    }

    /// Stops the service, then runs the build `version`'s `piqueld
    /// restore-compatible` as the data directory's owner, the daemon's user:
    /// it restores the pre-migration backup named by `backup`'s last
    /// component, or the newest backup that build can open, and moves the
    /// state it replaces into a `rolled-back-<time>` directory.
    ///
    /// # Errors
    /// Fails when the service doesn't stop, or the restore fails.
    fn restore_compatible(&self, version: &str, backup: Option<&Path>) -> Result<()> {
        use std::os::unix::fs::MetadataExt;
        self.layout.systemctl(&["stop", SERVICE])?;
        let data_dir = &self.config.server.data_dir;
        let owner =
            fs::metadata(data_dir).with_context(|| format!("read {}", data_dir.display()))?;
        run(Command::new(&self.layout.setpriv)
            .arg(format!("--reuid={}", owner.uid()))
            .arg(format!("--regid={}", owner.gid()))
            .arg("--init-groups")
            .arg("--")
            .arg(self.layout.daemon(version)?)
            .arg("--config")
            .arg(&self.config_path)
            .arg("restore-compatible")
            .args(backup.and_then(Path::file_name).map(|name| {
                let mut argument = std::ffi::OsString::from("--backup=");
                argument.push(name);
                argument
            })))
        .with_context(|| format!("restore the database for piqueld {version}"))
    }

    /// The backup the daemon took before updating the database, if it did
    /// after `since_ms`.
    fn migrated_since(&self, since_ms: i64) -> Result<Option<PathBuf>> {
        Ok(Backups::new(&self.config.server.data_dir)
            .latest_before_migration()?
            .filter(|(_, backup)| backup.created_at_ms >= since_ms)
            .map(|(path, _)| path))
    }
}

/// How a restart went: whether the daemon answered, and when it began.
struct Started {
    /// Whether the daemon answered within [`START_TIMEOUT`].
    healthy: bool,
    /// When the restart began, in Unix milliseconds.
    since_ms: i64,
}

/// Runs `command`, failing with its output unless it succeeds.
fn run(command: &mut Command) -> Result<()> {
    let name = command.get_program().to_string_lossy().into_owned();
    let output = command.output().with_context(|| format!("run {name}"))?;
    ensure!(
        output.status.success(),
        "{name} failed ({}): {}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout).trim(),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

#[cfg(test)]
mod tests;

/// Exchanges `first` and `second` in one step, which the kernel does if their
/// filesystem can.
fn exchange(first: &Path, second: &Path) -> std::io::Result<()> {
    use rustix::fs::{CWD, RenameFlags};
    rustix::fs::renameat_with(CWD, first, CWD, second, RenameFlags::EXCHANGE)?;
    Ok(())
}

/// Replaces `name` in `directory` in one step with the file or link `write`
/// makes at the path it is given.
///
/// # Errors
/// Fails, leaving `name` as it was, when `write` or the replacement does.
fn replace(
    directory: &Path,
    name: &str,
    write: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<()> {
    let staged = directory.join(format!(".{name}.new"));
    remove(&staged)?;
    write(&staged).with_context(|| format!("write {}", staged.display()))?;
    let path = directory.join(name);
    fs::rename(&staged, &path).with_context(|| format!("replace {}", path.display()))
}

/// Removes the file, link or directory at `path`, if there is one. A link is
/// removed, never followed.
fn remove(path: &Path) -> Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => Err(error),
    };
    removed.with_context(|| format!("delete {}", path.display()))
}
