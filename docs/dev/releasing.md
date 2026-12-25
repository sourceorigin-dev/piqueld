# Releasing piqueld

A release publishes the daemon, `piquelctl` and `piqueld-client` to
[crates.io](https://crates.io/crates/piqueld), with the workspace crates they
depend on, then tags the commit. CI then creates the GitHub release, with the static
binaries the [install script](../user/getting-started/install.md#install-with-the-script)
installs. A maintainer runs `just release` and reviews the notes in the version pull request.

After GitHub publishes a stable release, [add its documentation
edition](publishing.md#publish-the-documentation-for-a-release) and check
the stable default. Nightly builds share the book from `main`.

## Versions

Every crate shares the workspace version, `version` under
`[workspace.package]` in the root `Cargo.toml`, and they are released
together. A daemon and a client of the same version speak the same API.

Versions follow [semantic versioning](https://semver.org). Before 1.0:

- a minor release, such as 0.2.0, may change the manifest, the daemon
  configuration, `piquelctl`, the HTTP API or the Rust crates in ways that
  break existing users. Its release notes say how to upgrade.
- a patch release, such as 0.1.1, only fixes bugs: upgrading to it needs no
  changes.

The crates build with Rust 1.99 or newer: `rust-version` under
`[workspace.package]`, which the `msrv` CI job checks. Raise it when code
needs a newer Rust; Cargo then prefers dependency versions that support it
when it updates the lockfile. Raising it is a change users notice, so the
release notes say so.

Each release is tagged `v<version>`, such as `v0.1.0`, on a commit of `main`.
A released [migration](architecture/persistence.md#adding-a-migration) is
never edited, since databases that applied it won't run it again.

## What gets published

| Crate | What it is |
| --- | --- |
| `piqueld` | The daemon, with its dashboard and health probe embedded |
| `piquelctl` | The CLI |
| `piqueld-build` | The nested Cargo builds of the daemon's and Docker crate's build scripts, and the store's migration checks |
| `piqueld-client` | The typed Rust client, with its documentation on [docs.rs](https://docs.rs/piqueld-client) |
| `piqueld-config` | The daemon's configuration |
| `piqueld-core` | The contracts the others share |
| `piqueld-docker` | The daemon's Docker boundary, with the health probe embedded |
| `piqueld-probe` | The static health probe `piqueld-docker` embeds |
| `piqueld-store` | The daemon's control-plane state |

`piqueld-ui`, `piqueld-generated` and `xtask` set `publish = false`. Cargo
leaves `piqueld-generated` out of the published `piqueld` and `piquelctl`,
which use it only as a development dependency.

Each crate builds from its package alone, as `cargo install` builds it:

- The store's migrations are in `crates/piqueld-store/migrations`, inside its
  crate, whose build script checks its queries against them.
- `piqueld-docker`'s build script builds the health probe from the
  `piqueld-probe` crate, whose build script exports its directory as
  `DEP_PIQUELD_PROBE_DIR`, with the `probe` profile of
  `crates/piqueld-docker/build/probe.toml`. This works the same from the
  workspace and from crates.io.
- The published daemon can't build the dashboard, so it ships it prebuilt; see
  the [dashboard architecture](architecture/dashboard.md#production-assets).
- `piqueld` and `piquelctl` leave out their tests and examples, which read
  files from across the repository, through `include` in their manifests.

`just publish`, which runs `cargo xtask publish`, builds the dashboard into
`apps/piqueld/dashboard/`, runs `cargo publish --workspace`, which publishes
the crates in dependency order, then removes the dashboard. The `package` job
of the [release checks](validation.md#release-checks) runs it with `--dry-run`
after merges that change what the crates are built from, and nightly: it
packages each crate and builds it from its
package, without uploading anything. Run it yourself after changing a
manifest, a build script, or a file a crate reads at compile time:

```console
just publish --dry-run --allow-dirty
```

## Release binaries

Each GitHub release has the archive the install script,
[`apps/site/install.sh`](https://github.com/sourceorigin-dev/piqueld/blob/main/apps/site/install.sh),
downloads, `piqueld-<version>-x86_64-linux.tar.gz`, and its `SHA256SUMS`. The
archive holds the daemon, with its dashboard, `piquelctl`, their manual pages
from [`man`](https://github.com/sourceorigin-dev/piqueld/tree/main/man), the
systemd unit
[`apps/piqueld/piqueld.service`](https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld/piqueld.service),
and the license. The binaries link musl and OpenSSL statically, so they run on
any x86_64 Linux: the daemon builds OpenSSL from source for musl targets.

Each binary knows its version, and the commit it was built from and when
that commit was made, which `piquelctl status` shows. The dashboard shows the
version and the commit.
`piqueld_core::version` reads them at compile time from `PIQUELD_BUILD_*`
variables: `cargo xtask dist` and the Nix packages set the commit, and
`cargo xtask dist` passes on `PIQUELD_BUILD_CHANNEL`, the channel, and sets a
nightly's version. A build without them, such as
`cargo install` or a development build, knows only its version.

`just dist`, which runs `cargo xtask dist`, builds them into `target/dist`. It
needs `musl-gcc`, from the `musl-tools` package on Debian and Ubuntu, for the
C code of OpenSSL, SQLite and AWS-LC. AWS-LC, rustls's cryptography, also
includes the kernel's headers, which that `musl-gcc` doesn't find until they
are linked next to musl's:

```console
sudo ln -s /usr/include/linux /usr/include/asm-generic /usr/include/x86_64-linux-gnu/asm /usr/include/x86_64-linux-musl/
```

The `install` job of the
[release checks](validation.md#release-checks) runs it after merges that
change what the archive is built from, and nightly, then installs the archive
with the script on the runner, which has
systemd and Docker Engine, and installs it again as an update. The script
reads the archive from `PIQUELD_RELEASE_URL` there, instead of the release.

The release workflow,
[`.github/workflows/release.yml`](https://github.com/sourceorigin-dev/piqueld/blob/main/.github/workflows/release.yml),
runs on each `v<version>` tag but a nightly's. It builds the archive with `cargo xtask dist`,
with `PIQUELD_BUILD_CHANNEL=stable`, and creates the GitHub release with it,
with the [reviewed notes](#release-notes) and the pull requests merged since
the previous stable release. The release is published only once its files are uploaded,
so the script always finds the latest release's archive. Nothing edits a
published release afterwards, so the repository can make releases immutable.
Once the release is published, the workflow also builds a nightly from the
same commit and publishes it, so installations on the nightly channel get the
release too, unless that channel already has that commit or a newer one.

## Channels

An installation follows one of two release channels, and piqueld tells it
when its channel has a newer build:

- **Stable**: the versions a maintainer releases, as below.
- **Nightly**: `main`, built every night, whenever a maintainer asks, and from
  each release's commit. Its version is the next minor version's, with the
  commit's UTC time, such as `0.3.0-nightly.20261125T143012` after 0.2.x, which
  sorts after every 0.2 release and before 0.3.0. Nightlies aren't published
  to crates.io.

The nightly run of the [release checks](validation.md#release-checks), at
00:07 Paris time, publishes the nightly once its checks pass: its `install` job
builds the archive with `cargo xtask dist`, with
`PIQUELD_BUILD_CHANNEL=nightly`, and installs it, then its `nightly` job
publishes that archive as a GitHub prerelease tagged `v<version>`, with [release notes](#release-notes)
since the channel's previous nightly, through
[`.github/actions/nightly`](https://github.com/sourceorigin-dev/piqueld/blob/main/.github/actions/nightly/action.yml).
It skips a commit no newer than the one the channel has, and deletes nightlies
older than two weeks but the newest. GitHub can start a scheduled run hours
late, or drop it, when its runners are busy. Each commit has its own version, so a
day can have several nightlies. A run that failed after publishing its
release keeps it, as published releases don't change, and a later run of the
same commit only moves the channel's pointers. To publish main's latest commit
now, such as after fixing a failed night:

```console
just nightly
```

Each channel has two pointers to its newest build, which the workflow that
publishes a build moves, through
[`.github/actions/channel`](https://github.com/sourceorigin-dev/piqueld/blob/main/.github/actions/channel/action.yml):

- Its **tag**, `stable` or `nightly`, which [NixOS
  flakes](../user/reference/nixos.md#follow-a-channel) follow. Tags, not
  branches: GitHub refuses the workflow's token a branch update whose commits
  change workflows. The token can't move a tag across such commits either,
  so the action deletes the tag and creates it again: if creating it fails,
  the channel has no tag until a run succeeds. They move, so fetch them with
  `git fetch --tags --force`.
- Its **feed**, `stable.json` or `nightly.json` on the orphan `channels`
  branch, such as
  `https://raw.githubusercontent.com/sourceorigin-dev/piqueld/channels/nightly.json`
  (`piqueld_core::version::FEEDS_URL`). `cargo xtask dist` writes it for the
  channel `PIQUELD_BUILD_CHANNEL` names: the build's version, commit, commit
  time and channel, its release page, and its archive's URL, which piqueld
  reads to check for updates. The action adds
  the archive's SHA-256 from the published release's `SHA256SUMS`, so the
  feed names the archive users download even when a rerun rebuilt it, then
  commits the feed, last. A rerun of an older build than the feed names, such
  as of an old release's workflow, moves neither pointer. Feeds live on a branch, not on a release, as a
  release's files can't change once releases are immutable.

Alongside the feed, the channel action publishes `stable-notes.json` or
`nightly-notes.json`. Each lists the channel’s builds newest first, with
each build’s `version` from its feed and `sections` from its GitHub release.
Each section has an optional `heading` and a list of plain-text `changes`;
the count of other fixes is a heading with no changes. A highlight's bold
feature name becomes a label, wrapped lines join their item, and a code
block's lines join it on lines of their own. Below a summary, `changelog`
keeps GitHub’s list of pull requests from the collapsible full changelog.
For releases without a summary, `sections` is that list.
The first run reads earlier feeds from the branch history. It skips deleted
releases. If another lookup fails, rerun the workflow to retry the import
before the channel moves. The notes survive nightly release deletion.

When a check finds a newer build, piqueld reads the notes through that build
and keeps only those newer than the running daemon. It waits up to five
seconds for notes. If they’re missing, stale or slow, the release link
remains available.

The nightlies are prereleases, so the latest release, which the install script
installs, is always a stable one. A channel has neither pointer until its
first build is published: the first nightly after this was set up, and the
first release after 0.1.0.

## Release notes

To preview a summary locally, name the previous tag on that channel. Both
commands read through `HEAD` and print Markdown without publishing anything.

```console
cargo xtask release-notes v0.1.0
cargo xtask release-notes <previous-nightly-tag> --nightly
```

Set `OPENAI_API_KEY` in the releasing shell for stable drafts and local
previews. For automatic nightly highlights, set the Actions secret of the
same name on the repository. To turn generation off, unset the variable
or remove the secret. When enabled, the generator sends commit subjects
and up to 500 characters from each squash commit's description to the
OpenAI Responses API. For marked breaking changes it sends up to 4,000
characters, starting with explicit upgrade notices even when they follow
the checklist, and up to 500 more from a breaking-change footer.

- A nightly gets up to seven highlights. Its range starts at the last
  stable release if the previous nightly is missing.
- A stable draft starts from the previous stable release. The generator
  extracts features and fixes in batches of 100 commits, then combines
  related changes across batches. It picks up to five highlights and
  groups features and notable fixes by area, without a limit per area.

Both keep upgrade instructions visible. Mark a breaking change with `!`
before the colon or a `BREAKING CHANGE:` or `BREAKING-CHANGE:` footer.
The generator also recognizes **Breaking change** and **Upgrade note**
headings (singular or plural), and bold labels starting with **Breaking**,
**Upgrade note:** or **Upgrade impact:**. If it omits a marked commit,
the upgrade notes show its subject and point to the pull request for
details when its number is available.

The count of other fixes and performance
improvements comes from `fix` and `perf` commits the notes don't cover.

If generation fails or the key is absent, the draft keeps any marked
breaking changes. With no summary, GitHub shows its usual list of merged
pull requests. With a summary, expand **Full changelog** to see that list.
The workflow builds it from the actual release commit at publication.

## Set up publishing

Do this once, on the machine you release from:

1. On crates.io, open **Account Settings**, then **API Tokens**, and create a
   token with the `publish-new` and `publish-update` scopes, limited to the
   crates `piqueld*` and `piquelctl`.
2. Save it for Cargo:

   ```console
   cargo login
   ```

You also need the Rust toolchain of `rust-toolchain.toml` with its targets,
and the [GitHub CLI](https://cli.github.com) signed in to the repository.

## Release a version

From `main`, with a clean working tree:

```console
git switch main && git pull
just release
```

That releases the next minor version, such as 0.3.0 after 0.2.x, the version
the nightlies already name. Name another version, such as a patch release,
with `just release 0.2.1`. When `main` already has a version that isn't
released, a bare `just release` releases that one. To see what it would do
first, run `just release --dry-run`, which packages and builds each crate
without uploading it, and prints the other steps.

It runs every step, skipping each it finds done, so after a failure before
publishing, fix the cause and run the same command again (see
[Troubleshooting](#troubleshooting) for later ones):

1. Unless `main` has the version, it opens a pull request from
   `release/v<version>` that sets it: `version` under `[workspace.package]` and
   under each internal dependency in the root `Cargo.toml`, `Cargo.lock`, and
   the footer of
   [`apps/site/index.html`](https://github.com/sourceorigin-dev/piqueld/blob/main/apps/site/index.html),
   which <https://piqueld.dev> shows, with the month. The Nix packages read the
   version from `Cargo.toml`.
2. Review `releases/v<version>.md` in the draft pull request. Edit it on
   that branch to cover any missing changes, especially upgrade steps.
   Check each step against the previous stable release. Leave out steps
   that only apply to users of intervening nightlies.
   The first line records the commit the draft covers. Fetch `main` and
   check for later changes with the command in the pull request. If a
   breaking change landed, add any steps needed to upgrade from the
   previous stable release. Replace the commit on the first line with
   the full SHA from `git rev-parse origin/main` even if the change
   affects only nightlies.
   Mark the pull request **Ready for review** when the notes can ship.
   `just release` then queues it, waits for it to merge and pulls the merge
   commit. If the command stops or its three-hour review wait expires,
   rerun it with the same version. It reuses the pull request and your edits.
   If a marked breaking change lands after review, `just release` stops
   before publishing any crates. In a follow-up pull request, update the
   first line and add any steps needed to upgrade from the previous stable
   release. If only nightlies are affected, update just the first line. Keep
   [breaking-change markers](#release-notes) out of the pull request title
   and description, or the check will flag the correction itself. Once it
   merges, pull `main` and rerun the command.
3. It waits for the [release checks](validation.md#release-checks) on that
   commit to pass: the run that pushing the version started, or one it starts
   when there is none, unless one passed there already. If `main` moves on
   before they pass, which cancels them, it stops: pull and run it again to
   release `main`'s latest commit.
4. It publishes the crates in dependency order, which takes several minutes,
   tags the commit `v<version>`, and pushes the tag. Last, it closes the
   GitHub milestone of the minor version, such as `v0.2` for 0.2.0. A patch
   release finds it already closed.

The tag starts the
[release workflow](https://github.com/sourceorigin-dev/piqueld/actions/workflows/release.yml),
which builds the release binaries and creates the GitHub release, in about as
long as the `install` job of the release checks. It then makes the version the
stable [channel's](#channels) newest build. If that last step fails, rerun the
workflow: it keeps the published release and only moves the channel's
pointers. The workflow takes the reviewed notes from the tagged commit.

## Check that it works

The crates' pages on crates.io list the new version. On a machine with Rust,
install it:

```console
cargo install --locked piquelctl
piquelctl --version
```

docs.rs builds the new `piqueld-client` documentation within a few minutes.

The GitHub release lists the archive and `SHA256SUMS`. The release workflow
also attests their build provenance, so anyone can check, on their own
machine, that `release.yml` built a downloaded archive from the release's tag:

```console
gh release download v<version> -R sourceorigin-dev/piqueld -p 'piqueld-<version>-x86_64-linux.tar.gz'
gh attestation verify piqueld-<version>-x86_64-linux.tar.gz --repo sourceorigin-dev/piqueld \
  --signer-workflow sourceorigin-dev/piqueld/.github/workflows/release.yml \
  --source-ref refs/tags/v<version>
```

On a disposable Linux
host with systemd and Docker Engine, the install script installs the new
version. On a host that already runs piqueld, it replaces the service's unit
and restarts the daemon, so keep your changes to the unit in a drop-in:

```console
curl -fsSL https://piqueld.dev/install.sh | sh
piquelctl --version
```

## Troubleshooting

- **Publishing fails partway.** The crates published before the failure stay
  published, and crates.io refuses to publish a version twice, so
  `just release` can't run again. Fix the cause, publish the remaining crates
  with `--exclude` for each one already published, then tag the commit and
  push the tag, which starts the release workflow. Then close the milestone
  on GitHub:

  ```console
  just publish --exclude piqueld-probe --exclude piqueld-core
  git tag --annotate v0.2.0 --message "piqueld 0.2.0"
  git push origin v0.2.0
  ```

- **Tagging fails.** The crates are published. Run the `git` command that
  failed again, then the ones above that come after it, and close the
  milestone on GitHub.
- **The release workflow fails.** The crates are published and the tag is
  pushed, but the GitHub release doesn't exist yet, so the install script
  still installs the previous one. If it failed for a passing reason, such as
  a network error, re-run it from its page on GitHub. A re-run uses the
  workflow and code of the tag, so any other failure needs a fix, then a new
  patch release.

- **A published version is broken.** A version can't be replaced. Yank it
  with `cargo yank --version 0.2.0 <crate>` for each crate, so new installs
  skip it, and release a fixed patch version.
