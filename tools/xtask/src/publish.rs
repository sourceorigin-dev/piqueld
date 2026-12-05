//! `cargo xtask publish`: publishes the workspace's crates to crates.io, with
//! the prebuilt dashboard the published daemon embeds, which `cargo xtask
//! release` also does. See docs/dev/releasing.md.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{ExitCode, ExitStatus, Stdio};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::Workspace;
use crate::process::exit_code;

impl Workspace {
    /// Runs [`Workspace::cargo_publish`] for `cargo xtask publish`.
    pub(crate) fn publish(&self, args: &[String]) -> Result<ExitCode> {
        self.cargo_publish(args).map(exit_code)
    }
}

impl Workspace {
    /// Ships the dashboard in the daemon crate, then runs
    /// `cargo publish --workspace` with `args`, such as `--dry-run`. Cargo
    /// publishes the crates in dependency order and skips the unpublished ones.
    ///
    /// Cargo counts the shipped dashboard, which is gitignored but packaged, as an
    /// uncommitted change, so this checks that the working tree is clean itself,
    /// unless `args` has `--allow-dirty`, and always passes `--allow-dirty`.
    pub(crate) fn cargo_publish(&self, args: &[String]) -> Result<ExitStatus> {
        #[cfg_attr(
            dylint_lib = "standard_lints",
            expect(
                string_literal_logic,
                reason = "a command-line argument is free text, passed through to `cargo publish`; `--allow-dirty` also skips the clean-tree check"
            )
        )]
        let allow_dirty = args.iter().any(|arg| arg == "--allow-dirty");
        if !allow_dirty {
            let changes = Workspace::git(
                self.root(),
                &["status", "--porcelain", "--untracked-files=all"],
            )?;
            ensure!(
                changes.is_empty(),
                "the working tree has uncommitted changes; commit them, or pass --allow-dirty:\n{changes}"
            );
        }
        let _dashboard = ShippedDashboard::build(self)?;
        self.cargo()
            .args(["publish", "--locked", "--workspace"])
            .args((!allow_dirty).then_some("--allow-dirty"))
            .args(args)
            .status()
            .context("run cargo publish")
    }
}

/// The dashboard bundle in `apps/piqueld/dashboard`, which the daemon's build
/// script embeds when a packaged crate builds without `embedded-ui`. It is
/// removed when dropped.
struct ShippedDashboard(PathBuf);

impl ShippedDashboard {
    /// Builds the bundle with the daemon's build script and copies it from the
    /// script's `OUT_DIR/dashboard-dist`.
    fn build(workspace: &Workspace) -> Result<Self> {
        let daemon = workspace.root().join("apps/piqueld");
        let package_id = workspace.daemon_package_id()?;
        let mut cargo = workspace
            .cargo()
            .args(["check", "--locked", "--package", "piqueld"])
            .args(["--features", "embedded-ui"])
            .args(["--message-format", "json-render-diagnostics"])
            .stdout(Stdio::piped())
            .spawn()
            .context("run cargo check")?;
        let stdout = cargo.stdout.take().context("stdout is not piped")?;
        let mut out_dir = None;
        for line in BufReader::new(stdout).lines() {
            let message: Message = serde_json::from_str(&line.context("read cargo's output")?)
                .context("parse cargo's output")?;
            if message.reason == Reason::BuildScriptExecuted && message.package_id == package_id {
                out_dir = message.out_dir;
            }
        }
        let status = cargo.wait().context("wait for cargo check")?;
        ensure!(status.success(), "building the dashboard failed ({status})");
        let dist = out_dir
            .context("cargo didn't run the daemon's build script")?
            .join("dashboard-dist");

        let shipped = Self(daemon.join("dashboard"));
        if shipped.0.exists() {
            fs::remove_dir_all(&shipped.0)
                .with_context(|| format!("remove {}", shipped.0.display()))?;
        }
        copy_dir(&dist, &shipped.0)?;
        println!("shipping the dashboard in {}", shipped.0.display());
        Ok(shipped)
    }
}

impl Drop for ShippedDashboard {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("warning: couldn't remove {}: {error}", self.0.display());
        }
    }
}

/// What a Cargo JSON message reports, its `reason`.
#[derive(Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum Reason {
    /// A compiler diagnostic.
    CompilerMessage,
    /// A compiled target's files.
    CompilerArtifact,
    /// A build script ran.
    BuildScriptExecuted,
    /// The build finished.
    BuildFinished,
    /// A reason a later Cargo added.
    #[serde(other)]
    Unknown,
}

/// The fields of Cargo's JSON messages this reads.
#[derive(Deserialize)]
struct Message {
    /// What the message reports.
    reason: Reason,
    /// The package the message is about.
    #[serde(default)]
    package_id: String,
    /// Where the build script wrote its output, in a `build-script-executed` message.
    out_dir: Option<PathBuf>,
}

/// Copies the directory `from`, recursively, to `to`.
fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).with_context(|| format!("create {}", to.display()))?;
    for entry in fs::read_dir(from).with_context(|| format!("read {}", from.display()))? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)
                .with_context(|| format!("copy {}", entry.path().display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::Release;
    use crate::Workspace;

    #[test]
    fn a_milestone_is_named_after_the_minor_version() {
        let workspace = Workspace {
            root: PathBuf::from("/w"),
        };
        let cases = [
            ("0.2.0", Some("v0.2")),
            ("1.10.3", Some("v1.10")),
            ("0.2.0-rc.1", Some("v0.2")),
            ("1.2", Some("v1.2")),
            ("1", None),
            ("", None),
        ];
        for (version, milestone) in cases {
            let release = Release {
                workspace: &workspace,
                version: version.to_owned(),
                dry_run: true,
            };
            assert_eq!(
                release.milestone_title().ok().as_deref(),
                milestone,
                "{version:?}"
            );
        }
    }
}
