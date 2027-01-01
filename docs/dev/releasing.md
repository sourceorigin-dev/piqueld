# Releasing piqueld

For a stable release, check the [version](#versions), prepare
[publishing access](#set-up-publishing), then [release from the checkout
root](#release-a-version). For a failed nightly, start with the
[channel pointers](#channels). A channel update alone doesn't deploy
the docs site. The next site build from `main` picks up the new stable
edition. [Check the published book](publishing.md#check-the-published-editions)
after deployment.

## Versions

Every crate and the TypeScript client share the workspace version,
`version` under `[workspace.package]` in the root `Cargo.toml`. A daemon
and a client of the same version speak the same API.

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

Run this before merging a packaging change. It builds from what users
will download, catching inputs that exist only in the checkout.

```console
just publish --dry-run --allow-dirty
```

A workspace build can pass while a packaged crate fails. Check the
store's embedded migrations and the Docker crate's probe build. The
daemon ships a [prebuilt dashboard](architecture/dashboard.md#production-assets)
because its UI crate isn't published. See `tools/xtask/src/publish.rs`
for how the bundle gets into the package.

## TypeScript client

From the checkout root, check the generated API and dry-run the release.

```console
just setup-typescript
just openapi-check
just client-pack
```

`just client-pack` builds the [client](https://github.com/sourceorigin-dev/piqueld/tree/main/packages/piqueld-client)
as JavaScript and declarations, checks the contents of `target/npm/client.tgz`
and installs it outside the workspace. It checks the types and runs the
request and path tests there, then runs `npm publish --dry-run` offline.
The install needs read access to npm. Pull requests run this through
`just ts-check` in the TypeScript job.

The stable tag workflow builds the same tarball from the tagged commit.
After the GitHub release reaches the stable channel, the **Publish TypeScript
client** job publishes it if the repository variable `NPM_PUBLISH` is
`true`. A separate job installs the exact version from npm, checks its
integrity against the tarball and repeats the consumer tests. Nightlies
never publish an npm package.

### First publication

Keep `NPM_PUBLISH` unset until you complete these steps.

1. Have the project owner confirm control of the npm scope `@piqueld` and
   the publishing account's write access. Check `npm whoami` and membership
   in the scope on npm. Check `npm view @piqueld/client`. A 404 says
   nothing about who controls the scope. If the package exists, check
   `npm owner ls @piqueld/client` with the owner. Resolve any discrepancy
   before continuing.
2. Confirm [PQD-379](https://linear.app/sourceorigin/issue/PQD-379) is fixed
   in the stable tag. Verify the packed client escapes backslashes and
   rejects empty, `.` and `..` path parameters before sending a request.
3. Once the stable channel points to the tag, download that run's
   **npm-client** artifact from **Pack TypeScript client**. Extract
   `client.tgz` into `target/npm/` in a clean checkout of the tag. Check
   the digest and contents there.

   ```console
   openssl dgst -sha512 -binary target/npm/client.tgz | openssl base64 -A
   npm publish --dry-run --access public target/npm/client.tgz
   ```

   The digest must match the part after `sha512-` in the job log.

4. Get the project owner's explicit approval for that name, version and
   digest. **Publication is public and the version cannot be replaced.**
   For a new package only, an authorized maintainer publishes the reviewed
   tarball with two-factor authentication.

   ```console
   npm publish --access public --ignore-scripts target/npm/client.tgz
   ```

5. Run `node packages/piqueld-client/release/verify.ts` from that checkout.
   Check the package owners again.
6. Protect the GitHub environment `npm` for stable release tags. In the npm
   package settings, add a [trusted publisher](https://docs.npmjs.com/trusted-publishers/)
   for GitHub Actions, owner `sourceorigin-dev`, repository `piqueld`,
   workflow `release.yml`, environment `npm`. Allow `npm publish`. The job
   uses a GitHub-hosted runner, Node.js 24 and npm 11.5.1 or later with
   OIDC. It needs no npm token.
7. Set the GitHub repository variable `NPM_PUBLISH` to `true` for subsequent
   stable releases.

## Release binaries

`just dist` builds the static Linux archive and checksums in `target/dist`.
For a clean install and update test, run the
[release checks](validation.md#release-checks) on your branch.
The archive includes the CLI, daemon with dashboard, manual pages,
systemd units and license. The release workflow also builds `piqueld.pp`
in Fedora 45 and sets `PIQUELD_SELINUX_POLICY` to its path for `just dist`.
This includes the module in the same archive and checksum as the daemon.
For a local archive with the module, set that variable to the path of a
[local build](../user/getting-started/selinux.md#install-by-hand).

Changing the policy requires a new approval on existing hosts. Review the
grant and label changes in `apps/piqueld/selinux`. From there, run
`cat piqueld.te piqueld.fc | sha256sum` and update the fingerprint in
`selinux.conf`. The release workflow checks it before building the module.

Before running `just dist` on Debian or Ubuntu, install `musl-tools`
and make the kernel headers available to `musl-gcc`. Follow
[the musl setup](https://github.com/sourceorigin-dev/piqueld/blob/main/.github/actions/dist/action.yml)
for the include paths AWS-LC needs.

A stable tag starts [the release workflow](https://github.com/sourceorigin-dev/piqueld/blob/main/.github/workflows/release.yml).
It uploads assets before publishing the release, then publishes a nightly
from the same commit. A published release is immutable. If a later
step fails, repair publication without replacing the archive.

## Channels

Stable follows maintainer releases. Nightly builds from `main` use the
next minor version and a UTC commit timestamp. They are prereleases,
so the installer still selects a stable release by default. Nightlies
don't publish crates.

If a scheduled build was missed, a maintainer can run `just nightly`
from the repository root to publish the latest `main` after checks pass.
A rerun can finish moving the channel after a release was published.
An older build can't move the channel backwards.

If Nix and the updater disagree, check both outputs of the
[channel action](https://github.com/sourceorigin-dev/piqueld/blob/main/.github/actions/channel/action.yml).

1. [NixOS flakes](../user/reference/nixos.md#follow-a-channel) follow
   the moving `stable` or `nightly` tag. The workflow token can't move
   it across some workflow changes, so the action deletes and recreates
   the tag. A failed recreation can temporarily leave it missing.
2. The updater reads `stable.json` or `nightly.json` on the `channels`
   branch. The action uses the published archive's checksum and commits
   the feed last. A rebuild needn't reproduce the published bytes.

The matching `*-notes.json` contains the channel history, newest first.
That history can outlive a nightly release. The documentation build
compares the newest stable entry with the stable feed and checks the
tags. For a missing book, [check the site build](publishing.md#check-the-published-editions)
after the channel moves.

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
long as the `release archive` job of the release checks. It then makes the version the
stable [channel's](#channels) newest build. If that last step fails, rerun the
workflow: it keeps the published release and only moves the channel's
pointers. The workflow takes the reviewed notes from the tagged commit.

## Check that it works

The next site build after the stable channel updates publishes the new
release as the default. [Check the published editions](publishing.md#check-the-published-editions)
after that deployment.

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

- **The npm job fails after the GitHub release.** Re-run the failed jobs
  on the original tag. The job checks the exact version's `dist.integrity`
  against the tarball's SHA-512 digest. It skips an identical upload and
  fails on a mismatch. Investigate the artifact and package ownership
  before releasing a corrected version. Never replace an existing version.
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
