use super::*;
use crate::backup::Manifest;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

/// A layout in a temporary directory.
fn layout(root: &Path) -> Layout {
    let layout = Layout {
        builds: root.join("lib"),
        host: Some(HostFiles {
            bin: root.join("bin"),
            units: root.join("units"),
        }),
        package: None,
        binary: None,
        systemctl: root.join("systemctl"),
        setpriv: root.join("setpriv"),
        exchange,
    };
    fs::create_dir_all(&layout.builds).expect("the builds directory is created");
    fs::create_dir_all(root.join("bin")).expect("the bin directory is created");
    layout
}

/// A build directory for `version`.
fn build(layout: &Layout, version: &str) {
    let directory = layout.build(version);
    fs::create_dir_all(&directory).expect("the build is created");
    fs::write(directory.join("piqueld"), version).expect("the daemon is written");
    fs::write(directory.join("piquelctl"), version).expect("the CLI is written");
}

/// Makes the updater fail to write the link `link` in `directory`, as on a
/// full disk, until the returned directory is made writable.
fn block(directory: &Path, link: &str) -> PathBuf {
    let staged = directory.join(format!(".{link}.new"));
    fs::create_dir_all(staged.join("file")).expect("the link's place is taken");
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o555)).expect("it can't be cleared");
    staged
}

/// Switching builds moves `current` and the binaries with it, and pruning
/// keeps only the current and previous builds.
#[test]
fn links_follow_the_current_build_and_pruning_keeps_the_previous() {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let layout = layout(temp.path());
    for version in ["0.1.0", "0.2.0", "0.3.0"] {
        build(&layout, version);
    }
    fs::create_dir(layout.builds.join(".0.4.0.partial")).expect("a leftover is created");
    layout
        .link("previous", "0.2.0")
        .expect("previous is linked");
    layout.link("current", "0.3.0").expect("current is linked");
    layout.link_binaries().expect("the binaries are linked");

    layout.prune().expect("old builds are pruned");

    assert_eq!(layout.linked("current").as_deref(), Some("0.3.0"));
    assert_eq!(layout.linked("previous").as_deref(), Some("0.2.0"));
    assert_eq!(
        fs::read_to_string(temp.path().join("bin/piqueld")).expect("the daemon resolves"),
        "0.3.0"
    );
    let mut left: Vec<_> = fs::read_dir(&layout.builds)
        .expect("the builds are listed")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .into_string()
                .expect("a name")
        })
        .collect();
    left.sort();
    assert_eq!(left, ["0.2.0", "0.3.0", "current", "previous"]);
}

/// A version names a build's directory, so one that would leave the builds
/// directory is refused.
#[test]
fn versions_that_leave_the_builds_directory_are_refused() {
    for version in ["../etc", ".hidden", "0.3.0/..", "", "current", "previous"] {
        assert!(Build::version(version).is_err(), "{version:?}");
    }
    assert_eq!(
        Build::version("v0.4.0-nightly.20261125").expect("a nightly's version"),
        "0.4.0-nightly.20261125"
    );
}

/// An updater of `layout`, whose daemon's directories are in `root`.
fn updater(layout: Layout, root: &Path) -> Updater {
    let mut config = DaemonConfig::default();
    config.server.data_dir = root.join("data");
    config.server.runtime_dir = root.join("run");
    Updater {
        layout,
        config_path: root.join("piqueld.toml"),
        config,
        http: reqwest::Client::new(),
    }
}

#[tokio::test]
async fn a_status_that_cannot_be_written_does_not_stop_a_rollback() {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let updater = updater(layout(temp.path()), temp.path());

    let error = updater
        .run(UpdateAction::Rollback, None, None)
        .await
        .expect_err("there is no previous build");

    assert_eq!(
        error.to_string(),
        "there is no previous build to roll back to"
    );
}

/// The script of [`Host`]'s `systemctl`, which fails for an unknown command or
/// service. Starting the service runs `bin/piqueld`, and links the socket the
/// daemon answers on only if that succeeds. It succeeds either way, as for a
/// `Type=simple` unit.
const SYSTEMCTL: &str = r#"cd "$(dirname "$0")" || exit 1
echo "systemctl $*" >>calls.log
case "$*" in
daemon-reload) ;;
"stop piqueld") rm -f run/piqueld.sock ;;
"start piqueld" | "restart piqueld")
    rm -f run/piqueld.sock
    if bin/piqueld --config piqueld.toml; then ln -s daemon.sock run/piqueld.sock; fi
    ;;
*) exit 1 ;;
esac"#;
/// The script of a managed [`Host`]'s `bin/piqueld`, which runs the current
/// build, or the package without one, as the module's launcher does.
const LAUNCHER: &str = r#"cd "$(dirname "$0")/.." || exit 1
if [ -e lib/current ]; then exec lib/current/piqueld "$@"; fi
exec package/piqueld "$@""#;
/// The name of a backup dated later than any run, as one that a build takes
/// when it updates the database.
const MIGRATION_BACKUP: &str = "pre-1-99999999999999";

/// A host in a temporary directory that runs piqueld 0.2.0, which replaced
/// 0.1.0. Its `bin` holds copies of the binaries, as an older install script
/// left them, not links.
struct Host {
    root: tempfile::TempDir,
    updater: Updater,
}

impl Host {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a temporary directory");
        let layout = layout(root.path());
        for directory in ["units", "data", "run"] {
            fs::create_dir(root.path().join(directory)).expect("the directory is created");
        }
        fs::write(root.path().join("calls.log"), "").expect("the log is created");
        Self::write_script(&layout.systemctl, SYSTEMCTL);
        let owner =
            fs::metadata(root.path().join("data")).expect("the data directory has an owner");
        Self::write_script(&layout.setpriv, &Self::setpriv(owner.uid(), owner.gid()));
        for version in ["0.1.0", "0.2.0"] {
            Self::write_build(root.path(), &layout.build(version), version, ":", "exit 1");
        }
        layout
            .link("previous", "0.1.0")
            .expect("previous is linked");
        layout.link("current", "0.2.0").expect("current is linked");
        for (file, installed) in [
            ("piqueld", "bin/piqueld"),
            ("piquelctl", "bin/piquelctl"),
            ("piqueld.service", "units/piqueld.service"),
        ] {
            fs::copy(
                layout.build("0.2.0").join(file),
                root.path().join(installed),
            )
            .expect("the file is installed");
        }
        symlink("daemon.sock", root.path().join("run/piqueld.sock")).expect("the daemon answers");
        let listener = tokio::net::UnixListener::bind(root.path().join("run/daemon.sock"))
            .expect("the daemon's socket binds");
        let log = root.path().join("calls.log");
        let daemon = axum::Router::new().fallback(move || {
            let calls = fs::read_to_string(&log).expect("the log reads");
            let version = calls
                .lines()
                .rev()
                .find_map(|call| call.strip_suffix(" starts"));
            std::future::ready(axum::Json(serde_json::json!({"data": {
                "status": "running",
                "api_version": "v1",
                "daemon_version": version.unwrap_or("0.2.0"),
                "instance_id": "instance-test",
            }})))
        });
        tokio::spawn(async move { axum::serve(listener, daemon).await });
        let updater = updater(layout, root.path());
        Self { root, updater }
    }

    /// A NixOS host with managed updates that runs piqueld 0.2.0, which
    /// replaced the module's package, piqueld 0.1.0.
    fn managed() -> Self {
        let mut host = Self::new();
        let root = host.root.path();
        Self::write_build(root, &root.join("package"), "0.1.0", ":", "exit 1");
        Self::write_script(&root.join("bin/piqueld"), LAUNCHER);
        let layout = &mut host.updater.layout;
        layout.host = None;
        layout.package = Some(root.join("package/piqueld"));
        layout.binary = Some(layout.build("0.2.0").join("piqueld"));
        layout
            .link("previous", "package")
            .expect("previous is linked");
        host
    }

    /// The script of a `setpriv` that runs the command as the current user,
    /// and fails unless the arguments name the user `uid` and the group `gid`.
    fn setpriv(uid: u32, gid: u32) -> String {
        format!(
            r#"cd "$(dirname "$0")" || exit 1
[ "$1 $2 $3 $4" = "--reuid={uid} --regid={gid} --init-groups --" ] || exit 1
shift 4
exec "$@""#
        )
    }

    /// Writes an executable shell script to `path`.
    fn write_script(path: &Path, script: &str) {
        fs::write(path, format!("#!/bin/sh\n{script}\n")).expect("the script is written");
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .expect("the script is executable");
    }

    /// Writes the build `version` of the host in `root` to `directory`. Its
    /// `piqueld` reports `version` and accepts that host's configuration. In
    /// `root`, it runs the shell command `start` when the service starts it
    /// and `restore` to restore a backup, and exits as that command does. It
    /// fails for any other arguments.
    fn write_build(root: &Path, directory: &Path, version: &str, start: &str, restore: &str) {
        fs::create_dir_all(directory).expect("the build is created");
        let root = root.display();
        Self::write_script(
            &directory.join("piqueld"),
            &format!(
                r#"cd "{root}" || exit 1
case "$#: $*" in
"1: --version") echo "piqueld {version}" ;;
"3: check-config --config {root}/piqueld.toml")
    echo "{version} checks its configuration" >>calls.log
    ;;
"2: --config piqueld.toml")
    echo "{version} starts" >>calls.log
    {start}
    ;;
"4: --config {root}/piqueld.toml restore-compatible --backup="*)
    echo "{version} restores ${{4#--backup=}}" >>calls.log
    {restore}
    ;;
*) exit 1 ;;
esac"#
            ),
        );
        Self::write_script(&directory.join("piquelctl"), "");
        fs::write(directory.join("piqueld.service"), version).expect("the unit is written");
    }

    /// Writes the pre-migration backup `name`, which piqueld `taken_by` took.
    /// Panics unless `name` ends in a time in Unix milliseconds.
    fn write_backup(&self, name: &str, taken_by: &str) {
        let backup = self.root.path().join("data/backups").join(name);
        fs::create_dir_all(&backup).expect("the backup is created");
        let created_at_ms = name
            .rsplit('-')
            .next()
            .and_then(|created| created.parse().ok())
            .expect("the name holds when it was taken");
        let manifest = Manifest {
            format: 1,
            schema_version: 1,
            daemon_version: taken_by.to_owned(),
            instance_id: "instance-test".to_owned(),
            created_at_ms,
        };
        fs::write(
            backup.join("backup.json"),
            serde_json::to_vec(&manifest).expect("the manifest serializes"),
        )
        .expect("the manifest is written");
    }

    /// The archive that [`Self::update`] installs `version` from.
    fn archive(&self, version: &str) -> PathBuf {
        self.root
            .path()
            .join(format!("piqueld-{version}-x86_64-linux.tar.gz"))
    }

    /// Publishes the build `version` for [`Self::update`], with `start` and
    /// `restore` as [`Self::write_build`] takes them.
    fn publish(&self, version: &str, start: &str, restore: &str) {
        let files = self.root.path().join("files");
        Self::write_build(self.root.path(), &files, version, start, restore);
        let archive = self.archive(version);
        run(Command::new("tar")
            .args(["--create", "--gzip", "--file"])
            .arg(&archive)
            .arg("--directory")
            .arg(self.root.path())
            .arg("files"))
        .expect("the archive is written");
        let digest = Sha256::digest(fs::read(&archive).expect("the archive reads"));
        fs::write(
            self.root.path().join("SHA256SUMS"),
            format!("{digest:x}  piqueld-{version}-x86_64-linux.tar.gz\n"),
        )
        .expect("the checksums are written");
    }

    /// Updates to the published build `version`.
    async fn update(&self, version: &str) -> Result<()> {
        self.updater
            .run(UpdateAction::Update, Some(version), Some(self.root.path()))
            .await
    }

    /// Rolls back to the previous build.
    async fn rollback(&self) -> Result<()> {
        self.updater.run(UpdateAction::Rollback, None, None).await
    }

    /// Makes exchanging two links fail as on a filesystem that can't.
    fn refuse_exchanges(&mut self) {
        self.updater.layout.exchange = |_, _| Err(rustix::io::Errno::INVAL.into());
    }

    /// Runs `sudo ln -sfn <build> <link>` by hand, without the `sudo`.
    fn link_by_hand(&self, link: &str, build: &str) {
        run(Command::new("ln")
            .args(["-sfn", build])
            .arg(self.updater.layout.builds.join(link)))
        .expect("the link changes");
    }

    /// Restores the pre-migration backup `backup`.
    async fn restore(&self, backup: &str) -> Result<()> {
        self.updater
            .run(UpdateAction::Restore, Some(backup), None)
            .await
    }

    /// The builds `current` and `previous` name.
    fn links(&self) -> [Option<String>; 2] {
        ["current", "previous"].map(|link| self.updater.layout.linked(link))
    }

    /// The updater's latest run, from [`RUN_FILE`].
    fn recorded(&self) -> UpdateRun {
        let run = fs::read(self.root.path().join("data").join(RUN_FILE)).expect("the run reads");
        serde_json::from_slice(&run).expect("the run parses")
    }

    /// The calls to `systemctl`, and which build checked its configuration,
    /// started or restored a backup, in order.
    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.root.path().join("calls.log"))
            .expect("the log reads")
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The version of the daemon that answers.
    async fn answering(&self) -> String {
        let daemon = self.updater.daemon().expect("the client is built");
        let status = daemon.system_status().await.expect("the daemon answers");
        status.daemon_version
    }
}

/// `current` and `previous`, as [`Host::links`] returns them.
fn links(current: &str, previous: &str) -> [Option<String>; 2] {
    [current, previous].map(|build| Some(build.to_owned()))
}

#[tokio::test]
async fn a_damaged_download_changes_nothing() {
    let host = Host::new();
    host.publish("0.3.0", ":", "exit 1");
    fs::write(host.archive("0.3.0"), "half an archive").expect("the archive is damaged");

    let error = host.update("0.3.0").await.expect_err("the checksum fails");

    let why = "doesn't match its SHA-256";
    assert!(error.to_string().contains(why), "{error:#}");
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
    assert!(!host.updater.layout.build("0.3.0").exists());
    assert!(host.calls().is_empty(), "{:?}", host.calls());
    let recorded = host.recorded();
    assert_eq!(recorded.state, UpdateRunState::Failed);
    assert!(
        recorded
            .message
            .as_ref()
            .is_some_and(|message| message.contains(why)),
        "{recorded:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_build_that_does_not_start_is_rolled_back() {
    let host = Host::new();
    host.publish("0.3.0", "exit 1", "exit 1");

    let error = host
        .update("0.3.0")
        .await
        .expect_err("the build doesn't start");

    let why = "piqueld 0.3.0 didn't start, so piqueld 0.2.0 runs again; see: journalctl -u piqueld";
    assert_eq!(error.to_string(), why);
    assert_eq!(
        host.calls(),
        [
            "0.3.0 checks its configuration",
            "systemctl daemon-reload",
            "systemctl restart piqueld",
            "0.3.0 starts",
            "systemctl daemon-reload",
            "systemctl restart piqueld",
            "0.2.0 starts",
        ]
    );
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
    assert_eq!(host.answering().await, "0.2.0");
    let recorded = host.recorded();
    assert_eq!(recorded.state, UpdateRunState::Failed);
    assert_eq!(recorded.message.as_deref(), Some(why));
}

#[tokio::test(start_paused = true)]
async fn a_backup_from_an_earlier_update_is_never_restored() {
    let host = Host::new();
    host.write_backup("pre-1-1", "0.3.0");
    host.publish("0.3.0", "exit 1", ":");

    host.update("0.3.0")
        .await
        .expect_err("the build doesn't start");

    assert_eq!(
        host.calls(),
        [
            "0.3.0 checks its configuration",
            "systemctl daemon-reload",
            "systemctl restart piqueld",
            "0.3.0 starts",
            "systemctl daemon-reload",
            "systemctl restart piqueld",
            "0.2.0 starts",
        ]
    );
    assert_eq!(host.answering().await, "0.2.0");
}

#[tokio::test(start_paused = true)]
async fn an_updated_database_is_restored_for_the_build_that_ran() {
    let host = Host::new();
    host.write_backup("pre-1-1", "0.2.0");
    host.write_backup(MIGRATION_BACKUP, "0.3.0");
    host.publish("0.3.0", "exit 1", ":");

    let error = host
        .update("0.3.0")
        .await
        .expect_err("the build doesn't start");

    assert!(
        error
            .to_string()
            .contains("so piqueld 0.2.0 runs again on the backup taken before"),
        "{error:#}"
    );
    assert_eq!(
        host.calls(),
        [
            "0.3.0 checks its configuration",
            "systemctl daemon-reload",
            "systemctl restart piqueld",
            "0.3.0 starts",
            "systemctl stop piqueld",
            &format!("0.3.0 restores {MIGRATION_BACKUP}"),
            "systemctl daemon-reload",
            "systemctl restart piqueld",
            "0.2.0 starts",
        ]
    );
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
    assert_eq!(host.answering().await, "0.2.0");
}

#[tokio::test(start_paused = true)]
async fn an_updated_database_that_cannot_be_restored_keeps_its_build() {
    let host = Host::new();
    host.write_backup(MIGRATION_BACKUP, "0.3.0");
    host.publish("0.3.0", "exit 1", "exit 1");

    let error = host
        .update("0.3.0")
        .await
        .expect_err("the build doesn't start");

    assert!(
        error.to_string().contains(&format!(
            "sudo piqueld update restore {MIGRATION_BACKUP} restores it and goes back to piqueld 0.2.0"
        )),
        "{error:#}"
    );
    assert_eq!(
        host.calls(),
        [
            "0.3.0 checks its configuration",
            "systemctl daemon-reload",
            "systemctl restart piqueld",
            "0.3.0 starts",
            "systemctl stop piqueld",
            &format!("0.3.0 restores {MIGRATION_BACKUP}"),
        ]
    );
    assert_eq!(host.links(), links("0.3.0", "0.2.0"));
    assert_eq!(
        host.updater
            .restore_target(MIGRATION_BACKUP)
            .expect("the backup is listed"),
        "0.2.0"
    );
    for version in ["0.2.0", "0.3.0"] {
        assert!(
            host.updater.layout.build(version).join("piqueld").exists(),
            "{version}"
        );
    }
}

#[tokio::test]
async fn a_rollback_across_a_database_update_is_refused() {
    let host = Host::new();
    host.write_backup("pre-1-1", "0.2.0");

    let error = host
        .rollback()
        .await
        .expect_err("piqueld 0.1.0 can't read the database");

    assert!(
        error.to_string().contains("piqueld update restore pre-1-1"),
        "{error:#}"
    );
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
    assert!(host.calls().is_empty(), "{:?}", host.calls());
}

#[tokio::test]
async fn an_interrupted_download_is_replaced_by_the_next_update() {
    let host = Host::new();
    let layout = &host.updater.layout;
    let partial = layout.builds.join(".0.3.0.partial");
    fs::create_dir_all(partial.join("files")).expect("the partial download is created");
    build(layout, "0.3.0");
    host.publish("0.3.0", ":", "exit 1");

    host.update("0.3.0").await.expect("the update succeeds");

    assert_eq!(
        host.calls(),
        [
            "0.3.0 checks its configuration",
            "systemctl daemon-reload",
            "systemctl restart piqueld",
            "0.3.0 starts",
        ]
    );
    assert_eq!(host.links(), links("0.3.0", "0.2.0"));
    assert_eq!(host.answering().await, "0.3.0");
    assert!(!partial.exists());
    assert_eq!(host.recorded().state, UpdateRunState::Succeeded);
}

#[tokio::test]
async fn a_second_updater_leaves_the_first_ones_status() {
    let host = Host::new();
    let status = host.root.path().join("data").join(RUN_FILE);
    fs::write(&status, "the first run").expect("the status is written");
    let _first = host.updater.layout.lock().expect("the first updater locks");

    let error = host
        .rollback()
        .await
        .expect_err("the first updater still runs");

    assert_eq!(error.to_string(), "another piqueld update is running");
    assert_eq!(
        fs::read_to_string(&status).expect("the status reads"),
        "the first run"
    );
}

#[tokio::test(start_paused = true)]
async fn an_interrupted_update_rolls_back_to_the_build_that_ran() {
    let host = Host::new();
    host.publish("0.3.0", "exit 1", "exit 1");
    tokio::time::timeout(START_TIMEOUT / 2, host.update("0.3.0"))
        .await
        .expect_err("the updater stops while piqueld 0.3.0 starts");

    host.rollback().await.expect("the rollback succeeds");

    assert_eq!(host.answering().await, "0.2.0");
    assert_eq!(host.links(), links("0.2.0", "0.3.0"));
}

#[tokio::test(start_paused = true)]
async fn an_interrupted_rollback_rolls_back_to_the_build_that_ran() {
    let host = Host::new();
    Host::write_build(
        host.root.path(),
        &host.updater.layout.build("0.1.0"),
        "0.1.0",
        "exit 1",
        "exit 1",
    );
    tokio::time::timeout(START_TIMEOUT / 2, host.rollback())
        .await
        .expect_err("the updater stops while piqueld 0.1.0 starts");

    host.rollback().await.expect("the rollback succeeds");

    assert_eq!(host.answering().await, "0.2.0");
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
}

#[tokio::test(start_paused = true)]
async fn a_failed_rollback_goes_back_when_no_link_can_be_written() {
    let host = Host::new();
    let layout = &host.updater.layout;
    let root = host.root.path();
    Host::write_build(root, &layout.build("0.1.0"), "0.1.0", "exit 1", "exit 1");
    layout.link_binaries().expect("the binaries are linked");
    let bin = root.join("bin");
    let blocked = [
        (&layout.builds, "current"),
        (&layout.builds, "previous"),
        (&bin, "piqueld"),
        (&bin, "piquelctl"),
    ]
    .map(|(directory, link)| block(directory, link));

    let error = host
        .rollback()
        .await
        .expect_err("piqueld 0.1.0 doesn't start");

    for staged in blocked {
        fs::set_permissions(staged, fs::Permissions::from_mode(0o755))
            .expect("it can be cleared again");
    }
    assert_eq!(
        error.to_string(),
        "piqueld 0.1.0 didn't start, so piqueld 0.2.0 runs again; see: journalctl -u piqueld"
    );
    assert_eq!(host.answering().await, "0.2.0");
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
}

#[tokio::test]
async fn an_update_succeeds_when_an_old_build_cannot_be_deleted() {
    let host = Host::new();
    host.publish("0.3.0", ":", "exit 1");
    let old = host.updater.layout.build("0.1.0");
    let set_mode = |mode| {
        fs::set_permissions(&old, fs::Permissions::from_mode(mode)).expect("the mode changes");
    };
    set_mode(0o555);

    let updated = host.update("0.3.0").await;

    set_mode(0o755);
    updated.expect("piqueld 0.3.0 runs");
    assert!(old.exists(), "piqueld 0.1.0 couldn't be deleted");
    assert_eq!(host.recorded().state, UpdateRunState::Succeeded);
}

#[tokio::test]
async fn an_update_replaces_a_unit_in_one_step() {
    let host = Host::new();
    let kept = host.root.path().join("kept.service");
    fs::hard_link(host.root.path().join("units/piqueld.service"), &kept)
        .expect("the installed unit is linked");
    host.publish("0.3.0", ":", "exit 1");

    host.update("0.3.0").await.expect("the update succeeds");

    assert_eq!(
        fs::read_to_string(&kept).expect("the replaced unit reads"),
        "0.2.0"
    );
}

#[tokio::test]
async fn a_restore_that_cannot_return_to_the_package_starts_the_build_again() {
    let host = Host::managed();
    let builds = &host.updater.layout.builds;
    host.write_backup(MIGRATION_BACKUP, "0.2.0");
    Host::write_build(
        host.root.path(),
        &builds.join("0.2.0"),
        "0.2.0",
        ":",
        "chmod 555 lib",
    );

    let error = host
        .restore(MIGRATION_BACKUP)
        .await
        .expect_err("current can't be removed");

    fs::set_permissions(builds, fs::Permissions::from_mode(0o755)).expect("the mode changes");
    assert!(
        error.to_string().ends_with("piqueld 0.2.0 runs again"),
        "{error:#}"
    );
    assert_eq!(host.answering().await, "0.2.0");
}

#[tokio::test(start_paused = true)]
async fn an_update_after_an_interrupted_one_keeps_the_last_build_that_ran() {
    let host = Host::new();
    host.publish("0.3.0", "exit 1", "exit 1");
    tokio::time::timeout(START_TIMEOUT / 2, host.update("0.3.0"))
        .await
        .expect_err("the updater stops while piqueld 0.3.0 starts");

    host.update("0.3.0")
        .await
        .expect_err("piqueld 0.3.0 is already installed");
    host.publish("0.4.0", ":", "exit 1");
    host.update("0.4.0").await.expect("piqueld 0.4.0 starts");
    host.link_by_hand("previous", "0.2.0");
    host.rollback().await.expect("the rollback succeeds");

    assert_eq!(host.answering().await, "0.2.0");
    assert_eq!(host.links(), links("0.2.0", "0.4.0"));
}

#[tokio::test]
async fn an_update_keeps_a_build_whose_daemon_runs_until_the_restart() {
    let host = Host::new();
    let layout = &host.updater.layout;
    let next = layout.build("0.3.0");
    Host::write_build(host.root.path(), &next, "0.3.0", ":", "exit 1");
    for (link, build) in [("previous", "0.2.0"), ("current", "0.3.0")] {
        layout.link(link, build).expect("the link changes");
    }
    host.publish("0.4.0", ":", "exit 1");

    host.update("0.4.0").await.expect("piqueld 0.4.0 starts");

    assert!(layout.build("0.2.0").exists(), "piqueld 0.2.0 is kept");
}

#[tokio::test]
async fn the_build_that_ran_survives_a_link_that_cannot_change() {
    for (exchanges, blocked, rolls_back) in [
        (true, "current", false),
        (true, "previous", false),
        (false, "current", false),
        (false, "current", true),
        (false, "previous", false),
        (false, "previous", true),
    ] {
        let case = format!("{exchanges} {blocked} {rolls_back}");
        let mut host = Host::new();
        if !exchanges {
            host.refuse_exchanges();
        }
        host.publish("0.3.0", ":", "exit 1");
        block(&host.updater.layout.builds, blocked);

        let error = if rolls_back {
            host.rollback().await
        } else {
            host.update("0.3.0").await
        }
        .expect_err(&case);

        let left = host.links();
        assert_eq!(left, links("0.2.0", "0.1.0"), "{case}: {error:#}");
        assert_eq!(host.answering().await, "0.2.0", "{case}: {error:#}");
    }
}

#[tokio::test(start_paused = true)]
async fn without_exchanges_a_failed_rollback_goes_back() {
    let mut host = Host::new();
    host.refuse_exchanges();
    let older = host.updater.layout.build("0.1.0");
    Host::write_build(host.root.path(), &older, "0.1.0", "exit 1", "exit 1");

    host.rollback()
        .await
        .expect_err("piqueld 0.1.0 doesn't start");

    assert_eq!(host.answering().await, "0.2.0");
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
}

#[tokio::test(start_paused = true)]
async fn without_exchanges_a_build_that_does_not_answer_is_replaced_only_by_hand() {
    let mut host = Host::new();
    host.refuse_exchanges();
    host.publish("0.3.0", "exit 1", "exit 1");
    tokio::time::timeout(START_TIMEOUT / 2, host.update("0.3.0"))
        .await
        .expect_err("the updater stops while piqueld 0.3.0 starts");
    let calls = host.calls();

    let error = host.rollback().await.expect_err("the rollback is refused");

    let why = "piqueld 0.3.0 doesn't answer, so piqueld didn't switch to piqueld 0.2.0";
    assert!(error.to_string().contains(why), "{error:#}");
    assert_eq!(host.links(), links("0.3.0", "0.2.0"));
    assert_eq!(
        host.calls()[calls.len()..],
        ["0.2.0 checks its configuration"]
    );

    host.link_by_hand("current", "0.2.0");
    host.link_by_hand("previous", "0.3.0");
    host.updater
        .layout
        .systemctl(&["restart", SERVICE])
        .expect("the service restarts");
    assert_eq!(host.answering().await, "0.2.0");
}

#[tokio::test]
async fn without_exchanges_a_restore_of_an_older_build_changes_nothing() {
    let mut host = Host::new();
    host.refuse_exchanges();
    let older = host.updater.layout.build("0.1.0");
    Host::write_build(host.root.path(), &older, "0.1.0", ":", ":");
    host.write_backup("pre-1-1", "0.2.0");

    let error = host
        .restore("pre-1-1")
        .await
        .expect_err("the restore is refused");

    assert!(
        error.to_string().contains("nothing was changed"),
        "{error:#}"
    );
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
    assert_eq!(host.calls(), ["0.1.0 checks its configuration"]);

    host.link_by_hand("current", "0.1.0");
    host.link_by_hand("previous", "0.2.0");
    host.restore("pre-1-1").await.expect("the restore succeeds");
    assert_eq!(host.answering().await, "0.1.0");
    assert_eq!(host.links(), links("0.1.0", "0.2.0"));
}

#[tokio::test(start_paused = true)]
async fn without_exchanges_a_failed_restore_says_how_to_go_back() {
    let mut host = Host::new();
    host.refuse_exchanges();
    let ran = host.updater.layout.build("0.2.0");
    Host::write_build(host.root.path(), &ran, "0.2.0", ":", ":");
    host.write_backup(MIGRATION_BACKUP, "0.3.0");
    host.publish("0.3.0", "exit 1", "exit 1");

    let error = host
        .update("0.3.0")
        .await
        .expect_err("the build doesn't start");

    let advice = format!(
        "run sudo ln -sfn 0.2.0 {}/current first: sudo piqueld update restore {MIGRATION_BACKUP} restores it and goes back to piqueld 0.2.0",
        host.updater.layout.builds.display()
    );
    assert!(error.to_string().contains(&advice), "{error:#}");
    host.link_by_hand("current", "0.2.0");
    host.restore(MIGRATION_BACKUP)
        .await
        .expect("the restore succeeds");
    assert_eq!(host.answering().await, "0.2.0");
}

#[tokio::test]
async fn an_update_that_cannot_record_the_package_that_ran_changes_nothing() {
    let mut host = Host::managed();
    host.publish("0.3.0", ":", "exit 1");
    host.update("0.3.0").await.expect("the build starts");
    let layout = &mut host.updater.layout;
    layout.link("current", "0.2.0").expect("current is linked");
    layout
        .link("previous", "0.3.0")
        .expect("previous is linked");
    layout.binary.clone_from(&layout.package);
    block(&layout.builds, "previous");

    host.update("0.3.0")
        .await
        .expect_err("previous can't be written");

    assert_eq!(host.links(), links("0.2.0", "0.3.0"));
}

#[tokio::test(start_paused = true)]
async fn a_rollback_to_a_package_that_does_not_start_goes_back() {
    let host = Host::managed();
    let root = host.root.path();
    Host::write_build(root, &root.join("package"), "0.1.0", "exit 1", "exit 1");

    host.rollback()
        .await
        .expect_err("the package doesn't start");

    assert_eq!(host.answering().await, "0.2.0");
    assert_eq!(host.links(), links("0.2.0", "package"));
}
