//! Development tasks for the piqueld workspace, run with `cargo xtask`: this
//! worktree's development instance (`just dev`, see docs/dev/development.md), the
//! isolated Docker integration tests, the Playwright browser suite, the
//! crates' dependency boundaries, the stable strings written as literals,
//! CI's quick checks for what changed, the engineering standard's rules, test
//! coverage, the release binaries, and releases.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "xtask is a command-line tool that reports on stdout and stderr"
)]

mod boundary;
mod check_changed;
mod coverage;
mod dev;
mod dist;
mod docker;
mod docker_test;
mod literals;
mod metadata;
mod playwright;
mod process;
mod publish;
mod release;
#[cfg(test)]
mod site;
mod standard;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use serde::de::DeserializeOwned;

/// The command line: one task.
#[derive(Parser)]
#[command(about = "Development tasks for the piqueld workspace")]
struct Cli {
    /// The task to run.
    #[command(subcommand)]
    task: Task,
}

/// The tasks `cargo xtask` runs.
#[derive(Subcommand)]
enum Task {
    /// Manage this worktree's isolated development instance; runs it in the
    /// foreground without a command.
    Dev {
        /// What to do with the instance.
        #[command(subcommand)]
        command: Option<dev::Command>,
    },
    /// Run the Docker integration tests against a throwaway Docker-in-Docker
    /// engine.
    DockerTest {
        /// Run only this suite; every suite, one after the other, without it.
        #[arg(value_enum)]
        suite: Option<docker_test::Suite>,
        /// Run only a shard of each suite's tests: nextest's `--partition`,
        /// such as `count:1/2`.
        #[arg(long)]
        partition: Option<String>,
        /// The image store the engine keeps images in.
        #[arg(long, value_enum, default_value_t)]
        store: docker_test::Store,
    },
    /// Run the Playwright browser suite with Chromium in its pinned container.
    #[command(disable_help_flag = true)]
    Playwright {
        /// Arguments for `playwright test`.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Check the crates' dependency boundaries: `piqueld-core` depends on no
    /// server, Docker, or browser framework, and the daemon's crates don't
    /// depend on the ones they build alongside.
    Boundary,
    /// Check that code outside tests names each API error code, diagnostic
    /// code, event kind, stream message and device login status by its
    /// `piqueld-core` variant, never as a string literal, nor quoted in SQL.
    Literals,
    /// Run CI's quick checks for only what changed since the merge base with
    /// `base`, counting uncommitted and untracked files, and name the slow
    /// ones the change needs.
    CheckChanged {
        /// The branch the change merges into.
        #[arg(default_value = "origin/main")]
        base: String,
    },
    /// Check the engineering standard's rules, or run one of its commands.
    Standard(standard::Standard),
    /// Measure which code the native workspace tests run, as an HTML report
    /// and a summary per crate.
    #[command(disable_help_flag = true)]
    Coverage {
        /// Arguments for `cargo nextest run`, such as `--test-threads 4`.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Build the static `x86_64-linux` release archive, which install.sh
    /// installs, and its checksums, into `target/dist`. With
    /// `PIQUELD_BUILD_CHANNEL` set to `stable` or `nightly`, build that
    /// channel's next build, and write its feed, which the release workflows
    /// publish.
    Dist,
    /// Publish the crates to crates.io, with the prebuilt dashboard the
    /// published daemon embeds.
    #[command(disable_help_flag = true)]
    Publish {
        /// Arguments for `cargo publish`, such as `--dry-run`.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Release a version from the latest main: set it through a pull request
    /// the merge queue merges, unless main has it, run the release checks on
    /// the merge commit, then publish the crates, tag the commit, whose
    /// release workflow creates its GitHub release, and close its milestone.
    Release {
        /// The version to release, such as `0.2.1`; by default, the workspace
        /// version if it isn't released yet, else the next minor version.
        version: Option<release::ReleaseVersion>,
        /// Package the crates without uploading them, and only print the
        /// other steps.
        #[arg(long)]
        dry_run: bool,
    },
}

#[tokio::main]
async fn main() -> Result<ExitCode> {
    let workspace = Workspace::current()?;
    match Cli::parse().task {
        Task::Dev { command } => command.unwrap_or(dev::Command::Run).run(workspace).await,
        Task::DockerTest {
            suite,
            partition,
            store,
        } => {
            workspace
                .docker_test(suite, partition.as_deref(), store)
                .await
        }
        Task::Playwright { args } => workspace.playwright(&args).await,
        Task::Boundary => workspace.check_boundaries(),
        Task::Literals => workspace.check_literals(),
        Task::CheckChanged { base } => workspace.check_changed(&base),
        Task::Standard(standard) => standard.run(&workspace),
        Task::Coverage { args } => workspace.coverage(&args),
        Task::Dist => workspace.dist(),
        Task::Publish { args } => workspace.publish(&args),
        Task::Release { version, dry_run } => workspace.release(version, dry_run).await,
    }
}

/// The checkout `cargo xtask` runs in, which may be one of several worktrees.
struct Workspace {
    /// The workspace's root directory.
    root: PathBuf,
}

impl Workspace {
    /// The checkout the current directory belongs to.
    fn current() -> Result<Self> {
        let root = Self::git(Path::new("."), &["rev-parse", "--show-toplevel"])?;
        Ok(Self { root: root.into() })
    }

    /// The workspace's root directory.
    fn root(&self) -> &Path {
        &self.root
    }

    /// Cargo, run from the workspace root; see [`Self::command`].
    fn cargo(&self) -> std::process::Command {
        self.command("cargo")
    }

    /// `program`, run from the workspace root without the package variables
    /// `cargo run` gave this xtask. Build scripts such as ring's track
    /// `CARGO_MANIFEST_DIR`, so passing xtask's on to cargo, directly or
    /// through `just`, would make every nested build, and the next ordinary
    /// one, recompile them and their dependents.
    fn command(&self, program: &str) -> std::process::Command {
        let mut command = std::process::Command::new(program);
        command.current_dir(&self.root);
        #[cfg_attr(
            dylint_lib = "standard_lints",
            expect(
                string_literal_logic,
                reason = "an environment variable's name is free text; these are the ones `cargo run` sets"
            )
        )]
        for (key, _) in std::env::vars_os() {
            if key.to_str().is_some_and(|key| {
                key.starts_with("CARGO_PKG_")
                    || matches!(
                        key,
                        "CARGO_MANIFEST_DIR"
                            | "CARGO_MANIFEST_PATH"
                            | "CARGO_CRATE_NAME"
                            | "CARGO_BIN_NAME"
                            | "CARGO_PRIMARY_PACKAGE"
                    )
            }) {
                command.env_remove(key);
            }
        }
        command
    }

    /// Runs a cargo subcommand that prints JSON and parses its output.
    fn cargo_json<T: DeserializeOwned>(&self, args: &[&str]) -> Result<T> {
        let name = format!("cargo {}", args.join(" "));
        let output = self
            .cargo()
            .args(args)
            .output()
            .with_context(|| format!("run {name}"))?;
        serde_json::from_str(&process::checked_stdout(&name, output)?)
            .with_context(|| format!("parse {name}"))
    }

    /// The daemon's package ID, such as `path+file:///…/apps/piqueld#0.1.0`.
    fn daemon_package_id(&self) -> Result<String> {
        let output = self
            .cargo()
            .args(["pkgid", "--package", "piqueld"])
            .output()
            .context("run cargo pkgid")?;
        process::checked_stdout("cargo pkgid", output)
    }

    /// The workspace version, which every crate shares, such as `0.1.0`.
    fn version(&self) -> Result<release::ReleaseVersion> {
        let package_id = self.daemon_package_id()?;
        package_id
            .rsplit(['#', '@'])
            .next()
            .with_context(|| format!("no version in the package ID {package_id}"))?
            .parse()
    }

    /// Every checkout of the repository, the main one first.
    #[cfg_attr(
        dylint_lib = "standard_lints",
        expect(
            string_literal_logic,
            reason = "a `git worktree list --porcelain` line is git's text, a key and a value; `worktree ` starts each checkout's entry with its path"
        )
    )]
    fn worktrees(&self) -> Result<Vec<PathBuf>> {
        let list = Self::git(&self.root, &["worktree", "list", "--porcelain"])?;
        Ok(list
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
            .map(PathBuf::from)
            .collect())
    }

    /// Runs git in `dir` and returns its trimmed output.
    fn git(dir: &Path, args: &[&str]) -> Result<String> {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .context("run git")?;
        process::checked_stdout(&format!("git {}", args.join(" ")), output)
    }
}
