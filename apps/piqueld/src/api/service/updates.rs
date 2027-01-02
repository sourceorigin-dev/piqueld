//! Checks for newer piqueld builds on the release channel the installation
//! follows, as the daemon settings `updates.check`,
//! `updates.check_interval_minutes` and `updates.channel` say, and asks the
//! root updater (`crate::updater`) to install one, or roll back, where the
//! install script set piqueld up or with NixOS's managed updates.

use super::{ApplicationError, ApplicationService};
use crate::backup::{Backups, Compatibility, Manifest, PreMigration, WayBack};
use crate::updater::NoPrevious;
use anyhow::Context as _;
use parking_lot::Mutex;
use piqueld_config::UpdatesConfig;
use piqueld_core::api::{
    DatabaseBackup, InstallMethod, InstalledBuild, ReleaseNotes, RequestedAction, UpdateAction,
    UpdateRequest, UpdateRun, UpdateRunState, UpdateStatus,
};
use piqueld_core::version::{Channel, Feed, Version};
use piqueld_core::{ErrorChain as _, EventKind};
use piqueld_store::now_ms;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Time before checking again after a check failed, such as at boot before
/// the network is up; it doubles with each failure in a row, up to
/// `updates.check_interval_minutes`.
const RETRY_INTERVAL: Duration = Duration::from_mins(10);
/// Time after which a run the updater hasn't finished no longer blocks
/// another, such as one whose request it never took.
const RUN_TIMEOUT: Duration = Duration::from_mins(30);
/// The updater's path unit, which takes the daemon's requests, as the
/// install script and the updater install it.
const UPDATE_PATH_UNIT: &str = "/etc/systemd/system/piqueld-update.path";
/// The runtime directory whose request the path unit watches.
const UPDATE_RUNTIME_DIR: &str = "/run/piqueld";
/// Time between looks at the updater's latest run, for its notification.
const RUN_POLL: Duration = Duration::from_mins(1);
/// Time a check may take, redirects included.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// Time to wait for optional notes.
const NOTES_TIMEOUT: Duration = Duration::from_secs(5);
/// Time the previous build may take to say which schema it reads.
const SCHEMA_TIMEOUT: Duration = Duration::from_secs(30);
/// Time to leave for sending the update status back to the caller.
const RESPONSE_MARGIN: Duration = Duration::from_secs(2);

/// The release channel's feed, and what its last check found.
pub(super) struct Updates {
    /// The simulated installation's running version in the browser fixture.
    #[cfg(feature = "fake-docker")]
    fixture: Option<Version>,
    /// The daemon configuration's `[updates]`.
    config: UpdatesConfig,
    /// Fetches the feeds, within [`CHECK_TIMEOUT`].
    client: reqwest::Client,
    /// How this binary was installed.
    install: InstallMethod,
    /// What the last check found, which the status reports.
    last: Mutex<LastCheck>,
    /// Where the updater takes requests and records its runs; absent without
    /// a configuration, as in tests.
    directories: Option<Directories>,
    /// The latest run this daemon asked for, when it couldn't be written to
    /// [`crate::updater::RUN_FILE`]. The daemon holds the lock while it reads
    /// or writes either; the updater writes the file without it.
    unwritten: Mutex<Option<Unwritten>>,
    /// The previous build that [`Self::ask_previous`] last asked.
    asked: Mutex<Option<Asked>>,
}

/// A previous build asked for the newest schema version it reads.
struct Asked {
    /// The build.
    build: String,
    /// The newest schema version it reads, `None` if it was released before
    /// `piqueld schema-version`, or why asking it failed.
    schema: Result<Option<u64>, String>,
}

/// A run that couldn't be written to [`crate::updater::RUN_FILE`].
struct Unwritten {
    /// The run, as it would have been written.
    run: UpdateRun,
    /// The file's content just after the failed write; `None` if it was
    /// deleted or can't be read.
    stale: Option<Vec<u8>>,
}

/// The daemon's directories the updater shares (see `crate::updater`).
#[derive(Clone)]
struct Directories {
    /// The data directory, holding the updater's latest run.
    data: PathBuf,
    /// The runtime directory, where the daemon writes its requests.
    runtime: PathBuf,
}

impl Directories {
    /// The path of [`crate::updater::RUN_FILE`].
    fn run_file(&self) -> PathBuf {
        self.data.join(crate::updater::RUN_FILE)
    }
}

/// What the last check of a channel found.
#[derive(Clone, Default)]
struct LastCheck {
    /// The channel it checked; a check of another channel tells nothing.
    channel: Option<Channel>,
    /// The channel's newest build, from the last check that reached its feed.
    latest: Option<Feed>,
    /// The changes since the running build through `latest`, newest first.
    release_notes: Vec<ReleaseNotes>,
    /// When it last checked, in Unix milliseconds.
    checked_at_ms: Option<i64>,
    /// Why the last check couldn't read the feed, if it couldn't.
    error: Option<String>,
}

impl Updates {
    /// Reads the default feeds, until [`Self::configured`].
    pub(super) fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            config: UpdatesConfig::default(),
            client: reqwest::Client::builder()
                .timeout(CHECK_TIMEOUT)
                .user_agent(format!("piqueld/{}", piqueld_core::version::NUMBER))
                .build()?,
            install: Self::install_method(),
            last: Mutex::default(),
            directories: None,
            #[cfg(feature = "fake-docker")]
            fixture: None,
            unwritten: Mutex::default(),
            asked: Mutex::default(),
        })
    }

    /// Reads the feeds `config` names, with the same client, and shares its
    /// directories with the updater.
    pub(super) fn configured(&self, config: &piqueld_config::DaemonConfig) -> Self {
        Self {
            config: config.updates.clone(),
            client: self.client.clone(),
            install: self.install,
            last: Mutex::default(),
            directories: Some(Directories {
                data: config.server.data_dir.clone(),
                runtime: config.server.runtime_dir.clone(),
            }),
            #[cfg(feature = "fake-docker")]
            fixture: None,
            unwritten: Mutex::default(),
            asked: Mutex::default(),
        }
    }

    /// The updater's latest run: [`Self::unwritten`] until the updater writes
    /// [`crate::updater::RUN_FILE`], then the file's. One the updater never
    /// finished, such as on a reboot, has failed after [`RUN_TIMEOUT`]. `None`
    /// without a configuration or a run, or when the file can't be read or
    /// parsed; a parse error is logged. Locks `self.unwritten`.
    fn run(&self) -> Option<UpdateRun> {
        let path = self.directories.as_ref()?.run_file();
        let mut unwritten = self.unwritten.lock();
        let written = std::fs::read(&path).ok();
        unwritten.take_if(|unwritten| written.is_some() && written != unwritten.stale);
        let mut run = match &*unwritten {
            Some(unwritten) => unwritten.run.clone(),
            None => serde_json::from_slice(&written?)
                .inspect_err(|error| {
                    log_error!(WARN, *error, path = %path.display(), "unreadable update run");
                })
                .ok()?,
        };
        drop(unwritten);
        let timeout = i64::try_from(RUN_TIMEOUT.as_millis()).unwrap_or(i64::MAX);
        if run.in_progress() && now_ms() - run.started_at_ms > timeout {
            run.state = UpdateRunState::Failed.into();
            run.phase = None;
            run.message = Some(
                "the updater didn't finish within 30 minutes; see: journalctl -u piqueld-update"
                    .into(),
            );
        }
        Some(run)
    }

    /// Returns the directories where the updater takes requests and records runs.
    /// # Errors
    /// Returns `UpdateUnavailable` if the installation cannot accept updater requests.
    fn updater(&self, status: &UpdateStatus) -> Result<&Directories, ApplicationError> {
        let unavailable = |why: String| Err(ApplicationError::UpdateUnavailable(why));
        let Some(directories) = &self.directories else {
            return unavailable("this daemon runs without a configuration".into());
        };
        if self.install != InstallMethod::Script {
            let how = status
                .how_to_update()
                .unwrap_or_else(|| "Update it the way you installed it.".into());
            return unavailable(format!(
                "piqueld updates itself only where the install script set it up, or with NixOS's managed updates; {how}"
            ));
        }
        #[cfg(feature = "fake-docker")]
        if self.fixture.is_some() && directories.runtime != Path::new(UPDATE_RUNTIME_DIR) {
            return Ok(directories);
        }
        if !Path::new(UPDATE_PATH_UNIT).exists() {
            return unavailable(
                "this host lacks the units that apply updates: run the install script again, or update on the host with sudo piqueld update".into(),
            );
        }
        if directories.runtime != Path::new(UPDATE_RUNTIME_DIR) {
            return unavailable(format!(
                "the update units take requests in {UPDATE_RUNTIME_DIR}, but server.runtime_dir is {}; update on the host with sudo piqueld update",
                directories.runtime.display()
            ));
        }
        Ok(directories)
    }

    /// Asks the updater for `request`, and reports it as `run`, which has
    /// failed if the request can't be written. Locks `self.unwritten`.
    /// # Errors
    /// [`ApplicationError::UpdateFile`] when the request can't be written.
    fn request(
        &self,
        directories: &Directories,
        request: &UpdateRequest,
        mut run: UpdateRun,
    ) -> Result<(), ApplicationError> {
        self.report(directories, &run);
        ApplicationService::write_atomically(
            &directories.runtime.join(crate::updater::REQUEST_FILE),
            request,
        )
        .inspect_err(|_| {
            run.state = UpdateRunState::Failed.into();
            run.finished_at_ms = Some(now_ms());
            run.message = Some("the daemon couldn't ask the updater; see its log".into());
            self.report(directories, &run);
        })
    }

    /// Writes `run` to [`crate::updater::RUN_FILE`]. If that fails, it logs the
    /// error, deletes the file, and keeps `run` in [`Self::unwritten`] until
    /// the next report or the updater's own. Locks `self.unwritten`.
    fn report(&self, directories: &Directories, run: &UpdateRun) {
        let path = directories.run_file();
        let mut unwritten = self.unwritten.lock();
        *unwritten = None;
        if let Err(error) = ApplicationService::write_atomically(&path, run) {
            log_error!(WARN, error, "couldn't record the requested update run");
            match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    log_error!(WARN, error, path = %path.display(), "couldn't delete the last update run");
                }
                _ => {}
            }
            *unwritten = Some(Unwritten {
                run: run.clone(),
                stale: std::fs::read(&path).ok(),
            });
        }
    }

    /// The data directory's pre-migration backups, newest first; none
    /// without a configuration, as in tests, or when they can't be listed.
    fn backups(&self) -> Vec<(PreMigration, Manifest)> {
        let Some(directories) = &self.directories else {
            return Vec::new();
        };
        Backups::new(&directories.data)
            .list()
            .inspect_err(|error| log_error!(WARN, *error, "couldn't list the backups"))
            .unwrap_or_default()
    }

    /// The previous build ([`crate::updater::Layout::previous`]).
    /// [`NoPrevious`] also without a configuration, or on a host neither the
    /// install script nor NixOS's managed updates set up.
    ///
    /// # Errors
    /// Fails when it can't be told.
    fn installed_before(&self) -> anyhow::Result<Result<String, NoPrevious>> {
        if self.install != InstallMethod::Script || self.directories.is_none() {
            return Ok(Err(NoPrevious::default()));
        }
        crate::updater::Layout::detect().previous()
    }

    /// Asks the previous build which schema it reads, for up to
    /// [`SCHEMA_TIMEOUT`], and keeps the answer, or the error, for
    /// [`Self::previous`]. Logs an error unless it repeats the one kept. Does
    /// nothing when that build has already answered, or when there is no
    /// previous build or it can't be told. Locks `self.asked`, but not while it
    /// waits.
    async fn ask_previous(&self) {
        let Ok(Ok(build)) = self.installed_before() else {
            return;
        };
        let answered = |asked: &Asked| asked.build == build && asked.schema.is_ok();
        if self.asked.lock().as_ref().is_some_and(answered) {
            return;
        }
        let ask = async {
            let command = crate::updater::Layout::detect().schema_command(&build)?;
            let mut command = tokio::process::Command::from(command);
            let output = tokio::time::timeout(SCHEMA_TIMEOUT, command.kill_on_drop(true).output());
            crate::updater::Layout::printed_schema(output.await.context("it took too long")?)
        };
        let schema = ask
            .await
            .with_context(|| format!("ask piqueld {build} which database schema it reads"));
        let mut asked = self.asked.lock();
        let schema = schema.map_err(|error| {
            let why = format!("{error:#}");
            if !matches!(&*asked, Some(Asked { schema: Err(kept), .. }) if *kept == why) {
                log_error!(WARN, *error, "couldn't ask the previous build");
            }
            why
        });
        *asked = Some(Asked { build, schema });
    }

    /// The previous build ([`Self::installed_before`]), and what a rollback
    /// to it does with the database, given `backups` ([`Self::backups`]).
    /// Locks `self.asked`.
    ///
    /// # Errors
    /// Says why that can't be told, such as before [`Self::ask_previous`] has
    /// the build's answer.
    fn previous(
        &self,
        backups: &[(PreMigration, Manifest)],
    ) -> anyhow::Result<Result<(String, WayBack), NoPrevious>> {
        #[cfg(feature = "fake-docker")]
        if let Some(version) = &self.fixture {
            return Ok(if version.number == Version::current().number {
                Err(NoPrevious::default())
            } else {
                Ok((Version::current().number, WayBack::Keep))
            });
        }
        let build = match self.installed_before()? {
            Ok(build) => build,
            Err(none) => return Ok(Err(none)),
        };
        let schema = match &*self.asked.lock() {
            Some(asked) if asked.build == build => {
                asked.schema.clone().map_err(anyhow::Error::msg)?
            }
            _ => anyhow::bail!(
                "piqueld hasn't heard yet from {} which database it reads; try again in a minute",
                InstalledBuild::from(build.as_str()).describe()
            ),
        };
        let compatibility = schema.map_or_else(
            || Compatibility::Versions {
                running: piqueld_core::version::NUMBER.to_owned(),
                previous: build.as_str().into(),
            },
            |previous| Compatibility::Schemas {
                database: piqueld_store::SCHEMA_VERSION,
                previous,
            },
        );
        let way = compatibility.way_back(backups);
        Ok(Ok((build, way)))
    }

    /// The build to start on a restore of the backup `name`, one of `backups`
    /// ([`Self::backups`]): the previous one if going back to it needs that
    /// backup, else the one that runs. Locks `self.asked`.
    ///
    /// # Errors
    /// Fails as [`Self::previous`] does.
    fn restore_target(
        &self,
        name: &str,
        backups: &[(PreMigration, Manifest)],
    ) -> anyhow::Result<String> {
        Ok(match self.previous(backups)? {
            Ok((previous, WayBack::Restore(backup))) if backup.name() == name => previous,
            _ => crate::updater::Layout::detect().running_build(),
        })
    }

    /// How this binary was installed, from where it runs: the Nix store, a
    /// build directory of the install script's (`crate::updater::Layout`), a
    /// binary an older script copied to `/usr/local/bin`, or elsewhere.
    /// NixOS's managed mode updates as the script's does, though its
    /// module's package, in the Nix store, runs before the first update.
    fn install_method() -> InstallMethod {
        if crate::updater::Layout::detect().is_managed() {
            return InstallMethod::Script;
        }
        let builds = Path::new("/usr/local/lib/piqueld");
        match std::env::current_exe() {
            Ok(path) if path.starts_with("/nix/store") => InstallMethod::Nix,
            Ok(path)
                if path.starts_with(builds)
                    || builds
                        .canonicalize()
                        .is_ok_and(|root| path.starts_with(root))
                    || path == Path::new("/usr/local/bin/piqueld") =>
            {
                InstallMethod::Script
            }
            _ => InstallMethod::Other,
        }
    }

    /// The last check, as of now.
    fn last(&self) -> LastCheck {
        self.last.lock().clone()
    }

    /// Returns the channel's newest build and any notes since the running
    /// build. Returns `FeedError` if the build feed can't be read.
    async fn fetch(&self, channel: Channel) -> Result<(Feed, Vec<ReleaseNotes>), FeedError> {
        let deadline = Instant::now() + CHECK_TIMEOUT - RESPONSE_MARGIN;
        let feed: Feed = self.read(channel, &channel.feed_file()).await?;
        let current = Version::current();
        let notes = if feed.version.is_newer_than(&current) {
            let notes = self.pending_notes(channel, &current, &feed.version);
            tokio::time::timeout_at(deadline.min(Instant::now() + NOTES_TIMEOUT), notes)
                .await
                .inspect_err(|error| log_error!(WARN, *error, "release notes timed out"))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Ok((feed, notes))
    }

    /// Returns notes after `current` through `latest`, or an empty list if
    /// the history is unavailable or stale. Locks `self.last` to check the cache.
    async fn pending_notes(
        &self,
        channel: Channel,
        current: &Version,
        latest: &Version,
    ) -> Vec<ReleaseNotes> {
        {
            let last = self.last.lock();
            if last.channel == Some(channel)
                && last
                    .release_notes
                    .first()
                    .is_some_and(|notes| notes.version == *latest)
            {
                return last.release_notes.clone();
            }
        }
        let history: Result<Vec<ReleaseNotes>, _> =
            self.read(channel, &format!("{channel}-notes.json")).await;
        let mut notes = match history {
            Ok(notes) => notes,
            Err(FeedError::Missing { .. }) => return Vec::new(),
            Err(error) => {
                log_error!(WARN, error, "couldn't load release notes");
                return Vec::new();
            }
        };
        notes.retain(|entry| {
            entry.version.channel.as_deref() == Some(channel.as_str())
                && entry.version.is_newer_than(current)
                && (entry.version == *latest || latest.is_newer_than(&entry.version))
        });
        if notes.first().is_none_or(|entry| entry.version != *latest) {
            return Vec::new();
        }
        notes
    }

    /// Reads `file` from the channel's feed directory as `T`. Returns
    /// `FeedError` if the request fails or the response can't be decoded.
    async fn read<T: serde::de::DeserializeOwned>(
        &self,
        channel: Channel,
        file: &str,
    ) -> Result<T, FeedError> {
        let url = format!("{}/{}", self.config.feed_url.trim_end_matches('/'), file);
        let response = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|source| FeedError::Reach {
                url: url.clone(),
                source,
            })?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(FeedError::Missing { channel, url });
        }
        let response = response
            .error_for_status()
            .map_err(|source| FeedError::Status {
                url: url.clone(),
                source,
            })?;
        response
            .json()
            .await
            .map_err(|source| FeedError::Decode { url, source })
    }
}

/// Why a channel's feed couldn't be fetched, which the update status shows.
#[derive(Debug, thiserror::Error)]
enum FeedError {
    /// The request to `url` failed.
    #[error("couldn't reach {url}")]
    Reach {
        /// The feed's URL.
        url: String,
        /// The request's error.
        #[source]
        source: reqwest::Error,
    },
    /// `channel` publishes no feed at `url`.
    #[error("the {channel} channel has no published build at {url}")]
    Missing {
        /// The channel whose feed is missing.
        channel: Channel,
        /// Where its feed would be.
        url: String,
    },
    /// `url` answered with an error status.
    #[error("couldn't read {url}")]
    Status {
        /// The feed's URL.
        url: String,
        /// The request's error.
        #[source]
        source: reqwest::Error,
    },
    /// `url` answered with something other than a feed.
    #[error("{url} isn't a channel feed")]
    Decode {
        /// The feed's URL.
        url: String,
        /// The request's error.
        #[source]
        source: reqwest::Error,
    },
}

impl ApplicationService {
    /// Returns a simulated script installation running `current` with `latest` as
    /// its last update check and `config`'s directories for updater requests and runs.
    #[cfg(feature = "fake-docker")]
    #[must_use]
    pub fn with_fixture_updates(
        mut self,
        config: &piqueld_config::DaemonConfig,
        current: Version,
        latest: Feed,
    ) -> Self {
        let mut updates = self.updates.configured(config);
        updates.fixture = Some(current);
        updates.install = InstallMethod::Script;
        *updates.last.get_mut() = LastCheck {
            channel: Some(self.store.settings().updates.channel),
            latest: Some(latest),
            ..LastCheck::default()
        };
        self.updates = updates.into();
        self
    }

    /// The channel this installation follows and whether, as of the last
    /// check, it has a newer build than this daemon.
    #[must_use]
    pub fn update_status(&self) -> UpdateStatus {
        let settings = self.store.settings().updates;
        let current = Version::current();
        #[cfg(feature = "fake-docker")]
        let current = self.updates.fixture.clone().unwrap_or(current);
        let last = self.updates.last();
        let last = if last.channel == Some(settings.channel) {
            last
        } else {
            LastCheck::default()
        };
        let backups = self.updates.backups();
        let (previous, restores) = match self.updates.previous(&backups) {
            Ok(Ok((previous, WayBack::Keep))) => (Some(previous), None),
            Ok(Ok((previous, WayBack::Restore(backup)))) => (Some(previous), Some(backup.name())),
            Ok(Ok((_, WayBack::Stranded)) | Err(_)) | Err(_) => (None, None),
        };
        UpdateStatus {
            available: last
                .latest
                .as_ref()
                .is_some_and(|latest| latest.version.is_newer_than(&current)),
            current,
            channel: settings.channel.into(),
            checks: settings.check,
            check_interval_minutes: settings.check_interval_minutes,
            install: self.updates.install.into(),
            latest: last.latest,
            release_notes: last.release_notes,
            checked_at_ms: last.checked_at_ms,
            error: last.error,
            previous,
            run: self.updates.run(),
            backups: backups
                .into_iter()
                .map(|(backup, manifest)| DatabaseBackup {
                    name: backup.name(),
                    created_at_ms: manifest.created_at_ms,
                    schema_version: manifest.schema_version,
                    taken_by: manifest.daemon_version,
                })
                .collect(),
            rollback_restores: restores,
        }
    }

    /// Checks the channel's feed now. The first time it finds a newer build
    /// than this daemon, it records an `update_available` event, which
    /// notifies. A feed it can't read is the status's `error`. A check the
    /// channel changed during tells nothing, so it returns the status
    /// without recording it.
    /// # Errors
    /// Returns storage errors.
    pub async fn check_for_updates(&self) -> Result<UpdateStatus, ApplicationError> {
        let channel = self.store.settings().updates.channel;
        let fetched = self.updates.fetch(channel).await;
        let available = {
            let mut last = self.updates.last.lock();
            if self.store.settings().updates.channel != channel {
                drop(last);
                return Ok(self.update_status());
            }
            if last.channel != Some(channel) {
                *last = LastCheck::default();
            }
            last.channel = Some(channel);
            last.checked_at_ms = Some(now_ms());
            match fetched {
                Ok((feed, notes)) => {
                    let available = feed
                        .version
                        .is_newer_than(&Version::current())
                        .then(|| feed.version.number.clone());
                    last.latest = Some(feed);
                    last.release_notes = notes;
                    last.error = None;
                    available
                }
                Err(error) => {
                    last.error = Some(error.chain());
                    None
                }
            }
        };
        if let Some(number) = available {
            let message = format!(
                "piqueld {number} is available on the {channel} channel (running {})",
                piqueld_core::version::NUMBER
            );
            self.store
                .record_daemon_event_once(EventKind::UpdateAvailable, &number, &message, None)
                .await?;
        }
        Ok(self.update_status())
    }

    /// Asks the updater, which runs as root, to install the channel's newer
    /// build, roll back, or restore the pre-migration backup `backup`, then
    /// restart piqueld; the status's `run` follows it. The path unit watches
    /// only [`UPDATE_RUNTIME_DIR`]'s request, and the updater refuses an
    /// older number, which a later commit can have.
    /// # Errors
    /// [`ApplicationError::UpdateUnavailable`] when this host can't update
    /// from piqueld, or has nothing to go to, [`ApplicationError::UpdateRunning`]
    /// while a run hasn't finished, and storage or file errors.
    pub fn request_update(
        &self,
        action: UpdateAction,
        backup: Option<&str>,
    ) -> Result<UpdateStatus, ApplicationError> {
        let status = self.update_status();
        let unavailable = |why: String| Err(ApplicationError::UpdateUnavailable(why));
        let directories = self.updates.updater(&status)?;
        if status.run.as_ref().is_some_and(UpdateRun::in_progress) {
            return Err(ApplicationError::UpdateRunning);
        }
        let version = match action {
            UpdateAction::Update => match status.latest.as_ref().filter(|_| status.available) {
                Some(latest) if !status.installable() => {
                    let hint = if latest.version.number == status.current.number {
                        String::new()
                    } else {
                        format!(
                            ": install it on the host with sudo piqueld update --version {}",
                            latest.version.number
                        )
                    };
                    return unavailable(format!(
                        "piqueld {} isn't a newer version than {}{hint}",
                        latest.version.number, status.current.number
                    ));
                }
                Some(latest) => Some(latest.version.number.clone()),
                None => {
                    return unavailable(format!(
                        "the {} channel has no newer build than {}",
                        status.channel, status.current.number
                    ));
                }
            },
            UpdateAction::Rollback => match self.updates.previous(&self.updates.backups()) {
                Ok(Ok((previous, way))) => match way.refusal(previous.as_str().into()) {
                    Some(refusal) => return unavailable(refusal),
                    None => Some(previous),
                },
                Ok(Err(none)) => return unavailable(none.to_string()),
                Err(error) => return unavailable(format!("{error:#}")),
            },
            UpdateAction::Restore => match backup {
                Some(name) if status.backups.iter().any(|listed| listed.name == name) => {
                    match self.updates.restore_target(name, &self.updates.backups()) {
                        Ok(build) => Some(build),
                        Err(error) => {
                            return unavailable(format!("nothing was restored: {error:#}"));
                        }
                    }
                }
                Some(name) => {
                    return unavailable(format!("there is no pre-migration backup named {name}"));
                }
                None => return unavailable("a restore names its backup".into()),
            },
        };
        let run = UpdateRun {
            action: action.into(),
            version: version.clone(),
            state: UpdateRunState::Requested.into(),
            phase: None,
            message: None,
            started_at_ms: now_ms(),
            finished_at_ms: None,
            backup: backup
                .filter(|_| action == UpdateAction::Restore)
                .map(str::to_owned),
        };
        let request = UpdateRequest {
            action: match (action, version, &run.backup) {
                (UpdateAction::Update, Some(version), _) => RequestedAction::Update { version },
                (UpdateAction::Restore, build, Some(backup)) => RequestedAction::Restore {
                    backup: backup.clone(),
                    build,
                },
                _ => RequestedAction::Rollback,
            },
            started_at_ms: Some(run.started_at_ms),
        };
        self.updates.request(directories, &request, run)?;
        Ok(self.update_status())
    }

    /// Replaces `path` with `value` as JSON, so a reader never sees half of
    /// it.
    fn write_atomically(
        path: &Path,
        value: &impl serde::Serialize,
    ) -> Result<(), ApplicationError> {
        let staged = path.with_extension("new");
        serde_json::to_vec(value)
            .map_err(std::io::Error::from)
            .and_then(|bytes| {
                std::fs::write(&staged, bytes)?;
                std::fs::rename(&staged, path)
            })
            .map_err(|source| ApplicationError::UpdateFile {
                path: path.to_owned(),
                source,
            })
    }

    /// Records the updater's latest run once it finished, as an
    /// `update_succeeded` or `update_failed` event about when it started,
    /// which notifies once per run.
    /// # Errors
    /// Returns storage errors.
    async fn record_finished_run(&self) -> Result<(), ApplicationError> {
        let Some(run) = self.updates.run().filter(|run| !run.in_progress()) else {
            return Ok(());
        };
        let subject = run.subject();
        let (kind, message) = if run.state == UpdateRunState::Succeeded {
            let message = format!("The {subject} succeeded, and piqueld runs on it");
            (EventKind::UpdateSucceeded, message)
        } else {
            let why = run.message.as_deref().unwrap_or("see the updater's log");
            (
                EventKind::UpdateFailed,
                format!("The {subject} failed: {why}"),
            )
        };
        self.store
            .record_daemon_event_once(
                kind,
                &run.started_at_ms.to_string(),
                &message,
                Some(run.finished_at_ms.unwrap_or(run.started_at_ms)),
            )
            .await?;
        Ok(())
    }

    /// Records the updater's latest run once it finished, which notifies
    /// ([`Self::record_finished_run`]), then asks the previous build which
    /// schema it reads, until it answers ([`Updates::ask_previous`]). Does both
    /// at once, then again [`RUN_POLL`] after each time, until cancelled.
    pub(super) async fn watch_update_runs(&self, cancellation: CancellationToken) {
        loop {
            if let Err(error) = self.record_finished_run().await {
                log_error!(ERROR, error, "couldn't record the updater's run");
            }
            tokio::select! {
                () = cancellation.cancelled() => return,
                () = self.updates.ask_previous() => {}
            }
            tokio::select! {
                () = cancellation.cancelled() => return,
                () = piqueld_core::wait::pause(RUN_POLL) => {}
            }
        }
    }

    /// While `updates.check` is on, checks the channel at once, then every
    /// `updates.check_interval_minutes`, or sooner after a failed check (see
    /// [`RETRY_INTERVAL`]), until cancelled. A change to an `updates`
    /// setting applies at once, and checks the channel then.
    pub(super) async fn watch_updates(&self, cancellation: CancellationToken) {
        let mut settings = self.store.settings_changes();
        let mut watched = settings.borrow_and_update().effective().updates.clone();
        let mut next = Instant::now();
        let mut retry = RETRY_INTERVAL;
        loop {
            tokio::select! {
                () = cancellation.cancelled() => return,
                Ok(()) = settings.changed() => {
                    let updates = settings.borrow_and_update().effective().updates.clone();
                    if updates != watched {
                        (watched, next, retry) = (updates, Instant::now(), RETRY_INTERVAL);
                    }
                    continue;
                }
                () = piqueld_core::wait::pause(next), if watched.check => {}
            }
            let checked = tokio::select! {
                () = cancellation.cancelled() => return,
                checked = self.check_for_updates() => checked,
            };
            let failed = match checked {
                Ok(UpdateStatus {
                    error: Some(error), ..
                }) => {
                    tracing::warn!(%error, "couldn't check for updates");
                    true
                }
                Ok(_) => false,
                Err(error) => {
                    log_error!(ERROR, error, "couldn't record an update check");
                    true
                }
            };
            let interval = Duration::from_mins(watched.check_interval_minutes.into());
            next = Instant::now()
                + if failed {
                    let wait = retry.min(interval);
                    retry = (retry * 2).min(interval);
                    wait
                } else {
                    retry = RETRY_INTERVAL;
                    interval
                };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use piqueld_store::Store;
    use std::future::IntoFuture;
    use std::sync::Arc;

    /// A check finds the channel's newer build, and records it as available
    /// once, however often it checks.
    #[tokio::test]
    async fn a_newer_build_on_the_channel_is_available_and_recorded_once() {
        let feed = Feed {
            version: Version {
                number: "9.0.0-nightly.20991231".into(),
                commit: Some("f".repeat(40)),
                committed_at_ms: Some(i64::MAX),
                channel: Some("nightly".into()),
            },
            notes_url: "https://example.com/notes".into(),
            archive_url: "https://example.com/archive.tar.gz".into(),
            archive_sha256: "0".repeat(64),
        };
        let published = feed.clone();
        let notes = |version| ReleaseNotes {
            version,
            sections: vec![piqueld_core::api::ReleaseSection {
                heading: Some("Highlights".into()),
                changes: vec!["Retry failed checks sooner.".into()],
            }],
            changelog: Vec::new(),
        };
        let latest = notes(feed.version.clone());
        let skipped = notes(Version {
            number: "9.0.0-nightly.20991230".into(),
            committed_at_ms: Some(i64::MAX - 1),
            ..feed.version.clone()
        });
        let history = vec![
            notes(Version {
                number: "10.0.0-nightly.21000101".into(),
                ..feed.version.clone()
            }),
            latest.clone(),
            notes(Version {
                channel: Some("stable".into()),
                ..skipped.version.clone()
            }),
            skipped.clone(),
            notes(Version {
                channel: Some("nightly".into()),
                ..Version::current()
            }),
        ];
        let feeds = axum::Router::new()
            .route(
                "/nightly.json",
                axum::routing::get(move || std::future::ready(axum::Json(published.clone()))),
            )
            .route(
                "/nightly-notes.json",
                axum::routing::get(move || std::future::ready(axum::Json(history.clone()))),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("the feed server binds");
        let address = listener
            .local_addr()
            .expect("the feed server has an address");
        let server = tokio::spawn(axum::serve(listener, feeds).into_future());
        let temp = tempfile::tempdir().expect("a temporary directory");
        let store = Arc::new(
            Store::open_unsynced(temp.path().join("db"))
                .await
                .expect("the store opens"),
        );
        let mut config = piqueld_config::DaemonConfig::default();
        config.updates.feed_url = format!("http://{address}");
        let service = ApplicationService::unconnected(store.clone(), temp.path())
            .await
            .with_configuration(&config);
        store
            .set_setting(
                piqueld_store::Actor::Daemon,
                "updates.channel",
                Some(serde_json::json!("nightly")),
            )
            .await
            .expect("the channel is set");

        let status = service
            .check_for_updates()
            .await
            .expect("the first check succeeds");
        service
            .check_for_updates()
            .await
            .expect("the second check succeeds");
        server.abort();

        assert!(status.available, "{status:?}");
        assert_eq!(status.channel, Channel::Nightly);
        assert_eq!(status.latest, Some(feed));
        assert_eq!(status.release_notes, [latest, skipped]);
        assert_eq!(status.error, None);
        let again = store
            .record_daemon_event_once(
                EventKind::UpdateAvailable,
                "9.0.0-nightly.20991231",
                "again",
                None,
            )
            .await
            .expect("the update is recorded");
        assert!(!again, "both checks recorded the update once");
    }

    /// Only a host the install script set up updates from piqueld; another
    /// is told how to update instead, and no request is written.
    #[tokio::test]
    async fn hosts_the_script_didnt_set_up_are_told_how_to_update() {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let store = Arc::new(
            Store::open_unsynced(temp.path().join("db"))
                .await
                .expect("the store opens"),
        );
        let mut config = piqueld_config::DaemonConfig::default();
        config.server.runtime_dir = temp.path().join("run");
        std::fs::create_dir(&config.server.runtime_dir).expect("the runtime directory is created");
        let service = ApplicationService::unconnected(store, temp.path())
            .await
            .with_configuration(&config);

        let refused = service.request_update(UpdateAction::Update, None);

        assert!(
            matches!(&refused, Err(ApplicationError::UpdateUnavailable(why)) if why.contains("install script")),
            "{refused:?}"
        );
        assert!(
            !config
                .server
                .runtime_dir
                .join(crate::updater::REQUEST_FILE)
                .exists()
        );
    }

    /// A finished run of the updater notifies once, however often the
    /// daemon looks at it.
    #[tokio::test]
    async fn a_finished_run_is_recorded_once() {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let store = Arc::new(
            Store::open_unsynced(temp.path().join("db"))
                .await
                .expect("the store opens"),
        );
        let mut config = piqueld_config::DaemonConfig::default();
        config.server.data_dir = temp.path().to_path_buf();
        let service = ApplicationService::unconnected(store.clone(), temp.path())
            .await
            .with_configuration(&config);
        let run = UpdateRun {
            action: UpdateAction::Update.into(),
            version: Some("9.0.0".into()),
            state: UpdateRunState::Failed.into(),
            phase: None,
            message: Some("piqueld 9.0.0 didn't start, so piqueld 0.1.0 runs again".into()),
            started_at_ms: 1_000,
            finished_at_ms: Some(2_000),
            backup: None,
        };
        std::fs::write(
            temp.path().join(crate::updater::RUN_FILE),
            serde_json::to_vec(&run).expect("the run serializes"),
        )
        .expect("the run file is written");

        service
            .record_finished_run()
            .await
            .expect("the run is recorded");
        service
            .record_finished_run()
            .await
            .expect("the run is looked at again");

        let again = store
            .record_daemon_event_once(EventKind::UpdateFailed, "1000", "again", None)
            .await
            .expect("the store answers");
        assert!(!again, "the run was recorded once");
    }

    #[test]
    fn a_status_that_cannot_be_written_does_not_stop_the_request() {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let mut config = piqueld_config::DaemonConfig::default();
        config.server.data_dir = temp.path().join("data");
        config.server.runtime_dir = temp.path().join("run");
        let updates = Updates::new()
            .expect("the client is built")
            .configured(&config);
        let directories = updates
            .directories
            .as_ref()
            .expect("the configuration names them");
        for directory in [&directories.data, &directories.runtime] {
            std::fs::create_dir(directory).expect("the directory is created");
        }
        let run = |state: UpdateRunState, started_at_ms| UpdateRun {
            action: UpdateAction::Rollback.into(),
            version: Some("0.1.0".into()),
            state: state.into(),
            phase: None,
            message: None,
            started_at_ms,
            finished_at_ms: None,
            backup: None,
        };
        updates.report(directories, &run(UpdateRunState::Succeeded, 1));
        std::fs::create_dir(directories.run_file().with_extension("new"))
            .expect("the status can't be staged");
        let requested = run(UpdateRunState::Requested, now_ms());
        let request = UpdateRequest {
            action: RequestedAction::Rollback,
            started_at_ms: Some(requested.started_at_ms),
        };

        updates
            .request(directories, &request, requested.clone())
            .expect("the updater is asked");

        assert!(
            directories
                .runtime
                .join(crate::updater::REQUEST_FILE)
                .exists()
        );
        assert_eq!(updates.run(), Some(requested.clone()));
        assert!(!directories.run_file().exists());

        let finished = run(
            UpdateRunState::Succeeded,
            requested.started_at_ms.saturating_sub(1),
        );
        std::fs::write(
            directories.run_file(),
            serde_json::to_vec(&finished).expect("the run is JSON"),
        )
        .expect("the updater records its run");
        assert_eq!(updates.run(), Some(finished));
        std::fs::remove_file(directories.run_file()).expect("the record is deleted");
        assert_eq!(updates.run(), None, "the request doesn't come back");

        std::fs::remove_dir_all(&directories.runtime).expect("requests can't be written");
        let error = updates
            .request(directories, &request, requested)
            .expect_err("the updater can't be asked");

        assert!(
            matches!(&error, ApplicationError::UpdateFile { path, .. } if path.starts_with(&directories.runtime)),
            "{error:?}"
        );
        assert!(
            updates
                .run()
                .is_some_and(|run| run.state == UpdateRunState::Failed)
        );
    }
}
