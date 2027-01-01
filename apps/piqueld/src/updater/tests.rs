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
        proc: root.join("proc"),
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

/// Points the link `name` at `build`.
fn link_one(layout: &Layout, name: &str, build: &str) {
    layout
        .link(name, Some(Path::new(build)))
        .expect("the build is linked");
}

/// Points `current` and `previous` at `builds`.
fn link(layout: &Layout, builds: [&str; 2]) {
    link_one(layout, "current", builds[0]);
    link_one(layout, "previous", builds[1]);
}

/// A directory nothing can be created in or deleted from, until dropped.
struct ReadOnly(PathBuf);

impl ReadOnly {
    /// Makes `directory` read-only.
    fn new(directory: PathBuf) -> Self {
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o555))
            .expect("the directory is made read-only");
        Self(directory)
    }

    /// Makes the updater fail to write the file or link `name` in
    /// `directory`, as on a full disk.
    fn block(directory: &Path, name: &str) -> Self {
        let staged = directory.join(format!(".{name}.new"));
        fs::create_dir_all(staged.join("file")).expect("the file's place is taken");
        Self::new(staged)
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        if self.0.exists() {
            fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755))
                .expect("the directory is made writable");
        }
    }
}

/// Switching builds moves `current` and the binaries with it, and pruning
/// keeps only the builds a link names, or all of them if a link can't be read.
#[test]
fn links_follow_the_current_build_and_pruning_keeps_the_linked() {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let layout = layout(temp.path());
    for version in ["0.0.1", "0.1.0", "0.2.0", "0.3.0"] {
        build(&layout, version);
    }
    fs::create_dir(layout.builds.join(".0.4.0.partial")).expect("a leftover is created");
    link(&layout, ["0.3.0", "0.2.0"]);
    layout.link_binaries().expect("the binaries are linked");
    let working = layout.builds.join("working");
    fs::write(&working, "0.1.0").expect("a file takes the link's place");
    layout.prune().expect_err("the link can't be read");
    assert!(layout.build("0.1.0").exists(), "nothing was deleted");
    fs::remove_file(&working).expect("the file is removed");
    link_one(&layout, "working", "0.1.0");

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
    assert_eq!(
        left,
        ["0.1.0", "0.2.0", "0.3.0", "current", "previous", "working"]
    );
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
        .run(Job::Rollback, None)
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
/// `Type=simple` unit. The service's process is 1, whose binary each build
/// that starts links as `proc/1/exe`, unless a script `show` says otherwise.
const SYSTEMCTL: &str = r#"cd "$(dirname "$0")" || exit 1
[ "$1" = show ] || echo "systemctl $*" >>calls.log
case "$*" in
daemon-reload | "disable --now piqueld-update.path") ;;
"stop piqueld") rm -f run/piqueld.sock ;;
"show --property=MainPID --value piqueld")
    if [ -e show ]; then . ./show; else echo 1; fi
    ;;
"show --property=SupplementaryGroups --value piqueld") echo root ;;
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
        for directory in ["units", "data", "run", "proc/1"] {
            fs::create_dir_all(root.path().join(directory)).expect("the directory is created");
        }
        fs::write(root.path().join("calls.log"), "").expect("the log is created");
        Self::write_script(&layout.systemctl, SYSTEMCTL);
        let owner =
            fs::metadata(root.path().join("data")).expect("the data directory has an owner");
        Self::write_script(&layout.setpriv, &Self::setpriv(owner.uid(), owner.gid()));
        for version in ["0.1.0", "0.2.0"] {
            Self::write_build(root.path(), &layout.build(version), version, ":", "exit 1");
        }
        link(&layout, ["0.2.0", "0.1.0"]);
        symlink(
            layout.build("0.2.0").join("piqueld"),
            root.path().join("proc/1/exe"),
        )
        .expect("the daemon's process is listed");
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
        let package = root.join("package/package");
        layout
            .link("previous", Some(&package))
            .expect("previous is linked");
        host
    }

    /// Makes the daemon that answers, and the updater, the binary `piqueld`.
    fn runs(&mut self, piqueld: PathBuf) {
        let process = self.root.path().join("proc/1/exe");
        fs::remove_file(&process).expect("the process ends");
        symlink(&piqueld, process).expect("the process is listed");
        self.updater.layout.binary = Some(piqueld);
    }

    /// The script of a `setpriv` that runs the command as the current user,
    /// and fails unless the arguments name the user `uid`, the group `gid`, and
    /// the IDs of the user's groups and of the one the service's unit grants.
    fn setpriv(uid: u32, gid: u32) -> String {
        format!(
            r#"cd "$(dirname "$0")" || exit 1
[ "$1 $2 $3 $4" = "--reuid={uid} --regid={gid} --groups=$(id --groups {uid} | tr ' ' ,),0 --" ] || exit 1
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
    /// prints the schema versions [`Self::schemas`] writes; without its own,
    /// it exits with 2, as for an unknown command. It fails for any other
    /// arguments.
    fn write_build(root: &Path, directory: &Path, version: &str, start: &str, restore: &str) {
        fs::create_dir_all(directory).expect("the build is created");
        let root = root.display();
        Self::write_script(
            &directory.join("piqueld"),
            &format!(
                r#"binary=$(readlink -f "$0")
cd "{root}" || exit 1
case "$#: $*" in
"1: --version") echo "piqueld {version}" ;;
"1: schema-version") cat "${{binary%/*}}/schema" || exit 2 ;;
"4: --config {root}/piqueld.toml schema-version --database") cat data/schema ;;
"3: check-config --config {root}/piqueld.toml")
    echo "{version} checks its configuration" >>calls.log
    ;;
"2: --config piqueld.toml")
    echo "{version} starts" >>calls.log
    ln -sf "$binary" proc/1/exe
    {start}
    ;;
"4: --config {root}/piqueld.toml restore-compatible --backup="*)
    [ "$PIQUELD_REPLACE_DAMAGED" = true ] && over=" over any damage"
    echo "{version} restores ${{4#--backup=}}$over" >>calls.log
    {restore}
    ;;
*) exit 1 ;;
esac"#
            ),
        );
        Self::write_script(&directory.join("piquelctl"), "");
        fs::write(directory.join("piqueld.service"), version).expect("the unit is written");
    }

    /// Makes piqueld 0.2.0 read databases up to the schema `running`, piqueld
    /// 0.1.0 up to `previous`, and the database's schema `database`, or
    /// unreadable for `None`.
    fn schemas(&self, running: u64, previous: u64, database: Option<u64>) {
        let layout = &self.updater.layout;
        for (path, schema) in [
            (layout.build("0.2.0"), Some(running)),
            (layout.build("0.1.0"), Some(previous)),
            (self.root.path().join("data"), database),
        ] {
            if let Some(schema) = schema {
                fs::write(path.join("schema"), schema.to_string()).expect("the schema is written");
            }
        }
    }

    /// Writes the pre-migration backup `name`, which piqueld `taken_by` took.
    /// Panics unless `name` is `pre-<schema>-<time in Unix milliseconds>`.
    fn write_backup(&self, name: &str, taken_by: &str) {
        let backup = self.root.path().join("data/backups").join(name);
        fs::create_dir_all(&backup).expect("the backup is created");
        let (schema, created) = name
            .strip_prefix("pre-")
            .and_then(|name| name.split_once('-'))
            .expect("the name is a pre-migration backup's");
        let created_at_ms = created.parse().expect("the name holds when it was taken");
        let manifest = Manifest {
            format: 1,
            schema_version: schema.parse().expect("the name holds the schema"),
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
            .run(
                Job::Update {
                    version: Some(version),
                    from: Some(self.root.path()),
                },
                None,
            )
            .await
    }

    /// Rolls back to the previous build.
    async fn rollback(&self) -> Result<()> {
        self.updater.run(Job::Rollback, None).await
    }

    /// Restores the pre-migration backup `backup`.
    async fn restore(&self, backup: &str) -> Result<()> {
        let job = Job::Restore {
            backup,
            build: None,
        };
        self.updater.run(job, None).await
    }

    /// Checks that a rollback fails with an error that contains `says`, and
    /// changes nothing.
    async fn refuses(&self, says: &str) {
        let error = self.rollback().await.expect_err("it is refused");
        assert!(format!("{error:#}").contains(says), "{error:#}");
        assert_eq!(self.links(), links("0.2.0", "0.1.0"));
        assert!(self.calls().is_empty(), "{:?}", self.calls());
    }

    /// Stops the daemon, as if it crashed.
    fn stop(&self) {
        fs::remove_file(self.root.path().join("run/piqueld.sock")).expect("the daemon stops");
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
            "Once you fix the cause, run sudo piqueld update restore {MIGRATION_BACKUP}"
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
            .restore_target(MIGRATION_BACKUP, None)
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

    host.refuses("piqueld update restore pre-1-1").await;
}

#[tokio::test]
async fn a_rollback_is_decided_by_the_database_schema() {
    for (running, previous, database, backups, restores) in [
        (2, 1, Some(2), vec![("pre-1-1", "0.1.5")], Some("pre-1-1")),
        (
            3,
            1,
            Some(3),
            vec![("pre-1-1", "0.1.5"), ("pre-2-2", "0.2.0")],
            Some("pre-1-1"),
        ),
        (3, 1, Some(3), vec![("pre-2-2", "0.2.0")], None),
        (2, 1, None, vec![("pre-1-1", "0.2.0")], Some("pre-1-1")),
    ] {
        let host = Host::new();
        host.schemas(running, previous, database);
        for (name, taken_by) in &backups {
            host.write_backup(name, taken_by);
        }
        fs::create_dir(host.root.path().join("data/backups/pre-1-9"))
            .expect("a backup without a manifest is created");

        let error = host.rollback().await.expect_err("the rollback is refused");

        let message = format!("{error:#}");
        let named = restores.filter(|_| database.is_some());
        assert_eq!(
            message.contains("update restore"),
            named.is_some(),
            "{message}"
        );
        assert!(message.contains(named.unwrap_or_default()), "{message}");
        assert_eq!(host.links(), links("0.2.0", "0.1.0"));
        assert!(host.calls().is_empty(), "{:?}", host.calls());
        for (name, _) in &backups {
            let starts = host.updater.restore_target(name, None);
            let expected = if restores == Some(name) {
                "0.1.0"
            } else {
                "0.2.0"
            };
            assert_eq!(starts.expect("the backup is listed"), expected, "{name}");
        }
    }
}

#[tokio::test]
async fn a_rollback_keeps_a_database_the_previous_build_reads() {
    for database in [1, 2] {
        let host = Host::new();
        host.schemas(2, 2, Some(database));
        host.write_backup("pre-1-1", "0.2.0");

        host.rollback().await.expect("the rollback succeeds");

        assert_eq!(host.links(), links("0.1.0", "0.2.0"));
        assert_eq!(host.answering().await, "0.1.0");
    }
}

#[tokio::test]
async fn a_rollback_goes_ahead_only_when_no_build_can_update_the_database() {
    let host = Host::new();
    let root = host.root.path();
    let layout = &host.updater.layout;
    let locked = r#"grep FLOCK /proc/locks | grep -q ":$(stat -c %i data) ""#;
    let reload = "daemon-reload | ";
    Host::write_script(
        &layout.systemctl,
        &SYSTEMCTL.replace(reload, &format!("daemon-reload) {locked} || exit 1 ;;\n")),
    );
    let start = format!("! {locked}");
    let previous = layout.build("0.1.0");
    Host::write_build(root, &previous, "0.1.0", &start, "exit 1");
    host.schemas(2, 1, Some(1));
    host.write_backup("pre-1-1", "0.2.0");

    let daemon = DirectoryLock::acquire(&root.join("data")).expect("the daemon runs");
    host.refuses("hasn't finished updating the database").await;
    drop(daemon);
    host.rollback().await.expect("the rollback succeeds");

    assert_eq!(host.links(), links("0.1.0", "0.2.0"));
}

#[tokio::test]
async fn a_restore_starts_the_named_build_and_never_guesses() {
    for (build, starts) in [
        (None, Err("--current: ask piqueld 0.1.0 which database")),
        (Some("0.3.0"), Err("piqueld 0.3.0 neither runs nor")),
        (Some("0.2.0"), Ok(links("0.2.0", "0.1.0"))),
        (Some("0.1.0"), Ok(links("0.1.0", "0.2.0"))),
    ] {
        let host = Host::new();
        let layout = &host.updater.layout;
        layout.link_binaries().expect("the binaries are linked");
        Host::write_build(host.root.path(), &layout.build("0.2.0"), "0.2.0", ":", ":");
        host.schemas(2, 1, Some(2));
        host.write_backup("pre-1-1", "0.1.5");
        fs::write(layout.build("0.1.0").join("schema"), "broken")
            .expect("the previous build breaks");
        let action = RequestedAction::Restore {
            backup: "pre-1-1".into(),
            build: build.map(str::to_owned),
        };

        let restored = host
            .updater
            .requested(UpdateRequest {
                action,
                started_at_ms: None,
            })
            .await;

        match (restored, starts) {
            (Ok(()), Ok(starts)) => assert_eq!(host.links(), starts),
            (Err(error), Err(says)) => {
                assert!(format!("{error:#}").contains(says), "{error:#}");
                assert!(host.calls().is_empty(), "{:?}", host.calls());
            }
            (restored, _) => panic!("{build:?}: {restored:?}"),
        }
    }
}

#[tokio::test]
async fn a_requested_run_keeps_when_it_was_requested() {
    let host = Host::new();
    let requested_at_ms = piqueld_store::now_ms() + 60_000;
    for (action, state) in [
        (
            RequestedAction::Update {
                version: "0.1.0".into(),
            },
            UpdateRunState::Failed,
        ),
        (RequestedAction::Rollback, UpdateRunState::Succeeded),
    ] {
        let request = UpdateRequest {
            action,
            started_at_ms: Some(requested_at_ms),
        };

        let succeeded = host.updater.requested(request).await.is_ok();

        let recorded = host.recorded();
        assert_eq!(recorded.started_at_ms, requested_at_ms);
        assert_eq!(recorded.state, state);
        assert_eq!(succeeded, state == UpdateRunState::Succeeded);
    }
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

/// Wherever a switch stops, or its way back, a link names the last build that
/// worked, and no other build is taken for it.
#[test]
fn a_link_names_the_last_build_that_worked_at_every_step() {
    for (working, current, previous, target) in [
        ("0.2.0", "0.2.0", "0.1.0", "0.3.0"),
        ("0.2.0", "0.2.0", "0.1.0", "0.1.0"),
        ("0.2.0", "0.3.0", "0.2.0", "0.4.0"),
        ("0.2.0", "0.3.0", "0.2.0", "0.2.0"),
        ("0.2.0", "0.2.0", "0.2.0", "0.1.0"),
    ] {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let layout = layout(temp.path());
        link(&layout, [current, previous]);
        let named = || ["current", "previous"].map(|link| layout.linked(link));
        let check = |step: &str| {
            let left = named();
            assert!(
                left.contains(&Some(working.to_owned())),
                "{current}, {previous} to {target}, {step}: {left:?}"
            );
        };
        {
            let _blocked = ReadOnly::block(&layout.builds, "previous");
            if working != target && working != previous {
                layout
                    .leave(Path::new(working), target)
                    .map(|_| ())
                    .expect_err("previous can't be written");
                assert_eq!(named(), links(current, previous));
            }
        }

        let before = layout
            .leave(Path::new(working), target)
            .expect("previous changes");
        check("previous changed");
        {
            let _blocked = ReadOnly::block(&layout.builds, "current");
            layout
                .link_current(target)
                .expect_err("current can't be written");
            check("current couldn't change");
        }
        layout.link_current(target).expect("current changes");
        check("current changed");
        if current != target {
            let _blocked = ReadOnly::block(&layout.builds, "current");
            layout.go_back(&before).expect_err("current can't go back");
            check("current couldn't go back");
        }
        {
            let _blocked = ReadOnly::block(&layout.builds, "previous");
            layout.go_back(&before).expect("current goes back");
            check("only current went back");
        }
        layout.go_back(&before).expect("both go back");
        assert_eq!(named(), links(current, previous));
    }
}

/// The build that worked last doesn't answer when the switch starts, so no
/// process says which it is.
#[tokio::test(start_paused = true)]
async fn a_rollback_returns_to_a_build_that_was_down_before_the_switch() {
    let update = UpdateAction::Update;
    let rollback = UpdateAction::Rollback;
    for (action, start, interrupted) in [
        (update, "exit 1", true),
        (rollback, "exit 1", true),
        (update, ":", false),
    ] {
        let host = Host::new();
        let layout = &host.updater.layout;
        link_one(layout, "working", "0.2.0");
        host.publish("0.3.0", start, "exit 1");
        Host::write_build(
            host.root.path(),
            &layout.build("0.1.0"),
            "0.1.0",
            start,
            "exit 1",
        );
        host.stop();
        let switch = async {
            match action {
                UpdateAction::Rollback => host.rollback().await,
                _ => host.update("0.3.0").await,
            }
        };
        let finished = tokio::time::timeout(START_TIMEOUT / 2, switch).await;
        assert_eq!(finished.is_err(), interrupted, "{action:?}: {finished:?}");

        host.rollback().await.expect("the rollback succeeds");

        assert_eq!(host.answering().await, "0.2.0", "{action:?}");
        assert_eq!(layout.linked("current").as_deref(), Some("0.2.0"));
        assert_eq!(layout.linked("working").as_deref(), Some("0.2.0"));
    }
}

#[tokio::test(start_paused = true)]
async fn an_update_after_an_interrupted_one_keeps_the_build_that_ran() {
    let host = Host::new();
    for version in ["0.3.0", "0.3.1"] {
        host.publish(version, "exit 1", "exit 1");
        tokio::time::timeout(START_TIMEOUT / 2, host.update(version))
            .await
            .expect_err("the updater stops while the build starts");
        assert_eq!(host.links(), links(version, "0.2.0"));
    }
    host.publish("0.4.0", ":", "exit 1");

    host.update("0.4.0").await.expect("the update succeeds");

    assert_eq!(host.links(), links("0.4.0", "0.2.0"));
    assert!(!host.updater.layout.build("0.3.1").exists());
    host.rollback().await.expect("the rollback succeeds");
    assert_eq!(host.answering().await, "0.2.0");
}

#[tokio::test]
async fn an_update_keeps_every_build_until_one_is_known_to_work() {
    let host = Host::new();
    host.publish("0.3.0", ":", "exit 1");
    host.stop();

    host.update("0.3.0").await.expect("the update succeeds");

    assert_eq!(host.links(), links("0.3.0", "0.2.0"));
    assert!(host.updater.layout.build("0.1.0").exists());
    host.publish("0.4.0", ":", "exit 1");
    host.update("0.4.0").await.expect("the update succeeds");
    assert!(!host.updater.layout.build("0.1.0").exists());

    let staged = host.updater.layout.builds.join(".working.new");
    let block = "mkdir -p lib/.working.new/file; chmod 555 lib/.working.new";
    host.publish("0.5.0", block, "exit 1");
    let updated = host.update("0.5.0").await;
    drop(ReadOnly(staged));
    updated.expect("piqueld 0.5.0 runs");
    host.stop();
    host.publish("0.6.0", ":", "exit 1");
    host.update("0.6.0").await.expect("the update succeeds");
    assert_eq!(host.links(), links("0.6.0", "0.5.0"));
    assert!(host.updater.layout.build("0.4.0").exists());
}

/// A daemon that answers counts as the new build only if the service's
/// process is known to be that build, before and after it answers.
#[tokio::test(start_paused = true)]
async fn a_build_whose_process_cannot_be_identified_is_rolled_back() {
    for start in [
        "echo echo 0 >show",
        "echo 'echo 1; exit 1' >show",
        "echo 'echo >>shown; pid=$(wc -l <shown); mkdir proc/$pid; cp -P proc/1/exe proc/$pid; echo $pid' >show; echo >shown",
        r#"ln -sf "$binary (deleted)" proc/1/exe"#,
    ] {
        let host = Host::new();
        let layout = &host.updater.layout;
        let old = layout.build("0.2.0");
        Host::write_build(host.root.path(), &old, "0.2.0", "rm -f show", "exit 1");
        host.publish("0.3.0", start, "exit 1");

        let error = host.update("0.3.0").await.expect_err(start);

        assert!(
            error.to_string().contains("so piqueld 0.2.0 runs again"),
            "{start}: {error:#}"
        );
        assert_eq!(host.links(), links("0.2.0", "0.1.0"), "{start}");
        assert_eq!(layout.linked("working").as_deref(), Some("0.2.0"));
    }
}

/// `install.sh`'s links after it installs 0.4.0 over 0.3.0, which only counts
/// as the previous build if no other one is known to have worked.
#[test]
fn the_install_script_keeps_the_build_that_worked() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../site/install.sh");
    let script = fs::read_to_string(script).expect("the script reads");
    let functions = script
        .strip_suffix("main \"$@\"\n")
        .expect("the script ends by running main");
    for (working, before, after) in [
        (Some("0.2.0"), "0.2.0", Some("0.2.0")),
        (Some("0.1.0"), "0.2.0", Some("0.3.0")),
        (None, "0.2.0", Some("0.3.0")),
        (Some("0.4.0"), "0.4.0", None),
    ] {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let layout = layout(temp.path());
        for version in ["0.2.0", "0.3.0", "0.4.0"] {
            build(&layout, version);
            Host::write_script(&layout.build(version).join("piqueld"), "");
        }
        link(&layout, ["0.3.0", before]);
        layout
            .link("working", working.map(Path::new))
            .expect("the build is linked");

        run(Command::new("sh")
            .arg("-c")
            .arg(format!(
                "{functions}\nas_root() {{ \"$@\"; }}; version=0.4.0; builds=$1; link_build 0.3.0"
            ))
            .arg("install.sh")
            .arg(&layout.builds))
        .expect("the script links the build");

        assert_eq!(layout.linked("current").as_deref(), Some("0.4.0"));
        assert_eq!(layout.linked("previous").as_deref(), after);
        assert_eq!(layout.linked("working"), None, "{working:?}");
    }
}

#[tokio::test]
async fn a_switch_that_cannot_record_the_build_that_works_changes_nothing() {
    for blocked in ["working", "previous"] {
        let host = Host::new();
        let _blocked = ReadOnly::block(&host.updater.layout.builds, blocked);

        host.rollback().await.expect_err("the link can't change");

        assert_eq!(host.links(), links("0.2.0", "0.1.0"), "{blocked}");
        assert_eq!(host.calls(), ["0.1.0 checks its configuration"]);
        assert_eq!(host.answering().await, "0.2.0");
    }
}

#[tokio::test]
async fn an_update_succeeds_when_an_old_build_cannot_be_deleted() {
    let host = Host::new();
    host.publish("0.3.0", ":", "exit 1");
    let old = host.updater.layout.build("0.1.0");
    let _read_only = ReadOnly::new(old.clone());

    host.update("0.3.0").await.expect("piqueld 0.3.0 runs");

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

/// Masked units stay masked, whether the build ships the updater's units or
/// not, and the others are installed or removed.
#[tokio::test]
async fn an_update_leaves_a_masked_unit_masked() {
    let updater = ["piqueld-update.path", "piqueld-update.service"];
    for (masked, ships_updater) in [
        (&["piqueld.service"][..], false),
        (&updater[..1], true),
        (&updater[1..], false),
        (&updater[1..], true),
        (&updater[..], false),
    ] {
        let host = Host::new();
        let units = host.root.path().join("units");
        for unit in UNITS {
            fs::write(units.join(unit), "0.2.0").expect("the unit is installed");
        }
        for unit in masked {
            fs::remove_file(units.join(unit)).expect("the unit is removed");
            symlink("/dev/null", units.join(unit)).expect("the unit is masked");
        }
        if ships_updater {
            fs::create_dir(host.root.path().join("files")).expect("the release is created");
            for unit in updater {
                fs::write(host.root.path().join("files").join(unit), "0.3.0")
                    .expect("the unit is written");
            }
        }
        host.publish("0.3.0", ":", "exit 1");

        host.update("0.3.0").await.expect("the update succeeds");

        for unit in UNITS {
            let installed = units.join(unit);
            if masked.contains(&unit) {
                let target = fs::read_link(&installed).expect("the unit is a link");
                assert_eq!(target, Path::new("/dev/null"), "{unit} of {masked:?}");
            } else {
                let kept = ships_updater || !updater.contains(&unit);
                assert_eq!(installed.exists(), kept, "{unit}, {masked:?} masked");
            }
        }
    }
}

#[tokio::test]
async fn an_update_that_cannot_write_a_file_leaves_the_old_build_running() {
    for (directory, file) in [("units", "piqueld.service"), ("bin", "piquelctl")] {
        let host = Host::new();
        host.publish("0.3.0", ":", "exit 1");
        let _blocked = ReadOnly::block(&host.root.path().join(directory), file);

        host.update("0.3.0")
            .await
            .expect_err("the file can't be written");

        let unit = host.root.path().join("units/piqueld.service");
        let unit = fs::read_to_string(unit).expect("the unit reads");
        assert_eq!(unit, "0.2.0", "{file}");
        assert_eq!(host.answering().await, "0.2.0", "{file}");
        assert_eq!(host.links(), links("0.2.0", "0.1.0"), "{file}");
    }
}

#[tokio::test]
async fn a_restore_that_cannot_change_a_link_leaves_the_old_build_running() {
    for (directory, link, says) in [
        ("lib", "current", "piqueld 0.2.0 runs again"),
        ("bin", "piquelctl", "piquelctl.new"),
    ] {
        let host = Host::new();
        let layout = &host.updater.layout;
        host.write_backup(MIGRATION_BACKUP, "0.2.0");
        Host::write_build(host.root.path(), &layout.build("0.2.0"), "0.2.0", ":", ":");
        let _blocked = ReadOnly::block(&host.root.path().join(directory), link);

        let error = host
            .restore(MIGRATION_BACKUP)
            .await
            .expect_err("the link can't change");

        assert!(error.to_string().contains(says), "{error:#}");
        assert_eq!(host.links(), links("0.2.0", "0.1.0"), "{link}");
        assert_eq!(host.answering().await, "0.2.0", "{link}");
    }
}

#[tokio::test]
async fn a_restore_for_the_build_that_runs_only_restarts_it() {
    let host = Host::new();
    let layout = &host.updater.layout;
    layout.link_binaries().expect("the binaries are linked");
    host.write_backup("pre-1-1", "0.1.0");
    Host::write_build(host.root.path(), &layout.build("0.2.0"), "0.2.0", ":", ":");
    let units = host.root.path().join("units");
    fs::write(units.join("piqueld.service"), "0.1.0").expect("another unit is installed");
    let _unit = ReadOnly::block(&units, "piqueld.service");
    let _working = ReadOnly::block(&layout.builds, "working");

    host.restore("pre-1-1").await.expect("the restore succeeds");

    assert!(
        host.calls()
            .contains(&"0.2.0 restores pre-1-1 over any damage".to_owned()),
        "{:?}",
        host.calls()
    );
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
    assert_eq!(host.answering().await, "0.2.0");
}

#[tokio::test]
async fn a_restore_that_cannot_return_to_the_package_says_what_runs() {
    for (launched, says) in [
        (LAUNCHER, "piqueld 0.2.0 runs again"),
        (
            "exec package/piqueld \"$@\"",
            "piqueld 0.2.0 didn't start again: the NixOS module's package runs instead, ",
        ),
    ] {
        let host = Host::managed();
        let root = host.root.path();
        let builds = &host.updater.layout.builds;
        host.write_backup(MIGRATION_BACKUP, "0.2.0");
        Host::write_script(&root.join("bin/piqueld"), launched);
        Host::write_build(root, &builds.join("0.2.0"), "0.2.0", ":", "chmod 555 lib");

        let restored = host.restore(MIGRATION_BACKUP).await;

        drop(ReadOnly(builds.clone()));
        let error = restored.expect_err("current can't be removed");
        assert!(error.to_string().contains(says), "{error:#}");
    }
}

/// The launcher starts another package than the updater checked, as when the
/// system is rebuilt meanwhile.
#[tokio::test]
async fn a_package_other_than_the_one_that_ran_is_not_kept() {
    for restores in [false, true] {
        let host = Host::managed();
        let root = host.root.path();
        let next = root.join("next");
        Host::write_build(root, &next, "0.1.0", ":", "exit 1");
        Host::write_script(
            &root.join("bin/piqueld"),
            &LAUNCHER.replace("exec package/", "exec next/"),
        );
        let old = host.updater.layout.build("0.2.0");
        Host::write_build(root, &old, "0.2.0", ":", ":");

        let switched = if restores {
            host.write_backup(MIGRATION_BACKUP, "0.2.0");
            host.restore(MIGRATION_BACKUP).await
        } else {
            host.rollback().await
        };

        let error = switched.expect_err("another package starts");
        let working = host.updater.layout.target("working");
        assert_eq!(
            working.expect("the link reads").as_deref(),
            Some(Path::new("0.2.0"))
        );
        if restores {
            let why = format!("runs instead, {}", next.join("piqueld").display());
            assert!(format!("{error:#}").contains(&why), "{error:#}");
        } else {
            assert_eq!(host.links(), links("0.2.0", "package"));
            assert_eq!(host.answering().await, "0.2.0");
        }
    }
}

/// The package that ran is told from another of the same version, even when the
/// updater already starts from the other.
#[tokio::test]
async fn a_rollback_returns_only_to_the_package_that_ran() {
    let mut host = Host::managed();
    let root = host.root.path().to_owned();
    let [ran, next] = ["package/piqueld", "next/piqueld"].map(|binary| root.join(binary));
    Host::write_build(&root, &root.join("next"), "0.1.0", ":", "exit 1");
    host.publish("0.3.0", ":", ":");
    link_one(&host.updater.layout, "previous", "0.2.0");
    host.updater
        .layout
        .link("current", None)
        .expect("the package is current");
    host.runs(ran.clone());
    host.updater.layout.package = Some(next.clone());
    host.update("0.3.0").await.expect("the update succeeds");
    host.runs(host.updater.layout.build("0.3.0").join("piqueld"));
    host.write_backup(MIGRATION_BACKUP, "0.3.0");

    host.restore(MIGRATION_BACKUP)
        .await
        .expect("the build that runs starts on the backup");
    fs::remove_dir_all(root.join("data/backups")).expect("the backup is deleted");
    let calls = host.calls();
    let error = host.rollback().await.expect_err("another package ran");

    let why = format!("from {} to {}", ran.display(), next.display());
    assert!(format!("{error:#}").contains(&why), "{error:#}");
    assert_eq!(host.links(), links("0.3.0", "package"));
    assert_eq!(host.calls(), calls);

    host.updater.layout.package = Some(ran);
    host.rollback().await.expect("the package that ran is back");
    assert_eq!(host.answering().await, "0.1.0");
}

#[tokio::test]
async fn a_package_that_did_not_answer_is_no_build_to_go_back_to() {
    let mut host = Host::managed();
    host.publish("0.3.0", ":", "exit 1");
    host.runs(host.root.path().join("package/piqueld"));
    host.stop();
    host.update("0.3.0").await.expect("the build starts");
    host.runs(host.updater.layout.build("0.3.0").join("piqueld"));

    let error = host.rollback().await.expect_err("the package may not run");

    assert!(
        error
            .to_string()
            .contains("piqueld can't tell which of the NixOS module's packages ran"),
        "{error:#}"
    );
    assert_eq!(host.links(), links("0.3.0", "package"));
    assert_eq!(host.answering().await, "0.3.0");
}
