//! `cargo xtask release`: releases a version from the latest `main` in one
//! command. It opens the pull request that sets the version and waits for
//! the merge queue to merge it, runs the release checks on the merge commit,
//! then publishes the crates and tags the commit, from which CI creates the
//! GitHub release. See docs/dev/releasing.md.

use std::fmt;
use std::fs;
use std::process::{Command, ExitCode};
use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use piqueld_core::wait;
use serde::Deserialize;

use crate::Workspace;
use crate::process::{checked_stdout, exit_code};

/// How long a release waits for its version pull request to merge, or for
/// the release checks' run to appear.
const WAIT: Duration = Duration::from_hours(3);

/// How often a release looks again while it waits.
const POLL: Duration = Duration::from_secs(30);

/// A version of the workspace, `major.minor.patch`, such as `0.2.0`.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct ReleaseVersion {
    /// The major version.
    major: u64,
    /// The minor version.
    minor: u64,
    /// The patch version.
    patch: u64,
}

impl FromStr for ReleaseVersion {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let mut parts = text.split('.').map(str::parse::<u64>);
        let (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch)), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            bail!("{text} isn't a version: major.minor.patch, such as 0.2.0");
        };
        Ok(Self {
            major,
            minor,
            patch,
        })
    }
}

impl fmt::Display for ReleaseVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl ReleaseVersion {
    /// The next minor version, such as `0.3.0` after `0.2.1`.
    pub(crate) const fn next_minor(self) -> Self {
        Self {
            major: self.major,
            minor: self.minor + 1,
            patch: 0,
        }
    }

    /// `v<version>`, its tag.
    fn tag(self) -> String {
        format!("v{self}")
    }

    /// `v<major>.<minor>`, the name of its GitHub milestone.
    fn milestone(self) -> String {
        format!("v{}.{}", self.major, self.minor)
    }
}

/// A change of the workspace version, which a release's pull request makes.
struct VersionBump {
    /// The version `main` has.
    from: ReleaseVersion,
    /// The version to release.
    to: ReleaseVersion,
}

impl VersionBump {
    /// The root `Cargo.toml`'s `text` with the new version, in
    /// `[workspace.package]` and in each internal dependency, which names a
    /// `path`. Fails unless both are there.
    fn manifest(&self, text: &str) -> Result<String> {
        let replacements = [
            (
                format!("\nversion = \"{}\"\n", self.from),
                format!("\nversion = \"{}\"\n", self.to),
            ),
            (
                format!("version = \"{}\", path", self.from),
                format!("version = \"{}\", path", self.to),
            ),
        ];
        replacements
            .iter()
            .try_fold(text.to_owned(), |text, (from, to)| {
                ensure!(
                    text.contains(from.as_str()),
                    "Cargo.toml has no `{}`",
                    from.trim()
                );
                Ok(text.replace(from, to))
            })
    }

    /// piqueld.dev's `page` with the new version, and `month`, such as
    /// `December 2026`, in its footer. Fails unless the footer names the old
    /// version.
    fn footer(&self, page: &str, month: &str) -> Result<String> {
        let footer = format!("<span>piqueld {}</span><span>", self.from);
        let old_month = page
            .split(&footer)
            .nth(1)
            .and_then(|rest| rest.split('<').next())
            .with_context(|| format!("piqueld.dev's footer doesn't name {}", self.from))?;
        Ok(page.replace(
            &format!("{footer}{old_month}<"),
            &format!("<span>piqueld {}</span><span>{month}<", self.to),
        ))
    }
}

/// The event of the release checks' runs `gh workflow run` starts, which
/// cancel a push's run on `main`.
const DISPATCH: &str = "workflow_dispatch";

/// A release of `version` from the latest `main`, by `cargo xtask release`.
struct Release<'a> {
    /// The workspace to release.
    workspace: &'a Workspace,
    /// The version to release.
    version: ReleaseVersion,
    /// Only prints the steps that change anything, and packages the crates
    /// without uploading them.
    dry_run: bool,
}

/// A pull request, as `gh pr list --json number,state` prints it.
#[derive(Deserialize)]
struct PullRequest {
    /// Its number.
    number: u64,
    /// Whether it is open, closed or merged.
    state: PullRequestState,
}

/// A pull request's state, as `gh` prints it.
#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
enum PullRequestState {
    /// Open, so not merged yet.
    Open,
    /// Closed without merging.
    Closed,
    /// Merged.
    Merged,
}

/// A workflow run, as `gh run list --json databaseId,conclusion` prints it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkflowRun {
    /// Its ID, which `gh run watch` takes.
    database_id: u64,
    /// How it ended, empty while it runs.
    conclusion: RunConclusion,
}

/// How a workflow run ended, as `gh` prints it.
#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum RunConclusion {
    /// It passed.
    Success,
    /// It hasn't ended yet.
    #[serde(rename = "")]
    Running,
    /// It failed, was cancelled, skipped or timed out.
    #[serde(other)]
    Other,
}

impl Release<'_> {
    /// Releases the version, skipping each step it finds done, so a run that
    /// stopped can run again:
    ///
    /// 1. Unless `main` has it, sets it through a pull request
    ///    ([`Self::set_version`]).
    /// 2. Runs the release checks on the merge commit ([`Self::release_checks`]).
    /// 3. Publishes the crates, tags the commit `v<version>` and pushes the
    ///    tag, from which `.github/workflows/release.yml` creates the GitHub
    ///    release, then closes the minor version's milestone, such as `v0.2`.
    async fn run(&self, current: ReleaseVersion) -> Result<ExitCode> {
        if current != self.version {
            self.set_version(current).await?;
        }
        self.check_footer()?;
        self.release_checks().await?;
        let dry_run = self.dry_run.then(|| "--dry-run".to_owned());
        let status = self.workspace.cargo_publish(dry_run.as_slice())?;
        if !status.success() {
            return Ok(exit_code(status));
        }
        let tag = self.version.tag();
        let title = format!("piqueld {}", self.version);
        self.step("git", &["tag", "--annotate", &tag, "--message", &title])?;
        self.step("git", &["push", "origin", &tag])?;
        println!(
            "pushing {tag} starts the release workflow, which builds the release binaries and creates its GitHub release"
        );
        let milestone = self.version.milestone();
        match self.milestone(&milestone)? {
            Some(number) => self.step(
                "gh",
                &[
                    "api",
                    "--method",
                    "PATCH",
                    "--silent",
                    &format!("repos/{{owner}}/{{repo}}/milestones/{number}"),
                    "--field",
                    "state=closed",
                ],
            )?,
            None => println!("no open GitHub milestone named {milestone} to close"),
        }
        Ok(ExitCode::SUCCESS)
    }

    /// The branch of the pull request that sets the version.
    fn branch(&self) -> String {
        format!("release/{}", self.version.tag())
    }

    /// Sets the version on `main` through a pull request, reusing the one a
    /// stopped run opened, and pulls its merge commit, which the release
    /// releases even if `main` moved on.
    async fn set_version(&self, current: ReleaseVersion) -> Result<()> {
        let branch = self.branch();
        if self.dry_run {
            println!(
                "would open a pull request from {branch} that sets the version from {current} to {}, merge it, and release its merge commit",
                self.version
            );
            return Ok(());
        }
        let number = match self.pull_request()? {
            Some(pull_request) => pull_request.number,
            None => self.open_pull_request(current)?,
        };
        self.merge(number).await?;
        let root = self.workspace.root();
        let output = Command::new("gh")
            .args(["pr", "view", &number.to_string()])
            .args(["--json", "mergeCommit", "--jq", ".mergeCommit.oid"])
            .current_dir(root)
            .output()
            .context("run gh pr view")?;
        let merge_commit = checked_stdout("gh pr view", output)?;
        Workspace::git(root, &["fetch", "origin", "main"])?;
        Workspace::git(root, &["merge", "--ff-only", &merge_commit])?;
        let merged = self.workspace.version()?;
        ensure!(
            merged == self.version,
            "main is at {merged} after merging #{number}, not {}",
            self.version
        );
        Ok(())
    }

    /// The pull request from [`Self::branch`] that isn't closed, if any.
    fn pull_request(&self) -> Result<Option<PullRequest>> {
        let branch = self.branch();
        let output = Command::new("gh")
            .args(["pr", "list", "--head", &branch, "--state", "all"])
            .args(["--json", "number,state"])
            .current_dir(self.workspace.root())
            .output()
            .context("run gh pr list")?;
        let pull_requests: Vec<PullRequest> =
            serde_json::from_str(&checked_stdout("gh pr list", output)?)
                .context("parse gh pr list")?;
        Ok(pull_requests
            .into_iter()
            .find(|pull_request| pull_request.state != PullRequestState::Closed))
    }

    /// Commits the new version on [`Self::branch`], from `HEAD`, replacing
    /// the one a stopped run left, here and on `origin`, as no pull request
    /// that isn't closed uses it, pushes it, and opens its pull request,
    /// returning its number. Leaves the checkout on the branch it was on.
    fn open_pull_request(&self, current: ReleaseVersion) -> Result<u64> {
        let root = self.workspace.root();
        let branch = self.branch();
        Workspace::git(root, &["switch", "--force-create", &branch])?;
        let committed = self.commit_version(current);
        let switched = Workspace::git(root, &["switch", "-"]);
        committed?;
        switched?;
        Workspace::git(
            root,
            &["push", "--force", "--set-upstream", "origin", &branch],
        )?;
        let title = format!("chore: release piqueld {}", self.version);
        let body = format!(
            "## What and why\n\nSets the workspace version to {version}, in `Cargo.toml`, `Cargo.lock` and piqueld.dev's footer, to release it. `just release` opened this pull request, and releases its merge commit once it merges.\n\n## Checklist\n\n- [x] The feature reaches each surface in `AGENTS.md` it applies to,\n      documentation included, with its reverse states. A version changes none.\n\n## Testing\n\n`just release` runs the release checks on the merge commit before it publishes {version}.\n",
            version = self.version
        );
        let output = Command::new("gh")
            .args(["pr", "create", "--base", "main", "--head", &branch])
            .args(["--title", &title, "--body", &body])
            .current_dir(root)
            .output()
            .context("run gh pr create")?;
        let url = checked_stdout("gh pr create", output)?;
        println!("opened {url}");
        self.pull_request()?
            .map(|pull_request| pull_request.number)
            .with_context(|| format!("no pull request from {branch} after opening {url}"))
    }

    /// Sets the version, from `current`, in the root `Cargo.toml`, its
    /// internal dependencies and `Cargo.lock`, and in piqueld.dev's footer,
    /// with this month, then commits the change.
    fn commit_version(&self, current: ReleaseVersion) -> Result<()> {
        let root = self.workspace.root();
        let bump = VersionBump {
            from: current,
            to: self.version,
        };
        let manifest = root.join("Cargo.toml");
        let text = fs::read_to_string(&manifest)
            .with_context(|| format!("read {}", manifest.display()))?;
        let bumped = bump.manifest(&text)?;
        let site = root.join("apps/site/index.html");
        let page = fs::read_to_string(&site).with_context(|| format!("read {}", site.display()))?;
        let output = Command::new("date")
            .arg("+%B %Y")
            .env("LC_ALL", "C")
            .output()
            .context("run date")?;
        let month = checked_stdout("date", output)?;
        let footer = bump.footer(&page, &month)?;
        fs::write(&manifest, bumped).with_context(|| format!("write {}", manifest.display()))?;
        fs::write(&site, footer).with_context(|| format!("write {}", site.display()))?;
        let status = self
            .workspace
            .cargo()
            .args(["update", "--workspace"])
            .status()
            .context("run cargo update")?;
        ensure!(
            status.success(),
            "cargo update --workspace failed ({status})"
        );

        let message = format!("chore: release piqueld {}", self.version);
        Workspace::git(root, &["commit", "--all", "--quiet", "--message", &message])?;
        Ok(())
    }

    /// Pull request `number`'s state.
    fn state(&self, number: u64) -> Result<PullRequestState> {
        let output = Command::new("gh")
            .args(["pr", "view", &number.to_string(), "--json", "number,state"])
            .current_dir(self.workspace.root())
            .output()
            .context("run gh pr view")?;
        let pull_request: PullRequest =
            serde_json::from_str(&checked_stdout("gh pr view", output)?)
                .context("parse gh pr view")?;
        Ok(pull_request.state)
    }

    /// Adds pull request `number` to the merge queue, unless it merged
    /// already, and waits for it to merge.
    async fn merge(&self, number: u64) -> Result<()> {
        if self.state(number)? == PullRequestState::Merged {
            return Ok(());
        }
        let output = Command::new("gh")
            .args(["pr", "merge", &number.to_string()])
            .current_dir(self.workspace.root())
            .output()
            .context("run gh pr merge")?;
        checked_stdout("gh pr merge", output)?;
        println!("added #{number} to the merge queue; waiting for it to merge");
        wait::poll_until(WAIT, POLL, || async {
            match self.state(number) {
                Ok(PullRequestState::Merged) => Some(Ok(())),
                Ok(PullRequestState::Closed) => {
                    Some(Err(anyhow!("#{number} was closed without merging")))
                }
                Ok(PullRequestState::Open) => None,
                Err(error) => Some(Err(error)),
            }
        })
        .await
        .with_context(|| {
            format!(
                "#{number} didn't merge within {} hours",
                WAIT.as_secs() / 3600
            )
        })?
    }

    /// Waits for the release checks to pass on `HEAD`, unless a run of them
    /// passed there: on the newest run there, such as the one pushing the
    /// version to `main` started, or else on a new one.
    async fn release_checks(&self) -> Result<()> {
        if self.dry_run {
            println!("would run the release checks on HEAD and wait for them to pass");
            return Ok(());
        }
        let root = self.workspace.root();
        let commit = Workspace::git(root, &["rev-parse", "HEAD"])?;
        let runs = self.release_check_runs(&commit, None)?;
        if runs
            .iter()
            .any(|run| run.conclusion == RunConclusion::Success)
        {
            println!("the release checks passed on {commit} already");
            return Ok(());
        }
        let run = match runs.into_iter().next() {
            Some(run) if run.conclusion == RunConclusion::Running => run,
            Some(_) | None => self.start_release_checks(&commit).await?,
        };
        let id = run.database_id.to_string();
        let status = Command::new("gh")
            .args(["run", "watch", &id, "--exit-status"])
            .current_dir(root)
            .status()
            .context("run gh run watch")?;
        if !status.success() {
            self.ensure_main_at(&commit)?;
        }
        ensure!(
            status.success(),
            "the release checks failed on {commit}: see `gh run view {id}`"
        );
        Ok(())
    }

    /// The release checks' runs on `commit`, newest first, of the event
    /// `event` that started them, or any.
    fn release_check_runs(&self, commit: &str, event: Option<&str>) -> Result<Vec<WorkflowRun>> {
        let output = Command::new("gh")
            .args(["run", "list", "--workflow", "release-checks.yml"])
            .args(["--commit", commit])
            .args(event.map(|event| ["--event", event]).into_iter().flatten())
            .args(["--json", "databaseId,conclusion"])
            .current_dir(self.workspace.root())
            .output()
            .context("run gh run list")?;
        serde_json::from_str(&checked_stdout("gh run list", output)?).context("parse gh run list")
    }

    /// Starts the release checks on `main` at `commit` and returns their run.
    ///
    /// # Errors
    /// Fails once `main` moves past `commit`, as the checks then run on
    /// another commit.
    async fn start_release_checks(&self, commit: &str) -> Result<WorkflowRun> {
        let before = self.release_check_runs(commit, Some(DISPATCH))?.len();
        self.ensure_main_at(commit)?;
        let output = Command::new("gh")
            .args(["workflow", "run", "release-checks.yml", "--ref", "main"])
            .current_dir(self.workspace.root())
            .output()
            .context("run gh workflow run")?;
        checked_stdout("gh workflow run", output)?;
        println!("started the release checks on {commit}");
        wait::poll_until(WAIT, POLL, || async {
            match self.release_check_runs(commit, Some(DISPATCH)) {
                Ok(runs) if runs.len() > before => runs.into_iter().next().map(Ok),
                Ok(_) => self.ensure_main_at(commit).err().map(Err),
                Err(error) => Some(Err(error)),
            }
        })
        .await
        .with_context(|| format!("the release checks' run on {commit} didn't appear"))?
    }

    /// Fails unless `origin`'s `main` is at `commit`.
    fn ensure_main_at(&self, commit: &str) -> Result<()> {
        let main = Workspace::git(
            self.workspace.root(),
            &["ls-remote", "origin", "refs/heads/main"],
        )?;
        ensure!(
            main.split_whitespace().next() == Some(commit),
            "main moved past {commit}, and the release checks run on main's latest commit, cancelling older runs: run `git switch main && git pull && just release` to release that one"
        );
        Ok(())
    }

    /// Fails unless piqueld.dev's footer names the version.
    fn check_footer(&self) -> Result<()> {
        if self.dry_run && self.workspace.version()? != self.version {
            return Ok(());
        }
        let site = self.workspace.root().join("apps/site/index.html");
        let page = fs::read_to_string(&site).with_context(|| format!("read {}", site.display()))?;
        ensure!(
            page.contains(&format!("<span>piqueld {}</span>", self.version)),
            "the footer of apps/site/index.html doesn't name {}: set its version and month",
            self.version
        );
        Ok(())
    }

    /// The number of the open GitHub milestone named `title`, if any.
    fn milestone(&self, title: &str) -> Result<Option<u64>> {
        let query = format!(".[] | select(.title == \"{title}\") | .number");
        let output = Command::new("gh")
            .args([
                "api",
                "--paginate",
                "repos/{owner}/{repo}/milestones",
                "--jq",
                &query,
            ])
            .current_dir(self.workspace.root())
            .output()
            .context("run gh api")?;
        let number = checked_stdout("gh api", output)?;
        Ok(if number.is_empty() {
            None
        } else {
            Some(
                number
                    .parse()
                    .with_context(|| format!("invalid milestone number {number}"))?,
            )
        })
    }

    /// Runs `program` with `args` from the workspace root, failing unless it
    /// succeeds, or only prints the command in a dry run.
    fn step(&self, program: &str, args: &[&str]) -> Result<()> {
        let command = format!("{program} {}", args.join(" "));
        if self.dry_run {
            println!("would run: {command}");
            return Ok(());
        }
        println!("running: {command}");
        let status = Command::new(program)
            .args(args)
            .current_dir(self.workspace.root())
            .status()
            .with_context(|| format!("run {program}"))?;
        ensure!(status.success(), "{command} failed ({status})");
        Ok(())
    }
}

impl Workspace {
    /// Runs [`Release::run`] for `cargo xtask release`, from the latest
    /// `main` with a clean working tree. Releases `requested`, else the
    /// workspace version when it isn't released yet, else the next minor
    /// version.
    pub(crate) async fn release(
        &self,
        requested: Option<ReleaseVersion>,
        dry_run: bool,
    ) -> Result<ExitCode> {
        let root = self.root();
        let changes = Workspace::git(root, &["status", "--porcelain", "--untracked-files=all"])?;
        ensure!(
            changes.is_empty(),
            "the working tree has uncommitted changes; commit or stash them first:\n{changes}"
        );
        Workspace::git(root, &["symbolic-ref", "--quiet", "HEAD"])
            .context("release from a branch, such as main, not a detached HEAD")?;
        Workspace::git(root, &["fetch", "origin", "main"])?;
        ensure!(
            Workspace::git(root, &["rev-parse", "HEAD"])?
                == Workspace::git(root, &["rev-parse", "FETCH_HEAD"])?,
            "release from the latest origin/main: run `git switch main && git pull`"
        );
        let current = self.version()?;
        let version = match requested {
            Some(version) => version,
            None if !self.released(current)? => current,
            None => current.next_minor(),
        };
        ensure!(
            version >= current,
            "main is at {current} already, past {version}"
        );
        ensure!(
            !self.released(version)?,
            "{} is already released",
            version.tag()
        );
        println!("releasing piqueld {version}");
        Release {
            workspace: self,
            version,
            dry_run,
        }
        .run(current)
        .await
    }

    /// Whether `version` is tagged on `origin`.
    fn released(&self, version: ReleaseVersion) -> Result<bool> {
        let tag = format!("refs/tags/{}", version.tag());
        Ok(!Workspace::git(self.root(), &["ls-remote", "--tags", "origin", &tag])?.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::{ReleaseVersion, VersionBump};

    /// A release of the next minor version after the workspace's, which
    /// the repository's own files name.
    fn bump() -> VersionBump {
        let from: ReleaseVersion = env!("CARGO_PKG_VERSION")
            .parse()
            .expect("the workspace version is major.minor.patch");
        VersionBump {
            from,
            to: from.next_minor(),
        }
    }

    #[test]
    fn versions_parse_and_order() {
        let version: ReleaseVersion = "0.2.1".parse().expect("0.2.1 is a version");
        assert_eq!(version.next_minor().to_string(), "0.3.0");
        assert_eq!(version.milestone(), "v0.2");
        assert_eq!(version.tag(), "v0.2.1");
        assert!(version.next_minor() > version);
        "0.2"
            .parse::<ReleaseVersion>()
            .expect_err("0.2 has no patch version");
        "0.2.1-nightly.1"
            .parse::<ReleaseVersion>()
            .expect_err("a release has no pre-release");
    }

    #[test]
    fn the_manifest_gets_the_new_version_in_the_workspace_and_its_crates_only() {
        let bump = bump();
        let manifest = include_str!("../../../Cargo.toml");
        let bumped = bump
            .manifest(manifest)
            .expect("Cargo.toml names the workspace version");
        assert!(bumped.contains(&format!("\nversion = \"{}\"\n", bump.to)));
        let changed: Vec<_> = manifest
            .lines()
            .zip(bumped.lines())
            .filter(|(old, new)| old != new)
            .collect();
        assert!(changed.len() > 1);
        for (old, new) in changed {
            assert!(
                old.starts_with("version = ") || old.contains(", path = "),
                "{old}"
            );
            assert_eq!(
                old.replace(&bump.from.to_string(), &bump.to.to_string()),
                new
            );
        }
    }

    #[test]
    fn the_footer_gets_the_new_version_and_month() {
        let bump = bump();
        let page = include_str!("../../../apps/site/index.html");
        let bumped = bump
            .footer(page, "December 2026")
            .expect("the footer names the workspace version");
        assert!(bumped.contains(&format!(
            "<span>piqueld {}</span><span>December 2026</span>",
            bump.to
        )));
        assert!(!bumped.contains(&format!("piqueld {}", bump.from)));
    }
}
