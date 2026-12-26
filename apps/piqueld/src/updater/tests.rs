use super::*;
use crate::backup::Manifest;
use std::os::unix::fs::{PermissionsExt, symlink};

/// A layout in a temporary directory.
fn layout(root: &Path) -> Layout {
    let layout = Layout {
        builds: root.join("lib"),
        host: Some(HostFiles {
            bin: root.join("bin"),
            units: root.join("units"),
        }),
        package: None,
        systemctl: root.join("systemctl"),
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

/// A host in a temporary directory that runs piqueld 0.2.0, which replaced
/// 0.1.0.
struct Host {
    root: tempfile::TempDir,
    updater: Updater,
}

impl Host {
    /// Its `systemctl` logs each call to `systemctl.log`. Starting the
    /// service runs the current build's `piqueld`, and the daemon answers on
    /// its socket only if that succeeds.
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a temporary directory");
        let layout = layout(root.path());
        for directory in ["units", "data", "run"] {
            fs::create_dir(root.path().join(directory)).expect("the directory is created");
        }
        for version in ["0.1.0", "0.2.0"] {
            Self::write_build(&layout.build(version), version, "");
        }
        layout
            .link("previous", "0.1.0")
            .expect("previous is linked");
        layout.link("current", "0.2.0").expect("current is linked");
        Self::write_script(
            &layout.systemctl,
            r#"cd "$(dirname "$0")" || exit 1
echo "$*" >>systemctl.log
case $1 in
start | restart)
    if lib/current/piqueld; then ln -sf daemon.sock run/piqueld.sock; else rm -f run/piqueld.sock; fi
    ;;
stop) rm -f run/piqueld.sock ;;
esac"#,
        );
        let listener = tokio::net::UnixListener::bind(root.path().join("run/daemon.sock"))
            .expect("the daemon's socket binds");
        symlink("daemon.sock", root.path().join("run/piqueld.sock")).expect("the daemon runs");
        let daemon = axum::Router::new().fallback(|| async {
            axum::Json(serde_json::json!({"data": {
                "status": "running",
                "api_version": "v1",
                "daemon_version": "0.2.0",
                "instance_id": "instance-test",
            }}))
        });
        tokio::spawn(async move { axum::serve(listener, daemon).await });
        let updater = updater(layout, root.path());
        Self { root, updater }
    }

    /// Writes an executable shell script to `path`.
    fn write_script(path: &Path, script: &str) {
        fs::write(path, format!("#!/bin/sh\n{script}\n")).expect("the script is written");
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .expect("the script is executable");
    }

    /// Writes the build `version` to `directory`. Its `piqueld` accepts every
    /// configuration, fails to restore a backup, and runs `start` when the
    /// service starts it.
    fn write_build(directory: &Path, version: &str, start: &str) {
        fs::create_dir_all(directory).expect("the build is created");
        Self::write_script(
            &directory.join("piqueld"),
            &format!(
                "case $1 in\n--version) echo piqueld {version} ;;\ncheck-config) ;;\n--config) exit 1 ;;\n*) {start} ;;\nesac"
            ),
        );
        Self::write_script(&directory.join("piquelctl"), "");
        fs::write(directory.join("piqueld.service"), version).expect("the unit is written");
    }

    /// The archive that [`Self::update`] installs `version` from.
    fn archive(&self, version: &str) -> PathBuf {
        self.root
            .path()
            .join(format!("piqueld-{version}-x86_64-linux.tar.gz"))
    }

    /// Publishes the build `version`, whose `piqueld` runs `start` when the
    /// service starts it, for [`Self::update`].
    fn publish(&self, version: &str, start: &str) {
        let files = self.root.path().join("files");
        Self::write_build(&files, version, start);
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

    /// The builds `current` and `previous` name.
    fn links(&self) -> [Option<String>; 2] {
        ["current", "previous"].map(|link| self.updater.layout.linked(link))
    }

    /// The updater's latest run, from [`RUN_FILE`].
    fn recorded(&self) -> UpdateRun {
        let run = fs::read(self.root.path().join("data").join(RUN_FILE)).expect("the run reads");
        serde_json::from_slice(&run).expect("the run parses")
    }

    /// The calls to `systemctl`, one per line.
    fn systemctl_calls(&self) -> String {
        fs::read_to_string(self.root.path().join("systemctl.log")).unwrap_or_default()
    }
}

/// `current` and `previous`, as [`Host::links`] returns them.
fn links(current: &str, previous: &str) -> [Option<String>; 2] {
    [current, previous].map(|build| Some(build.to_owned()))
}

#[tokio::test]
async fn a_damaged_download_changes_nothing() {
    let host = Host::new();
    host.publish("0.3.0", "");
    fs::write(host.archive("0.3.0"), "half an archive").expect("the archive is damaged");

    let error = host.update("0.3.0").await.expect_err("the checksum fails");

    assert!(
        error.to_string().contains("doesn't match its SHA-256"),
        "{error:#}"
    );
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
    assert!(!host.updater.layout.build("0.3.0").exists());
    assert_eq!(host.systemctl_calls(), "");
    let recorded = host.recorded();
    assert_eq!(recorded.state, UpdateRunState::Failed);
    assert_eq!(recorded.message, Some(format!("{error:#}")));
}

#[tokio::test(start_paused = true)]
async fn a_build_that_does_not_start_is_rolled_back() {
    let host = Host::new();
    host.publish("0.3.0", "exit 1");

    let error = host
        .update("0.3.0")
        .await
        .expect_err("the build doesn't start");

    assert_eq!(
        error.to_string(),
        "piqueld 0.3.0 didn't start, so piqueld 0.2.0 runs again; see: journalctl -u piqueld"
    );
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
    assert!(host.updater.answers().await, "piqueld 0.2.0 answers");
    let recorded = host.recorded();
    assert_eq!(recorded.state, UpdateRunState::Failed);
    assert_eq!(recorded.message, Some(error.to_string()));
}

#[tokio::test(start_paused = true)]
async fn an_updated_database_that_cannot_be_restored_keeps_its_build() {
    let host = Host::new();
    host.publish(
        "0.3.0",
        "mkdir -p data/backups/pre-1-99999999999999; exit 1",
    );

    let error = host
        .update("0.3.0")
        .await
        .expect_err("the build doesn't start");

    assert!(
        error.to_string().contains(
            "sudo piqueld update restore pre-1-99999999999999 restores it and goes back to piqueld 0.2.0"
        ),
        "{error:#}"
    );
    assert_eq!(host.links(), links("0.3.0", "0.2.0"));
    assert!(host.updater.layout.build("0.2.0").exists());
    assert!(
        host.systemctl_calls().ends_with("stop piqueld\n"),
        "{}",
        host.systemctl_calls()
    );
}

#[tokio::test]
async fn a_rollback_across_a_database_update_is_refused() {
    let host = Host::new();
    let backup = host.root.path().join("data/backups/pre-1-1");
    fs::create_dir_all(&backup).expect("the backup is created");
    let manifest = Manifest {
        format: 1,
        schema_version: 1,
        daemon_version: "0.2.0".to_owned(),
        instance_id: "instance-test".to_owned(),
        created_at_ms: 1,
    };
    fs::write(
        backup.join("backup.json"),
        serde_json::to_vec(&manifest).expect("the manifest serializes"),
    )
    .expect("the manifest is written");

    let error = host
        .updater
        .run(UpdateAction::Rollback, None, None)
        .await
        .expect_err("piqueld 0.1.0 can't read the database");

    assert!(
        error.to_string().contains("piqueld update restore pre-1-1"),
        "{error:#}"
    );
    assert_eq!(host.links(), links("0.2.0", "0.1.0"));
    assert_eq!(host.systemctl_calls(), "");
}

#[tokio::test]
async fn an_interrupted_download_is_replaced_by_the_next_update() {
    let host = Host::new();
    let layout = &host.updater.layout;
    let partial = layout.builds.join(".0.3.0.partial");
    fs::create_dir_all(partial.join("files")).expect("the partial download is created");
    build(layout, "0.3.0");
    host.publish("0.3.0", "");

    host.update("0.3.0").await.expect("the update succeeds");

    assert_eq!(host.links(), links("0.3.0", "0.2.0"));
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
        .updater
        .run(UpdateAction::Rollback, None, None)
        .await
        .expect_err("the first updater still runs");

    assert_eq!(error.to_string(), "another piqueld update is running");
    assert_eq!(
        fs::read_to_string(&status).expect("the status reads"),
        "the first run"
    );
}
