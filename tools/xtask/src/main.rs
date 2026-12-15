//! Development tasks for the piqueld workspace, run with `cargo xtask`: this
//! worktree's development instance (`just dev`, see docs/dev/development.md), the
//! isolated Docker integration tests, the Playwright browser suite, CI's quick
//! checks for what changed, the engineering standard's rules and commands,
//! test coverage, the release binaries, and releases.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "xtask is a command-line tool that reports on stdout and stderr"
)]

mod check_changed;
mod dev;
mod dist;
mod docker;
mod docker_test;
mod metadata;
mod playwright;
mod process;
mod publish;
mod release;
mod release_notes;
#[cfg(test)]
mod site;

use std::ops::Deref;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use piqueld_core::version::Channel;
use serde::de::DeserializeOwned;
use sourceorigin_standard::release::Version;
use sourceorigin_standard::{CommandExt as _, rules, workspace};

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
    /// Run CI's quick checks for only what changed since the merge base with
    /// `base`, counting uncommitted and untracked files, and name the slow
    /// ones the change needs.
    CheckChanged {
        /// The branch the change merges into.
        #[arg(default_value = "origin/main")]
        base: String,
    },
    /// Check the engineering standard's rules, or run one of its commands.
    #[command(disable_help_flag = true)]
    Standard {
        /// None checks the rules; or `--fix`, `report`, `rules`, `skills`,
        /// `docs`, `msrv` or `lint-crates`; `--help` lists them.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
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
    /// Print a summary of commits after the previous tag through HEAD.
    /// Set `OPENAI_API_KEY` for highlights. If generation fails, print
    /// fallback notes only when a commit declares a breaking change.
    ReleaseNotes {
        /// The previous release on this channel.
        previous: String,
        /// Write a short nightly summary instead of grouped stable notes.
        #[arg(long)]
        nightly: bool,
        /// Print the reviewed Markdown file with any later breaking changes.
        #[arg(long, conflicts_with = "nightly")]
        reviewed: Option<PathBuf>,
    },
    /// Release a version from the latest main. Unless main has the version,
    /// wait for you to mark the version and notes pull request ready for review.
    /// Run release checks on the merge commit, then publish the crates,
    /// tag the commit and close its milestone. CI creates the GitHub release.
    Release {
        /// The version to release, such as `0.2.1`; by default, the workspace
        /// version if it isn't released yet, else the next minor version.
        version: Option<Version>,
        /// Package the crates without uploading them, and only print the
        /// other steps.
        #[arg(long)]
        dry_run: bool,
    },
}

#[tokio::main]
async fn main() -> Result<ExitCode> {
    let workspace = Workspace(workspace!());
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
        Task::CheckChanged { base } => workspace.check_changed(&base),
        Task::Standard { args } => Ok(rules::run(workspace.root(), args)?),
        Task::Coverage { args } => {
            let args = args.iter().map(String::as_str);
            workspace.coverage(["--all-features", "--html"].into_iter().chain(args))?;
            Ok(ExitCode::SUCCESS)
        }
        Task::Dist => workspace.dist(),
        Task::Publish { args } => workspace.publish(&args),
        Task::ReleaseNotes {
            previous,
            nightly,
            reviewed,
        } => {
            let notes = if let Some(path) = reviewed {
                workspace.reviewed_notes(&previous, &path)?
            } else {
                let channel = if nightly {
                    Channel::Nightly
                } else {
                    Channel::Stable
                };
                workspace.release_notes(&previous, channel).await?
            };
            print!("{notes}");
            Ok(ExitCode::SUCCESS)
        }
        Task::Release { version, dry_run } => workspace.release(version, dry_run).await,
    }
}

/// The checkout `cargo xtask` runs in, which may be one of several
/// worktrees: a [`sourceorigin_standard::Workspace`] with piqueld's tasks.
struct Workspace(sourceorigin_standard::Workspace<'static>);

impl Deref for Workspace {
    type Target = sourceorigin_standard::Workspace<'static>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Workspace {
    /// The workspace at `root`, for a test's own checkout. Leaks a copy of
    /// `root`.
    #[cfg(test)]
    fn at(root: &std::path::Path) -> Self {
        Self(sourceorigin_standard::Workspace::new(Box::leak(
            root.into(),
        )))
    }

    /// Runs a cargo subcommand that prints JSON and parses its output.
    fn cargo_json<T: DeserializeOwned>(&self, args: &[&str]) -> Result<T> {
        let json = self.command("cargo").args(args).read()?;
        serde_json::from_str(&json).with_context(|| format!("parse cargo {}", args.join(" ")))
    }

    /// The daemon's package ID, such as `path+file:///…/apps/piqueld#0.1.0`.
    fn daemon_package_id(&self) -> Result<String> {
        Ok(self
            .command("cargo")
            .args(["pkgid", "--package", "piqueld"])
            .read()?)
    }

    /// The workspace version, which every crate shares, such as `0.1.0`.
    fn version(&self) -> Result<Version> {
        let package_id = self.daemon_package_id()?;
        Ok(package_id
            .rsplit(['#', '@'])
            .next()
            .with_context(|| format!("no version in the package ID {package_id}"))?
            .parse()?)
    }

    /// Every checkout of the repository, the main one first.
    fn worktrees(&self) -> Result<Vec<PathBuf>> {
        let list = self
            .command("git")
            .args(["worktree", "list", "--porcelain"])
            .read()?;
        Ok(list
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
            .map(PathBuf::from)
            .collect())
    }
}
