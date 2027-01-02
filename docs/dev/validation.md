# Automated validation

Pick the smallest check that can fail for your edit. Run it at the
checkout root, then [check the whole change](#checking-a-change).

| Change | While editing |
| --- | --- |
| Book page, links or theme | `just docs` and inspect the [rendered page](documentation.md#building-and-checking) |
| Rust behavior | Choose a [contract suite](contract-coverage.md) and run `just test --package <crate> <filter>` |
| Rust types or dependencies | `just lint --package <crate>` |
| Dashboard | `just ui-check` and try the [worktree build](development.md#browser) |
| Wire contract | `just generate`, inspect the diff, then `just openapi-check` and `just ts-check` |
| Mobile app | `just ts-check`, [`just mobile test-daemon`](mobile.md#test-the-client-against-disposable-daemons), `just mobile bundle` and [test a standalone Release](mobile.md#test-a-standalone-release) |
| Engine behavior | Choose a [Docker suite](#docker-test-suites) |
| Flake or NixOS modules | `just nix-check`, then the affected [release check](#release-checks) |

## Checking a change

```console
just check-changed
```

This includes uncommitted changes since the merge base with
`origin/main`. For a stacked branch, pass its actual base to check only
that layer, for example `just check-changed origin/feature`.

Read the summary. A skipped job didn't match the change. A job marked
`left to CI` matched but didn't run locally. Run it yourself when the
change risks breaking it. For a workspace-wide change run
`just setup-playwright` once, then `just validate`. Docker integration
runs separately.

## How CI chooses jobs

Look up the changed path in `.github/filters.yml` and follow its output
in `.github/workflows/ci.yml`. Keep `tools/xtask/src/check_changed/ci.rs`
in sync when changing filters or jobs.

A draft can pass before Docker,
Playwright or macOS runs. Marking it ready starts the applicable slow
checks. The merge queue tests the combined change against the latest
base and leaves macOS out of that run.

For the iOS app, client, generated contract and workflow inputs in
`mobile`, Linux checks the bundle and a ready PR runs `SampleTests` on
macOS. The required `ci` check rejects a missing simulator run when
selected. A manual CI run, the nightly release checks and stable tags
run [all iOS suites](mobile.md#test-a-standalone-release). The release
workflows wait for them before publishing. Each run uses one macOS job.
The build and tests have 45 minutes for all suites or 30 minutes for a
named suite such as `SampleTests`. The job allows five additional minutes
for setup and diagnostics.

### CI workflow details

If the `ci` summary fails, open the first failed job on the current
commit. New pushes can cancel older runs. In the merge queue, a failed
job can also cancel its siblings. Reproduce the failing job's recipe
before investigating the cancellations.

### Pull request checks

For a failure under `standard / pr-checks`, check the PR metadata
against `.github/pull_request_template.md` and `[pr-checks]` in
`standard.toml` on the **base** branch. The workflow runs from there.
Explain a new workspace dependency under `## Dependencies`. An owner
exception needs the `approved-exception` label after the latest push.

## Recipe notes

- Workspace feature unification can hide a missing dependency feature.
  If a package fails alone, reproduce with `just lint --package <crate>`.
  For Dylint, use the toolchain and components pinned in the CI workflow.
- Host builds exclude browser-only code. `just check-wasm` compiles the
  browser transport tests. `just test-wasm` runs them with a WebDriver
  and `wasm-bindgen-test-runner` (included in `nix develop` on Linux).
- `just nix-check` evaluates the flake's packages, shells and NixOS modules
  without building them. It misses mistakes in settings no VM test uses,
  and whatever only a build or a running machine shows.
- `just openapi-check` checks freshness without rewriting files.
  `just generate` updates them. Both need the
  [TypeScript workspace](typescript.md#before-you-start).

## Docker test suites

Run from the worktree on a machine that can start a privileged
Docker-in-Docker container. The recipes create an isolated engine. Never
aim test commands at the host's default socket.

| What the fake engine can't prove | Command |
| --- | --- |
| Caddy routing, TLS and renewal | `just docker-test ingress` |
| Swarm tasks, mounts and builds | `just docker-test engine` |
| Differences in image reporting with the containerd store | `just docker-test engine --store containerd` |

Run `just docker-test` for both suites with the default store. For a
difference between the fake and real engines, add a shared scenario in
`apps/piqueld/tests/support/docker_contract.rs`.

## Release checks

For a change to packaging, a build script, a manifest, the flake or
installer, run the affected check **before merging**. The regular PR
jobs don't build every release artifact.

| Change | Local check |
| --- | --- |
| Embedded binaries | `nix build` |
| Daemon module and database rollback | `nix build .#checks.x86_64-linux.piqueld` |
| Managed updates | `nix build .#checks.x86_64-linux.piqueld-managed` |
| Builder or registry modules | `nix build .#checks.x86_64-linux.piqueld-builder` |
| Crate packaging | `just publish --dry-run` |
| Static release archive | `just dist` |

For the full install exercise or a clean runner, use
[Release checks](https://github.com/sourceorigin-dev/piqueld/blob/main/.github/workflows/release-checks.yml)
on the branch from Actions. With repository write access you can also run
`gh workflow run release-checks.yml --ref <branch>`. Add `-f nightly=true`
to exercise the nightly build. It publishes only from `main`. Check the run for the release
commit before [publishing a version](releasing.md#release-a-version).

Release checks build the archive once. A disposable Fedora 45 guest tests
it with SELinux enforcing in parallel with the usual install job. The Fedora
test runs on nightlies and when the installer, systemd units, SELinux
files, daemon commands, updater, archive builder or release checks workflow
change. Pushes to `main` and manual runs compare against the last successful
push to `main` so a cancelled run cannot hide a change. If that commit is
unavailable, the test runs. Both jobs must pass before this workflow
publishes a nightly. [Stable tags](releasing.md#release-a-version) publish
a nightly through a separate workflow.

To run the Fedora test locally after building the release with its policy,
run `bash apps/piqueld/selinux/test-vm.sh` with KVM access, QEMU for x86
and `genisoimage`. The guest installs Docker, checks the unattended
install without `HOME`, applies the policy and confirms a change in the
approved rules stops an update. It verifies the service and socket
permissions after a reinstall, update and rollback. An unreachable dashboard
must produce a warning and leave the new build running. The test removes
the policy and checks the executable label. The guest sees only the read-only release
directory. The script verifies the cached image in `target/fedora-cloud`
before each boot and discards the guest's changes at shutdown.

## Test coverage

`just coverage` writes `target/llvm-cov/html/index.html`. Use it to
find native code the tests missed. A line covered by a fake-engine
test can still need a real Swarm scenario. Browser and Docker integration
runs are outside this report.
