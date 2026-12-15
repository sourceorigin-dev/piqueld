//! `cargo xtask release`: releases a version from the latest `main` in one
//! command. It waits for the draft pull request to be marked ready, queues
//! it, runs the release checks on the merge commit,
//! then publishes the crates and tags the commit, from which CI creates the
//! GitHub release. See docs/dev/releasing.md.

use std::fs;
use std::process::{Command, ExitCode};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use piqueld_core::version::Channel;
use piqueld_core::wait;
use serde::Deserialize;
use sourceorigin_standard::CommandExt as _;
use sourceorigin_standard::release::Version;

use crate::Workspace;
use crate::process::exit_code;

/// How long a release waits for its version pull request to merge, or for
/// the release checks' run to appear.
const WAIT: Duration = Duration::from_hours(3);

/// How often a release looks again while it waits.
const POLL: Duration = Duration::from_secs(30);

/// The next minor version after `version`, such as `0.3.0` after `0.2.1`.
pub(crate) const fn next_minor(version: Version) -> Version {
    Version {
        minor: version.minor + 1,
        patch: 0,
        ..version
    }
}

/// A change of the workspace version, which a release's pull request makes.
struct VersionBump {
    /// The version `main` has.
    from: Version,
    /// The version to release.
    to: Version,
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
    /// The standard's release steps, which tag the version and close its
    /// milestone; in a dry run they only print their commands.
    steps: sourceorigin_standard::release::Release<'static>,
    /// The version to release.
    version: Version,
    /// Only prints the steps that change anything, and packages the crates
    /// without uploading them.
    dry_run: bool,
}

/// A pull request, as `gh pr list --json number,state,isDraft` prints it.
#[derive(Deserialize)]
struct PullRequest {
    /// Its number.
    number: u64,
    /// Whether it is open, closed or merged.
    state: PullRequestState,
    /// Whether GitHub marks the pull request as a draft.
    #[serde(rename = "isDraft")]
    is_draft: bool,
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
    async fn run(&self, current: Version) -> Result<ExitCode> {
        if current != self.version {
            self.set_version(current).await?;
        }
        self.check_footer()?;
        if !self.dry_run || current == self.version {
            self.workspace
                .reviewed_notes(&self.workspace.root().join(self.notes_path()))?;
        }
        self.release_checks().await?;
        let dry_run = self.dry_run.then(|| "--dry-run".to_owned());
        let status = self.workspace.cargo_publish(dry_run.as_slice())?;
        if !status.success() {
            return Ok(exit_code(status));
        }
        self.steps
            .tag(self.version, &format!("piqueld {}", self.version))?;
        println!(
            "pushing {} starts the release workflow, which builds the release binaries and creates its GitHub release",
            self.version.tag()
        );
        self.steps.close_milestone(self.version)?;
        Ok(ExitCode::SUCCESS)
    }

    /// The branch of the pull request that sets the version.
    fn branch(&self) -> String {
        format!("release/{}", self.version.tag())
    }

    /// The reviewed notes file for this version, relative to the workspace root.
    fn notes_path(&self) -> String {
        format!("releases/{}.md", self.version.tag())
    }

    /// Open or reuse the version pull request. Wait for it to be marked ready,
    /// queue it, then pull its merge commit even if `main` has moved on.
    async fn set_version(&self, current: Version) -> Result<()> {
        let branch = self.branch();
        if self.dry_run {
            println!(
                "would draft release notes and a pull request from {branch} that sets the version from {current} to {}, wait for review, merge it, and release its merge commit",
                self.version
            );
            return Ok(());
        }
        let number = match self.pull_request()? {
            Some(pull_request) => pull_request.number,
            None => self.open_pull_request(current).await?,
        };
        self.merge(number).await?;
        let merge_commit = self
            .workspace
            .command("gh")
            .args(["pr", "view", &number.to_string()])
            .args(["--json", "mergeCommit", "--jq", ".mergeCommit.oid"])
            .read()?;
        self.git(&["fetch", "origin", "main"])?;
        self.git(&["merge", "--ff-only", &merge_commit])?;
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
        let pull_requests: Vec<PullRequest> = serde_json::from_str(
            &self
                .workspace
                .command("gh")
                .args(["pr", "list", "--head", &branch, "--state", "all"])
                .args(["--json", "number,state,isDraft"])
                .read()?,
        )
        .context("parse gh pr list")?;
        Ok(pull_requests
            .into_iter()
            .find(|pull_request| pull_request.state != PullRequestState::Closed))
    }

    /// Commit the version and notes on [`Self::branch`] from `HEAD`,
    /// replacing any branch a stopped run left locally or on `origin`.
    /// Restore the checkout and return the new draft pull request's number.
    async fn open_pull_request(&self, current: Version) -> Result<u64> {
        let previous = self
            .workspace
            .command("gh")
            .args([
                "release",
                "list",
                "--exclude-pre-releases",
                "--exclude-drafts",
                "--limit",
                "1",
                "--json",
                "tagName",
                "--jq",
                ".[0].tagName // empty",
            ])
            .read()?;
        let notes = if previous.is_empty() {
            String::new()
        } else {
            self.git(&["fetch", "origin", "tag", &previous])?;
            self.workspace
                .release_notes(&previous, Channel::Stable)
                .await?
        };
        let through = self.git(&["rev-parse", "HEAD"])?;
        let notes = format!("<!-- through {through} -->\n{notes}");
        let path = self.notes_path();
        let branch = self.branch();
        self.git(&["switch", "--force-create", &branch])?;
        let committed = self.commit_version(current, &path, &notes);
        let switched = self.git(&["switch", "-"]);
        committed?;
        switched?;
        self.git(&["push", "--force", "--set-upstream", "origin", &branch])?;
        let title = format!("chore: release piqueld {}", self.version);
        let body = format!(
            "## What and why\n\nReview and edit `{path}` including upgrade instructions. The draft covers changes through `{through}`. Check `git log {through}..origin/main` for later changes. If a breaking change landed, update the first line to the commit you reviewed. Add only the steps needed to upgrade from the previous stable release. Mark this draft ready to let `just release` queue it and publish {version} from its merge commit.\n\n## Checklist\n\n- [x] The feature reaches each surface in `AGENTS.md` it applies to,\n      documentation included, with its reverse states. A version changes none.\n\n## Testing\n\n`just release` runs the release checks on the merge commit before it publishes {version}.\n",
            version = self.version
        );
        let url = self
            .workspace
            .command("gh")
            .args([
                "pr", "create", "--draft", "--base", "main", "--head", &branch,
            ])
            .args(["--title", &title, "--body", &body])
            .read()?;
        println!("opened {url}");
        self.pull_request()?
            .map(|pull_request| pull_request.number)
            .with_context(|| format!("no pull request from {branch} after opening {url}"))
    }

    /// Sets the version, from `current`, in the root `Cargo.toml`, its
    /// internal dependencies and `Cargo.lock`, and in piqueld.dev's footer,
    /// with this month. Commits them with the draft notes at `path`.
    fn commit_version(&self, current: Version, path: &str, notes: &str) -> Result<()> {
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
        let month = Command::new("date")
            .arg("+%B %Y")
            .env("LC_ALL", "C")
            .read()?;
        let footer = bump.footer(&page, &month)?;
        fs::write(&manifest, bumped).with_context(|| format!("write {}", manifest.display()))?;
        fs::write(&site, footer).with_context(|| format!("write {}", site.display()))?;
        self.workspace
            .command("cargo")
            .args(["update", "--workspace"])
            .run()?;

        fs::create_dir_all(root.join("releases")).context("create releases directory")?;
        fs::write(root.join(path), notes).with_context(|| format!("write {path}"))?;
        self.git(&["add", "--", path])?;
        let message = format!("chore: release piqueld {}", self.version);
        self.git(&["commit", "--all", "--quiet", "--message", &message])?;
        Ok(())
    }

    /// Read pull request `number`, including whether it is still a draft.
    fn state(&self, number: u64) -> Result<PullRequest> {
        let pull_request: PullRequest = serde_json::from_str(
            &self
                .workspace
                .command("gh")
                .args([
                    "pr",
                    "view",
                    &number.to_string(),
                    "--json",
                    "number,state,isDraft",
                ])
                .read()?,
        )
        .context("parse gh pr view")?;
        Ok(pull_request)
    }

    /// Wait for pull request `number` to leave draft, queue it if open and
    /// wait for it to merge. Fail if it closes or either wait times out.
    async fn merge(&self, number: u64) -> Result<()> {
        println!("Review the release notes on #{number} and mark it ready to continue.");
        let pr = wait::poll_until(WAIT, POLL, || async {
            match self.state(number) {
                Ok(pr) if pr.is_draft && pr.state == PullRequestState::Open => None,
                result => Some(result),
            }
        })
        .await
        .with_context(|| {
            format!(
                "still waiting for review of #{number}, rerun just release after marking it ready"
            )
        })??;
        match pr.state {
            PullRequestState::Merged => return Ok(()),
            PullRequestState::Closed => {
                return Err(anyhow!("#{number} was closed without merging"));
            }
            PullRequestState::Open => {}
        }
        self.workspace
            .command("gh")
            .args(["pr", "merge", &number.to_string()])
            .read()?;
        println!("added #{number} to the merge queue; waiting for it to merge");
        wait::poll_until(WAIT, POLL, || async {
            match self.state(number).map(|pr| pr.state) {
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
        let commit = self.git(&["rev-parse", "HEAD"])?;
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
        let status = self
            .workspace
            .command("gh")
            .args(["run", "watch", &id, "--exit-status"])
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
        serde_json::from_str(
            &self
                .workspace
                .command("gh")
                .args(["run", "list", "--workflow", "release-checks.yml"])
                .args(["--commit", commit])
                .args(event.map(|event| ["--event", event]).into_iter().flatten())
                .args(["--json", "databaseId,conclusion"])
                .read()?,
        )
        .context("parse gh run list")
    }

    /// Starts the release checks on `main` at `commit` and returns their run.
    ///
    /// # Errors
    /// Fails once `main` moves past `commit`, as the checks then run on
    /// another commit.
    async fn start_release_checks(&self, commit: &str) -> Result<WorkflowRun> {
        let before = self.release_check_runs(commit, Some(DISPATCH))?.len();
        self.ensure_main_at(commit)?;
        self.workspace
            .command("gh")
            .args(["workflow", "run", "release-checks.yml", "--ref", "main"])
            .read()?;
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
        let main = self.git(&["ls-remote", "origin", "refs/heads/main"])?;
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

    /// Runs git with `args` from the workspace root and returns its standard
    /// output without trailing whitespace, or fails with its standard error.
    fn git(&self, args: &[&str]) -> Result<String> {
        Ok(self.workspace.command("git").args(args).read()?)
    }
}

impl Workspace {
    /// Runs [`Release::run`] for `cargo xtask release`, from the latest
    /// `main` with a clean working tree. Releases `requested`, else the
    /// workspace version when it isn't released yet, else the next minor
    /// version.
    pub(crate) async fn release(
        &self,
        requested: Option<Version>,
        dry_run: bool,
    ) -> Result<ExitCode> {
        let steps = sourceorigin_standard::release::Release::new(**self, dry_run);
        steps
            .check_clean()
            .context("commit or stash the changes first")?;
        let git = |args: &[&str]| self.command("git").args(args).read();
        git(&["symbolic-ref", "--quiet", "HEAD"])
            .context("release from a branch, such as main, not a detached HEAD")?;
        git(&["fetch", "origin", "main"])?;
        ensure!(
            git(&["rev-parse", "HEAD"])? == git(&["rev-parse", "FETCH_HEAD"])?,
            "release from the latest origin/main: run `git switch main && git pull`"
        );
        let current = self.version()?;
        let version = match requested {
            Some(version) => version,
            None if !self.released(current)? => current,
            None => next_minor(current),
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
            steps,
            version,
            dry_run,
        }
        .run(current)
        .await
    }

    /// Whether `version` is tagged on `origin`.
    fn released(&self, version: Version) -> Result<bool> {
        let tag = format!("refs/tags/{}", version.tag());
        Ok(!self
            .command("git")
            .args(["ls-remote", "--tags", "origin", &tag])
            .read()?
            .is_empty())
    }
}

#[cfg(test)]
mod tests {
    use sourceorigin_standard::release::Version;

    use super::{VersionBump, next_minor};

    /// A release of the next minor version after the workspace's, which
    /// the repository's own files name.
    fn bump() -> VersionBump {
        let from: Version = env!("CARGO_PKG_VERSION")
            .parse()
            .expect("the workspace version is major.minor.patch");
        VersionBump {
            from,
            to: next_minor(from),
        }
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
