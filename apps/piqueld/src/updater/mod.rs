//! `piqueld update`: installs a published build on a host the install script
//! set up, or with NixOS's managed updates ([`Layout::managed`]), and rolls
//! it back, as root. It reports each step as a `tracing` event, and records
//! each run in [`RUN_FILE`], which the daemon reports.
//!
//! Each build lives in its own directory, such as
//! `/usr/local/lib/piqueld/0.3.0`, which [`LINKS`] name. The daemon asks for a
//! run with an [`UpdateRequest`] in [`REQUEST_FILE`], which the
//! `piqueld-update.path` unit watches ([`Updater::take_request`]).

pub mod policy;

use crate::backup::{Backups, Compatibility, PreMigration, WayBack};
use crate::cli::REPLACE_DAMAGED;
use anyhow::{Context, Result, bail, ensure};
use piqueld_config::DaemonConfig;
use piqueld_config::directories::DirectoryLock;
use piqueld_core::api::{
    InstalledBuild, RequestedAction, UpdateAction, UpdateRequest, UpdateRun, UpdateRunPhase,
    UpdateRunState,
};
use piqueld_core::version::{REPOSITORY_URL, Version};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// What [`Updater::run`] does.
#[derive(Clone, Copy, Debug)]
pub enum Job<'a> {
    /// Install a published build.
    Update {
        /// Its version, or the channel's newest one for `None`.
        version: Option<&'a str>,
        /// The directory that holds its release archive and `SHA256SUMS`, or
        /// `None` to download them from its GitHub release.
        from: Option<&'a Path>,
    },
    /// Return to the previous build.
    Rollback,
    /// Restore a pre-migration backup of the database.
    Restore {
        /// Its name.
        backup: &'a str,
        /// The name of the build to start on it: the one that runs or the
        /// previous one. For `None`, the previous one if going back to it needs
        /// this backup, else the one that runs.
        build: Option<&'a str>,
    },
}

/// Why there is no build to roll back to.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct NoPrevious(String);

impl Default for NoPrevious {
    /// Says only that there is no previous build.
    fn default() -> Self {
        Self("there is no previous build to roll back to".to_owned())
    }
}

/// The service the install script installs.
const SERVICE: &str = "piqueld";
/// The systemd units each build ships, which the updater installs from it:
/// the service, and the path unit that starts the updater, with its service.
const UNITS: [&str; 3] = [
    "piqueld.service",
    "piqueld-update.service",
    "piqueld-update.path",
];
/// The links to builds in [`Layout::builds`]: the one the service starts, the
/// one a rollback returns to, and the last one the updater saw answer.
/// `previous` changes to what `working` names before `current` changes, and
/// back after it, so one of the two names that last build at every step.
const LINKS: [&str; 3] = ["current", "previous", "working"];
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
    /// The directory holding each build and [`LINKS`].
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
    /// The `setpriv` that runs a build as the daemon's user.
    setpriv: PathBuf,
    /// Where the kernel lists processes.
    proc: PathBuf,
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

impl HostFiles {
    /// Whether the unit `name` is masked: a link to `/dev/null`.
    ///
    /// # Errors
    /// Fails when it can't be read.
    fn masked(&self, name: &str) -> Result<bool> {
        let unit = self.units.join(name);
        match fs::read_link(&unit) {
            Ok(target) => Ok(target == Path::new("/dev/null")),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidInput
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(error).with_context(|| format!("read {}", unit.display())),
        }
    }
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
            proc: PathBuf::from("/proc"),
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
            proc: PathBuf::from("/proc"),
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

    /// What the link `link` points at, or `None` without the link.
    ///
    /// # Errors
    /// Fails when the link can't be read.
    fn target(&self, link: &str) -> Result<Option<PathBuf>> {
        let path = self.builds.join(link);
        match fs::read_link(&path) {
            Ok(target) => Ok(Some(target)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
        }
    }

    /// The build the link `link` names, or `None` without the link.
    ///
    /// # Errors
    /// Fails when the link can't be read.
    fn named(&self, link: &str) -> Result<Option<String>> {
        Ok(self
            .target(link)?
            .and_then(|target| target.file_name()?.to_str().map(str::to_owned)))
    }

    /// The build the link `link` names, if it can be read.
    pub(crate) fn linked(&self, link: &str) -> Option<String> {
        self.named(link).ok().flatten()
    }

    /// The value of the service's property `property`, as `systemctl show`
    /// prints it.
    ///
    /// # Errors
    /// Fails when `systemctl` does.
    fn show(&self, property: &str) -> Result<String> {
        Self::printed(Command::new(&self.systemctl).args([
            "show",
            &format!("--property={property}"),
            "--value",
            SERVICE,
        ]))
    }

    /// The IDs of the groups the service runs with when its user is `uid`,
    /// comma-separated for `setpriv --groups`: the user's own, then its unit's
    /// `SupplementaryGroups`.
    ///
    /// # Errors
    /// Fails when there is no such user, `systemctl` fails, or the host doesn't
    /// know one of the groups.
    fn groups(&self, uid: u32) -> Result<String> {
        let own = Self::printed(Command::new("id").args(["--groups", &uid.to_string()]))?;
        let added = self.show("SupplementaryGroups")?;
        let groups = Self::printed(
            Command::new("getent")
                .arg("group")
                .args(own.split_whitespace())
                .args(added.split_whitespace()),
        )
        .with_context(|| format!("find {SERVICE}'s groups, and those its unit adds: {added}"))?;
        Ok(groups
            .lines()
            .filter_map(|group| group.split(':').nth(2))
            .collect::<Vec<_>>()
            .join(","))
    }

    /// The service's main process and the build it runs, if that is an
    /// installed one of [`Self::builds`] or the managed mode's package. `None`
    /// also when its binary was deleted or replaced since it started.
    fn process(&self) -> Option<(String, PathBuf)> {
        let pid = self.show("MainPID").ok()?;
        let binary = fs::read_link(self.proc.join(&pid).join("exe")).ok()?;
        if !binary.exists() || !binary.with_file_name("piqueld").exists() {
            return None;
        }
        let build = match binary.strip_prefix(self.builds.canonicalize().ok()?) {
            Ok(inside) => PathBuf::from(Build::version(inside.iter().next()?.to_str()?).ok()?),
            Err(_) if self.is_managed() => Self::package_link(&binary),
            Err(_) => return None,
        };
        Some((pid, build))
    }

    /// The target of a link to the package whose `piqueld` is `binary`:
    /// `package` in its directory, such as `/nix/store/<package>/bin/package`.
    /// No file has that name: it tells which package it is, and that it is one.
    fn package_link(binary: &Path) -> PathBuf {
        binary.with_file_name(InstalledBuild::Package.name())
    }

    /// What `command` prints, trimmed.
    ///
    /// # Errors
    /// Fails when it doesn't run or succeed, with its error output.
    fn printed(command: &mut Command) -> Result<String> {
        let output = command
            .output()
            .with_context(|| format!("run {command:?}"))?;
        ensure!(
            output.status.success(),
            "{command:?} failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// The version the build `build`'s daemon reports, which names the
    /// backups it takes.
    fn reported_version(&self, build: &str) -> Result<String> {
        let daemon = self.daemon(build)?;
        let printed = Self::printed(Command::new(&daemon).arg("--version"))?;
        Ok(printed
            .split_whitespace()
            .nth(1)
            .with_context(|| format!("{} printed no version: {printed}", daemon.display()))?
            .to_owned())
    }

    /// The newest database schema version the build `build` reads, or `None`
    /// for one released before `piqueld schema-version`.
    ///
    /// # Errors
    /// Fails when the build doesn't run, or fails to print its schema version.
    fn schema_version(&self, build: &str) -> Result<Option<u64>> {
        Self::printed_schema(self.schema_command(build)?.output())
            .with_context(|| format!("ask piqueld {build} which database schema it reads"))
    }

    /// The build `build`'s `piqueld schema-version`, whose output
    /// [`Self::printed_schema`] reads.
    ///
    /// # Errors
    /// Fails for the package when the launcher named none.
    pub(crate) fn schema_command(&self, build: &str) -> Result<Command> {
        let mut command = Command::new(self.daemon(build)?);
        command.arg("schema-version");
        Ok(command)
    }

    /// The schema version in `output`, a `piqueld schema-version`'s, or `None`
    /// when it exited as for an unknown command.
    ///
    /// # Errors
    /// Fails when it didn't run, failed otherwise or printed no number.
    pub(crate) fn printed_schema(
        output: std::io::Result<std::process::Output>,
    ) -> Result<Option<u64>> {
        const UNKNOWN_COMMAND: i32 = 2;
        let output = output.context("run piqueld schema-version")?;
        if output.status.code() == Some(UNKNOWN_COMMAND) {
            return Ok(None);
        }
        ensure!(
            output.status.success(),
            "piqueld schema-version failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let printed = String::from_utf8_lossy(&output.stdout);
        printed
            .trim()
            .parse()
            .map(Some)
            .with_context(|| format!("piqueld schema-version printed {printed:?}"))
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
    pub(crate) fn running_build(&self) -> String {
        self.running()
            .unwrap_or_else(|| InstalledBuild::Package.name().to_owned())
    }

    /// The build a rollback returns to, which `previous` names. [`NoPrevious`]
    /// without that link, when `current` isn't the build that runs
    /// ([`Self::running`]), or when `previous` names a package that isn't
    /// known to be the module's current one.
    ///
    /// # Errors
    /// Fails when `previous` can't be read, or the module's package isn't named
    /// or can't be found.
    pub(crate) fn previous(&self) -> Result<std::result::Result<String, NoPrevious>> {
        let (Some(_), Some(ran), Some(previous)) = (
            self.running(),
            self.target("previous")?,
            self.named("previous")?,
        ) else {
            return Ok(Err(NoPrevious::default()));
        };
        if previous == InstalledBuild::Package.name() {
            let binary = self.daemon(&previous)?;
            let package = Self::package_link(
                &binary
                    .canonicalize()
                    .with_context(|| format!("find {}", binary.display()))?,
            );
            if !ran.is_absolute() {
                return Ok(Err(NoPrevious("piqueld can't tell which of the NixOS module's packages ran here before, so it doesn't go back to today's".to_owned())));
            }
            if ran != package {
                return Ok(Err(NoPrevious(format!(
                    "the NixOS module's package changed since it ran here, from {} to {}, and piqueld only goes back to one that ran: roll the system back first",
                    ran.with_file_name("piqueld").display(),
                    package.with_file_name("piqueld").display()
                ))));
            }
        }
        Ok(Ok(previous))
    }

    /// The build a link's `target` names.
    fn name(target: &Path) -> &str {
        target
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or_default()
    }

    /// What a link to `build`, the build that runs or the previous one, names
    /// once it answers ([`Self::process`]): the package that runs or that
    /// `previous` names, or only `package` when no process tells which runs.
    ///
    /// # Errors
    /// Fails when `previous` can't be read.
    fn expected(&self, build: &str) -> Result<PathBuf> {
        let package = if InstalledBuild::from(build) != InstalledBuild::Package {
            None
        } else if self.running().is_some() {
            self.target("previous")?
        } else {
            self.process().map(|(_, runs)| runs)
        };
        Ok(package
            .filter(|package| package.ends_with(build))
            .unwrap_or_else(|| PathBuf::from(build)))
    }

    /// Points the link `link` at `target`, a build, in one step, unless it
    /// already is, or removes it for `None`.
    fn link(&self, link: &str, target: Option<&Path>) -> Result<()> {
        if self.target(link)?.as_deref() == target {
            return Ok(());
        }
        match target {
            Some(target) => replace(&self.builds, link, |staged| {
                std::os::unix::fs::symlink(target, staged)
            }),
            None => remove(&self.builds.join(link)),
        }
    }

    /// Points `current` at `build`; the managed mode's package has no
    /// `current`.
    fn link_current(&self, build: &str) -> Result<()> {
        let release = InstalledBuild::from(build) != InstalledBuild::Package;
        self.link("current", release.then_some(Path::new(build)))
    }

    /// Points `previous` at `working`, the last build that worked, before
    /// `build` replaces `current`; when they are the same, `previous` stays.
    /// Returns the links as they were, for [`Self::go_back`].
    ///
    /// # Errors
    /// Fails, changing nothing, when a link can't be read or changed.
    fn leave(&self, working: &Path, build: &str) -> Result<Links> {
        let links = Links {
            current: self.target("current")?,
            previous: self.target("previous")?,
        };
        if !working.ends_with(build) {
            self.link("previous", Some(working))?;
        }
        Ok(links)
    }

    /// Points `current`, then `previous`, back at what `links` holds.
    ///
    /// # Errors
    /// Fails, leaving `previous` as it was, when `current` can't be changed.
    /// A failure to change `previous` is only logged.
    fn go_back(&self, links: &Links) -> Result<()> {
        self.link("current", links.current.as_deref())?;
        if let Err(error) = self.link("previous", links.previous.as_deref()) {
            log_error!(WARN, *error, "couldn't change the previous build");
        }
        Ok(())
    }

    /// Points `working` at `build`, which answers, and removes `previous` if
    /// it names `build` too. If `working` can't be changed, removes it, so the
    /// next update keeps every build. Failures are only logged.
    fn settle(&self, build: &Path) {
        if let Err(error) = self.link("working", Some(build)) {
            log_error!(WARN, *error, "couldn't record which build works");
            if let Err(error) = remove(&self.builds.join("working")) {
                log_error!(WARN, *error, "couldn't forget which build worked before");
            }
        }
        let duplicate = match self.target("previous") {
            Ok(previous) if previous.as_deref() == Some(build) => self.link("previous", None),
            Ok(_) => Ok(()),
            Err(error) => Err(error),
        };
        if let Err(error) = duplicate {
            log_error!(WARN, *error, "couldn't remove the previous build's link");
        }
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
    /// one did, and enables the updater's path unit when the build has it and
    /// neither of the updater's units is masked. A build too old to have it
    /// can't run what it starts, so it loses the updater's units, as with the
    /// install script. A masked unit is left alone, and the managed mode's
    /// module defines its own.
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
            let installed = host.units.join(name);
            if !host.masked(name)?
                && fs::read(&installed).ok().as_deref() != Some(wanted.as_slice())
            {
                replace(&host.units, name, |staged| {
                    let mut file = fs::File::create_new(staged)?;
                    file.write_all(&wanted)?;
                    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644))?;
                    file.sync_all()
                })?;
                changed = true;
            }
        }
        let updates = self.build(version).join("piqueld-update.path").exists();
        if !updates {
            for name in ["piqueld-update.path", "piqueld-update.service"] {
                let installed = host.units.join(name);
                if host.masked(name)? || !installed.exists() {
                    continue;
                }
                if name == "piqueld-update.path" {
                    self.systemctl(&["disable", "--now", name])?;
                }
                remove(&installed)?;
                changed = true;
            }
        }
        if changed {
            self.systemctl(&["daemon-reload"])?;
        }
        if updates
            && !host.masked("piqueld-update.path")?
            && !host.masked("piqueld-update.service")?
        {
            self.systemctl(&["enable", "--now", "piqueld-update.path"])?;
        }
        Ok(())
    }

    /// The directories of builds that no link names, and of what interrupted
    /// updates left, whose names start with a dot.
    ///
    /// # Errors
    /// Fails when a link can't be read or the builds can't be listed.
    fn unlinked(&self) -> Result<Vec<PathBuf>> {
        let linked = LINKS
            .iter()
            .map(|link| self.named(link))
            .collect::<Result<Vec<_>>>()?;
        let mut unlinked = Vec::new();
        for entry in
            fs::read_dir(&self.builds).with_context(|| format!("list {}", self.builds.display()))?
        {
            let entry = entry?;
            let name = entry.file_name();
            let named = linked.iter().flatten().any(|build| name == build.as_str());
            if entry.file_type()?.is_dir() && !named {
                unlinked.push(entry.path());
            }
        }
        Ok(unlinked)
    }

    /// Deletes the builds that no link names ([`Self::unlinked`]).
    fn prune(&self) -> Result<()> {
        for path in self.unlinked()? {
            fs::remove_dir_all(&path).with_context(|| format!("delete {}", path.display()))?;
        }
        Ok(())
    }

    /// Logs the builds that no link names, which an update keeps when it
    /// doesn't know which build worked last.
    fn log_kept(&self) -> Result<()> {
        let kept: Vec<_> = self
            .unlinked()?
            .iter()
            .filter_map(|path| path.file_name()?.to_str())
            .filter(|name| !name.starts_with('.'))
            .map(str::to_owned)
            .collect();
        if !kept.is_empty() {
            tracing::warn!(
                "Kept the older builds in {} ({}), as no build answered before this update",
                self.builds.display(),
                kept.join(", ")
            );
        }
        Ok(())
    }
}

/// What `current` and `previous` pointed at before a switch.
struct Links {
    /// `current`'s target, if there was one.
    current: Option<PathBuf>,
    /// `previous`'s target, if there was one.
    previous: Option<PathBuf>,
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

    /// Runs `job`, recording its progress in [`RUN_FILE`] for the daemon to
    /// report. The run is recorded as started at `started_at_ms`, or now for
    /// `None`. Holds the builds' lock from before the first record until it
    /// returns.
    ///
    /// # Errors
    /// Fails when the builds can't be locked, as while another update runs, or
    /// as [`Self::target`], [`Self::update`], [`Self::rollback`],
    /// [`Self::restore_target`] and [`Self::restore`] do.
    pub async fn run(&self, job: Job<'_>, started_at_ms: Option<i64>) -> Result<()> {
        let _lock = self.layout.lock()?;
        let (action, version, backup) = match job {
            Job::Update { version, .. } => (UpdateAction::Update, version, None),
            Job::Rollback => (UpdateAction::Rollback, None, None),
            Job::Restore { backup, build } => (UpdateAction::Restore, build, Some(backup)),
        };
        let mut run = UpdateRun {
            action: action.into(),
            version: version.map(str::to_owned),
            state: UpdateRunState::Running.into(),
            phase: None,
            message: None,
            started_at_ms: started_at_ms.unwrap_or_else(piqueld_store::now_ms),
            finished_at_ms: None,
            backup: backup.map(str::to_owned),
        };
        self.record(&run);
        let result = match job {
            Job::Update { version, from } => match self.target(version, from).await {
                Ok(build) => {
                    run.version = Some(build.version.clone());
                    self.record(&run);
                    self.update(&build, &mut run).await
                }
                Err(error) => Err(error),
            },
            Job::Rollback => {
                run.version = self.layout.linked("previous");
                self.record(&run);
                self.rollback(&mut run).await
            }
            Job::Restore { backup, build } => match self.restore_target(backup, build) {
                Ok(build) => {
                    run.version = Some(build.clone());
                    self.record(&run);
                    self.restore(backup, &build, &mut run).await
                }
                Err(error) => Err(error),
            },
        };
        if result.is_ok() {
            run.message = self.health_warning().await;
            if let Some(message) = &run.message {
                tracing::warn!("{message}");
            }
        }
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

    /// Checks the restarted daemon's dependencies, allowing a brief startup delay.
    async fn health_warning(&self) -> Option<String> {
        let client = match self.daemon() {
            Ok(client) => client,
            Err(error) => {
                log_error!(WARN, *error, "could not verify dependencies after restart");
                return Some("piqueld started, but its health checks were unavailable. Run sudo piqueld doctor on the host to check again.".into());
            }
        };
        let check = async {
            crate::doctor::after_restart(&client).await?;
            piqueld_core::wait::pause(START_POLL).await;
            crate::doctor::after_restart(&client).await
        };
        match tokio::time::timeout(crate::doctor::CHECK_TIMEOUT, check).await {
            Ok(warning) => warning,
            Err(_) => Some("piqueld started, but its health checks timed out. Run sudo piqueld doctor on the host to check again.".into()),
        }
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
        let started_at_ms = request.started_at_ms;
        match request.action {
            RequestedAction::Update { version } => {
                let lock = self.layout.lock()?;
                if let Err(error) = self.check_newer(&version) {
                    self.record(&UpdateRun {
                        action: UpdateAction::Update.into(),
                        version: Some(version),
                        state: UpdateRunState::Failed.into(),
                        phase: None,
                        message: Some(format!("{error:#}")),
                        started_at_ms: started_at_ms.unwrap_or_else(piqueld_store::now_ms),
                        finished_at_ms: Some(piqueld_store::now_ms()),
                        backup: None,
                    });
                    return Err(error);
                }
                drop(lock);
                let job = Job::Update {
                    version: Some(&version),
                    from: None,
                };
                self.run(job, started_at_ms).await
            }
            RequestedAction::Rollback => self.run(Job::Rollback, started_at_ms).await,
            RequestedAction::Restore { backup, build } => {
                let job = Job::Restore {
                    backup: &backup,
                    build: build.as_deref(),
                };
                self.run(job, started_at_ms).await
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

    /// Installs `build`, then restarts the daemon on it. The last build that
    /// worked ([`Self::last_working`]) becomes `previous`. Once `build` runs,
    /// it tries to delete the builds no link names, or keeps and logs them
    /// when it knew of none that worked.
    ///
    /// # Errors
    /// Fails, leaving `current` and `previous` as they were, when the build
    /// can't be fetched or rejects the configuration, or `previous` can't be
    /// changed. Also fails when the daemon doesn't start on it, after trying
    /// to go back ([`Self::switch`]).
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
        policy::Policy::refresh(layout, &build.version)?;
        let working = self.last_working().await?;
        self.switch(&build.version, working.as_deref(), None, run)
            .await?;
        let cleaned = if working.is_some() {
            layout.prune()
        } else {
            layout.log_kept()
        };
        if let Err(error) = cleaned {
            log_error!(WARN, *error, "couldn't delete old builds");
        }
        Ok(())
    }

    /// Goes back to the previous build ([`Self::switch`]), unless it can't
    /// read the database ([`Self::way_back`]). After the managed mode's first
    /// update, the previous build is the module's package
    /// ([`InstalledBuild::Package`]).
    ///
    /// # Errors
    /// Fails when there is no previous build, when it can't read the database
    /// or that can't be told, and when it doesn't start.
    async fn rollback(&self, run: &mut UpdateRun) -> Result<()> {
        let layout = &self.layout;
        let previous = layout.previous()??;
        let current = layout.running_build();
        ensure!(
            current != previous,
            "piqueld {current} is both the current and the previous build: there is nothing to roll back to"
        );
        let (way, lock) = self
            .way_back(&current, &previous)
            .context("couldn't tell whether the previous build reads the database")?;
        if let Some(refusal) = way.refusal(previous.as_str().into()) {
            bail!(refusal);
        }
        layout.ensure_runs(&previous, &self.config_path)?;
        let working = self.last_working().await?;
        self.switch(&previous, working.as_deref(), lock, run).await
    }

    /// The version the build that runs ([`Layout::running`]) reports.
    fn running_version(&self) -> Result<String> {
        self.layout.reported_version(&self.layout.running_build())
    }

    /// What tells whether the build `previous` reads a database. `database`
    /// gives its schema version, or `None` when the build that runs was
    /// released before `piqueld schema-version`. It is called only when
    /// `previous` reports the version it reads.
    ///
    /// # Errors
    /// Fails when `database` does, or a build can't be asked.
    fn compatibility<'a>(
        &self,
        previous: &'a str,
        database: impl FnOnce() -> Result<Option<u64>>,
    ) -> Result<Compatibility<'a>> {
        if let Some(reads) = self.layout.schema_version(previous)?
            && let Some(database) = database()?
        {
            return Ok(Compatibility::Schemas {
                database,
                previous: reads,
            });
        }
        Ok(Compatibility::Versions {
            running: self.running_version()?,
            previous: previous.into(),
        })
    }

    /// What a rollback from the build `current`, which runs, to `previous`
    /// does with the database, and the data directory's lock, or `None` when a
    /// piqueld holds it. While the caller keeps the lock, no piqueld can update
    /// the database.
    ///
    /// # Errors
    /// Fails when the data directory can't be locked for another reason, when a
    /// build, the database or the list of backups can't be read, or, for
    /// [`Compatibility::Versions`], the newest backup. Also fails while a
    /// piqueld holds the lock and `current` may still update the database past
    /// what `previous` reads.
    fn way_back(&self, current: &str, previous: &str) -> Result<(WayBack, Option<DirectoryLock>)> {
        let data_dir = &self.config.server.data_dir;
        let lock = match DirectoryLock::acquire(data_dir) {
            Ok(lock) => Some(lock),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => None,
            Err(error) => {
                return Err(error).with_context(|| format!("lock {}", data_dir.display()));
            }
        };
        let backups = Backups::new(data_dir);
        let compatibility = self.compatibility(previous, || self.database_schema(current))?;
        let Compatibility::Schemas {
            previous: reads, ..
        } = compatibility
        else {
            let newest: Vec<_> = backups.newest()?.into_iter().collect();
            return Ok((compatibility.way_back(&newest), lock));
        };
        let way = compatibility.way_back(&backups.list()?);
        ensure!(
            way != WayBack::Keep
                || lock.is_some()
                || self.layout.schema_version(current)? <= Some(reads),
            "piqueld {current} runs but hasn't finished updating the database, which {} can't read afterwards: wait until it has, or stop it, as with sudo systemctl stop piqueld, then roll back again",
            InstalledBuild::from(previous).describe()
        );
        Ok((way, lock))
    }

    /// The schema version of the daemon's database, which the build `current`
    /// reads as the daemon's user, or `None` for a build released before
    /// `piqueld schema-version`.
    ///
    /// # Errors
    /// Fails when the database can't be read, or a restore is unfinished.
    fn database_schema(&self, current: &str) -> Result<Option<u64>> {
        Layout::printed_schema(
            self.as_daemon(current)?
                .args(["schema-version", "--database"])
                .output(),
        )
    }

    /// The build a restore of `backup` starts: `chosen`, or else the previous
    /// build when it can't read the schema of the one that runs, and `backup`
    /// is the newest it can read ([`Compatibility::way_back`]), else the one
    /// that runs. In the managed mode, that may be the module's package
    /// ([`Layout::running`]). With `chosen`, it asks no build which databases
    /// it reads.
    ///
    /// # Errors
    /// Fails when there is no pre-migration backup named `backup`, when
    /// `chosen` neither runs nor is the previous build, or when the build to
    /// start can't be told.
    fn restore_target(&self, backup: &str, chosen: Option<&str>) -> Result<String> {
        let backups = Backups::new(&self.config.server.data_dir).list()?;
        let (listed, _) = backups
            .iter()
            .find(|(listed, _)| listed.name() == backup)
            .with_context(|| format!("there is no pre-migration backup named {backup}"))?;
        let running = self.layout.running_build();
        if chosen == Some(running.as_str()) {
            return Ok(running);
        }
        let previous = self
            .layout
            .previous()
            .with_context(|| PreMigration::untold(backup))?
            .ok();
        if let Some(chosen) = chosen {
            ensure!(
                previous.as_deref() == Some(chosen),
                "{} neither runs nor is the previous build now, so nothing was restored: restore {backup} again",
                InstalledBuild::from(chosen).describe()
            );
            return Ok(chosen.to_owned());
        }
        let Some(previous) = previous else {
            return Ok(running);
        };
        let way = self
            .compatibility(&previous, || self.layout.schema_version(&running))
            .with_context(|| PreMigration::untold(backup))?
            .way_back(&backups);
        Ok(if way == WayBack::Restore(*listed) {
            previous
        } else {
            running
        })
    }

    /// Restores the pre-migration backup `backup` with the current build,
    /// which lists it, then starts `build` ([`Self::restore_target`]) on it,
    /// keeping the replaced state aside. When `build` replaces the current one,
    /// the last build that worked becomes `previous`. If the restore fails, or
    /// a build's link can't be changed, it tries to start the current build
    /// again.
    ///
    /// # Errors
    /// Fails, before the service stops, when `build` rejects the configuration,
    /// or it replaces the current one and a binary's link can't be changed.
    /// Also fails when the restore does, or the daemon doesn't start on `build`.
    async fn restore(&self, backup: &str, build: &str, run: &mut UpdateRun) -> Result<()> {
        let layout = &self.layout;
        let current = layout.running_build();
        let target = InstalledBuild::from(build).describe();
        layout.ensure_runs(build, &self.config_path)?;
        let [expected, ran] = [layout.expected(build)?, layout.expected(&current)?];
        let working = if build == current {
            None
        } else {
            layout.link_binaries()?;
            self.last_working().await?
        };
        self.set_phase(run, UpdateRunPhase::Restoring);
        tracing::info!("Restoring {backup} for {target}");
        match self.restore_compatible(&current, Path::new(backup), true) {
            Ok(said) => said.lines().for_each(|line| tracing::info!("{line}")),
            Err(error) => {
                let again = self.start_again(&ran).await;
                return Err(error.context(format!("couldn't restore {backup}; {again}")));
            }
        }
        self.set_phase(run, UpdateRunPhase::Restarting);
        let working = working.unwrap_or_else(|| PathBuf::from(&current));
        let started = if build == current {
            match layout.systemctl(&["restart", SERVICE]) {
                Ok(()) => self.answers(&expected).await,
                Err(error) => Err(error),
            }
        } else {
            self.start(&expected, |layout| {
                let links = layout.leave(&working, build)?;
                if let Err(error) = layout.link_current(build) {
                    layout.go_back(&links)?;
                    return Err(error);
                }
                Ok(())
            })
            .await
        };
        let Err(error) = started else {
            tracing::info!("{target} runs on {backup}");
            return Ok(());
        };
        let back = if build == current {
            String::new()
        } else if layout
            .linked("current")
            .as_deref()
            .unwrap_or(InstalledBuild::Package.name())
            == build
        {
            format!(", and sudo piqueld update --version {current} returns to piqueld {current}")
        } else {
            let again = self.start_again(&ran).await;
            return Err(error.context(format!(
                "couldn't go back to {target} after restoring {backup}; {again}"
            )));
        };
        Err(error.context(format!(
            "{target} didn't start on the restored {backup}; the state it replaced is in a rolled-back-<time> directory in the data directory{back}. See: journalctl -u piqueld"
        )))
    }

    /// Starts the stopped service on `ran`, the build it ran, as
    /// [`Self::answers`] takes it, and says whether that build answers.
    async fn start_again(&self, ran: &Path) -> String {
        let build = InstalledBuild::from(Layout::name(ran)).describe();
        let started = match self.layout.systemctl(&["start", SERVICE]) {
            Ok(()) => self.answers(ran).await,
            Err(error) => Err(error),
        };
        match started {
            Ok(()) => format!("{build} runs again"),
            Err(error) => {
                format!("{build} didn't start again: {error:#}; see: journalctl -u piqueld")
            }
        }
    }

    /// Downloads, checks and unpacks `build` into its directory, unless it
    /// is already there and a link names it, such as after a rollback. One that
    /// no link names is replaced, and put back if the new one can't take its
    /// place. Whatever root's umask and the archive's modes, the service's user
    /// can run its binaries and read the rest.
    async fn unpack(&self, build: &Build) -> Result<()> {
        let directory = self.layout.build(&build.version);
        let linked = LINKS
            .iter()
            .map(|link| self.layout.named(link))
            .collect::<Result<Vec<_>>>()?;
        if linked.contains(&Some(build.version.clone())) && directory.join("piqueld").exists() {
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
        let replaced = self
            .layout
            .builds
            .join(format!(".{}.replaced", build.version));
        if directory.exists() {
            remove(&replaced)?;
            fs::rename(&directory, &replaced)
                .with_context(|| format!("move {} aside", directory.display()))?;
        }
        if let Err(error) = fs::rename(&files, &directory) {
            if replaced.exists() {
                fs::rename(&replaced, &directory).with_context(|| {
                    format!(
                        "put {} back after failing to replace it: {error}",
                        directory.display()
                    )
                })?;
            }
            return Err(error)
                .with_context(|| format!("move the build to {}", directory.display()));
        }
        remove(&replaced)?;
        remove(&staging)
    }

    /// The last build that worked, as a link's target: the one whose daemon
    /// answers now, which `working` then names, else the one `working` names,
    /// if it is still installed. `None` when neither is known, as before a
    /// first update by a piqueld that keeps `working`.
    ///
    /// # Errors
    /// Fails when `working` can't be read or changed.
    async fn last_working(&self) -> Result<Option<PathBuf>> {
        if let Some(build) = self.answering(&self.daemon()?).await {
            self.layout.link("working", Some(&build))?;
            return Ok(Some(build));
        }
        Ok(self.layout.target("working")?.filter(|working| {
            working
                .file_name()
                .and_then(|name| self.layout.daemon(name.to_str()?).ok())
                .is_some_and(|daemon| daemon.exists())
        }))
    }

    /// Replaces the build that runs with `build`, and makes `working`
    /// ([`Self::last_working`]), or the build that runs for `None`, the
    /// previous one ([`Layout::leave`]). Holds `lock`, the data directory's,
    /// until `current` has changed, and drops it before the service restarts.
    ///
    /// # Errors
    /// Fails, leaving the service and the builds' links as they were, when a
    /// binary's link or `previous` can't be changed. Also fails when the daemon
    /// doesn't start on `build`, after [`Self::recover`].
    async fn switch(
        &self,
        build: &str,
        working: Option<&Path>,
        lock: Option<DirectoryLock>,
        run: &mut UpdateRun,
    ) -> Result<()> {
        let layout = &self.layout;
        let target = InstalledBuild::from(build).describe();
        let since_ms = piqueld_store::now_ms();
        let ran = layout.running_build();
        layout.link_binaries()?;
        let [expected, back] = [layout.expected(build)?, layout.expected(&ran)?];
        let links = layout.leave(working.unwrap_or(Path::new(&ran)), build)?;
        self.set_phase(run, UpdateRunPhase::Restarting);
        tracing::info!("Starting {target}");
        if let Err(error) = self
            .start(&expected, move |layout| {
                layout.link_current(build)?;
                drop(lock);
                Ok(())
            })
            .await
        {
            log_error!(WARN, *error, "couldn't start {target}");
            self.set_phase(run, UpdateRunPhase::RollingBack);
            return self.recover(build, &back, &links, since_ms).await;
        }
        tracing::info!("{target} is running");
        Ok(())
    }

    /// Installs the units of the build `expected` names, changes the links with `link`, then
    /// restarts the service and waits for that build to answer
    /// ([`Self::answers`]).
    async fn start(&self, expected: &Path, link: impl FnOnce(&Layout) -> Result<()>) -> Result<()> {
        let layout = &self.layout;
        layout.install_units(Layout::name(expected))?;
        link(layout)?;
        layout.systemctl(&["restart", SERVICE])?;
        self.answers(expected).await
    }

    /// The build whose daemon answers on `daemon`, as a link's target: the one
    /// the service's process runs ([`Layout::process`]), if that is the same
    /// process before and after the reply.
    async fn answering(&self, daemon: &piqueld_client::Client) -> Option<PathBuf> {
        let process = self.layout.process()?;
        daemon.system_status().await.ok()?;
        (self.layout.process()? == process).then_some(process.1)
    }

    /// Waits for the daemon to answer on its socket, then has `working` name
    /// its build ([`Layout::settle`]).
    ///
    /// # Errors
    /// Fails when no build is known to answer within [`START_TIMEOUT`], or
    /// when it is another one ([`Self::answering`]) than `expected`, from
    /// [`Layout::expected`].
    async fn answers(&self, expected: &Path) -> Result<()> {
        let daemon = self.daemon()?;
        let answering =
            piqueld_core::wait::poll_until(START_TIMEOUT, START_POLL, || self.answering(&daemon))
                .await
                .context("the daemon didn't answer, or its process couldn't be identified")?;
        ensure!(
            answering.ends_with(expected),
            "{} runs instead{}",
            InstalledBuild::from(Layout::name(&answering)).describe(),
            if answering.is_absolute() {
                format!(", {}", answering.with_file_name("piqueld").display())
            } else {
                String::new()
            }
        );
        self.layout.settle(&answering);
        Ok(())
    }

    /// Goes back from `failed`, which didn't start, to `ran`, the build that
    /// ran, from [`Layout::expected`], and to `links`, the links before, then fails either way. When
    /// `failed` updated the database since `since_ms`, it first has `failed`
    /// restore the backup it took before ([`Self::restore_compatible`]). If
    /// that fails, `failed` stays `current`, and `update restore` of that
    /// backup tries again.
    async fn recover(&self, failed: &str, ran: &Path, links: &Links, since_ms: i64) -> Result<()> {
        let restored = self.migrated_since(since_ms)?;
        let failed_build = InstalledBuild::from(failed).describe();
        let ran_build = InstalledBuild::from(Layout::name(ran)).describe();
        if let Some(backup) = &restored {
            tracing::warn!(
                "{failed_build} didn't start after updating the database; restoring {} for {ran_build}",
                backup.display()
            );
            if let Err(error) = self.restore_compatible(failed, backup, false) {
                let name = Path::new(backup.file_name().unwrap_or(backup.as_os_str())).display();
                bail!(
                    "{failed_build} didn't start after updating the database, and restoring the backup taken before failed: {error:#}. See: journalctl -u piqueld. Once you fix the cause, run sudo piqueld update restore {name}"
                );
            }
        } else {
            tracing::warn!("{failed_build} didn't start; going back to {ran_build}");
        }
        self.start(ran, |layout| layout.go_back(links))
            .await
            .with_context(|| {
                format!(
                    "neither {failed_build} nor {ran_build} started; see: journalctl -u piqueld"
                )
            })?;
        match restored {
            Some(backup) => bail!(
                "{failed_build} didn't start after updating the database, so {ran_build} runs again on the backup taken before, {}; the state it replaced is in a rolled-back-<time> directory in the data directory. See: journalctl -u piqueld",
                backup.display()
            ),
            None => bail!(
                "{failed_build} didn't start, so {ran_build} runs again; see: journalctl -u piqueld"
            ),
        }
    }

    /// Stops the service, then runs the build `version`'s `piqueld
    /// restore-compatible` as the daemon's user ([`Self::as_daemon`]): it
    /// restores the pre-migration backup named by `backup`'s last component,
    /// and moves the state it replaces into a `rolled-back-<time>` directory.
    /// It replaces a damaged database only when `replace_damaged` is set and
    /// `version` has that option. Returns what it printed.
    ///
    /// # Errors
    /// Fails when the service doesn't stop, or the restore fails.
    fn restore_compatible(
        &self,
        version: &str,
        backup: &Path,
        replace_damaged: bool,
    ) -> Result<String> {
        self.layout.systemctl(&["stop", SERVICE])?;
        let mut argument = std::ffi::OsString::from("--backup=");
        argument.push(backup.file_name().unwrap_or(backup.as_os_str()));
        let mut command = self.as_daemon(version)?;
        command
            .arg("restore-compatible")
            .arg(argument)
            .env(REPLACE_DAMAGED, replace_damaged.to_string());
        said(&mut command).with_context(|| format!("restore the database for piqueld {version}"))
    }

    /// The build `version`'s `piqueld` with the daemon's configuration, run as
    /// the data directory's owner, the daemon's user, with the service's
    /// groups ([`Layout::groups`]).
    ///
    /// # Errors
    /// Fails when the data directory or the groups can't be read, or for a
    /// package the launcher didn't name.
    fn as_daemon(&self, version: &str) -> Result<Command> {
        use std::os::unix::fs::MetadataExt;
        let data_dir = &self.config.server.data_dir;
        let owner =
            fs::metadata(data_dir).with_context(|| format!("read {}", data_dir.display()))?;
        let mut command = Command::new(&self.layout.setpriv);
        command
            .arg(format!("--reuid={}", owner.uid()))
            .arg(format!("--regid={}", owner.gid()))
            .arg(format!("--groups={}", self.layout.groups(owner.uid())?))
            .arg("--")
            .arg(self.layout.daemon(version)?)
            .arg("--config")
            .arg(&self.config_path);
        Ok(command)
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

/// Runs `command`, failing with its output unless it succeeds.
fn run(command: &mut Command) -> Result<()> {
    said(command).map(drop)
}

/// Runs `command` and returns its standard output, failing with all its output
/// unless it succeeds.
fn said(command: &mut Command) -> Result<String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let output = command.output().with_context(|| format!("run {name}"))?;
    ensure!(
        output.status.success(),
        "{name} failed ({}): {}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout).trim(),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests;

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
