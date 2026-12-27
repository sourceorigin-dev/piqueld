# piqueld

A pure Rust infrastructure control plane for a single-node Docker Swarm: the
`piqueld` daemon, the `piquelctl` CLI, and the Leptos dashboard. See
`docs/README.md` for the documentation index.

## Glossary

The user guide's [concepts](docs/user/introduction.md#concepts) define the
terms; the easiest to mix up:

- **Environment**: a running copy of an application (`production`,
  `staging`), and the unit piqueld deploys. A **preview** is a short-lived
  environment for a branch or local changes.
- **Service**: a manifest service, run as one Swarm service per environment.
  A **job**, declared under `spec.jobs`, runs a command to completion before
  a rollout, as a Swarm job service.
- **Deployment**: one version deployed to an environment. Its **release** is
  what it ran, down to the images, which promotion reuses. An **operation** is
  the daemon's record of work on an environment (`apply`, `refresh`,
  `delete`).
- **Route**: an HTTPS address whose destination is a service or a redirect.
  A notification **destination** is unrelated: an installation-wide webhook.
- **Link**: a private network connection from one application's services to
  a service another application exports, not a URL.
- **Host operator**: root or the daemon's own user, whom `piquelctl` over the
  daemon's socket acts as without signing in.
- **Instance**: a running daemon; a development instance is the one
  `just dev` runs for a worktree.

## Crates

- `piqueld` (`apps/piqueld`): the daemon, the binary and the embedded dashboard.
- `piquelctl` (`apps/piquelctl`) and `piqueld-ui` (`apps/piqueld-ui`): the CLI
  and the Leptos dashboard. `apps/piqueld-mobile` is the Expo app, in TypeScript.
- `piqueld-core`: manifest, API and domain contracts, with no I/O.
- `piqueld-client`: typed HTTP client, with the generated endpoint bindings.
- `piqueld-config`: configuration, DNS provider accounts and state directories.
- `piqueld-store`: SQLite state, command acceptance and secret encryption.
- `piqueld-docker`: the Docker Engine and Swarm boundary, with a fake engine.
- `piqueld-probe`: the static in-container health probe.
- `piqueld-relay` (`apps/piqueld-relay`): the optional push relay.
- `piqueld-build`: nested Cargo builds for build scripts.
- `piqueld-generated`: writes the files `just generate` produces.
- `xtask` (`tools/xtask`): development tasks, run as `cargo xtask`.

Boundaries between them: `docs/dev/architecture/dependency-flow.md`.

## Hazards

This machine runs more than your worktree. Each hazard says why, so you can
recognise a case the list doesn't name.

- **The host's Docker Engine is shared**: it holds every worktree's engine
  (`piqueld-dev-*`) and other agents' containers, and on the server, the
  production piqueld that serves piqueld.dev. Never run `docker` against the
  default socket or context: pass `-H unix://<docker socket>`, the socket
  under `/tmp/piqueld-dev-<uid>/` that `just dev status` prints, which no
  `DOCKER_HOST` or `DOCKER_CONTEXT` overrides. `just dev`, `just docker-test`
  and the Playwright recipes use the host engine only for containers and
  images of their own. `just daemon` and `just daemon-embedded` run a piqueld
  on the engine its configuration names, the host's by default and in
  `examples/piqueld.toml`: use `just dev`.
- **Bare `piquelctl`, and `just run`, reach a real piqueld**: the default
  profile with your saved logins, which on the owner's machines is
  production, else the host daemon's socket. Use `just ctl`, which targets
  your instance.
- **`just dev clean` deletes your instance's data, engine and images**, which
  take minutes to rebuild. Run it only when asked.
- **Staging and production piqueld, tailnet node approvals, and credentials**
  (tokens, auth keys, passkeys, `~/.config/piqueld`) are the owner's. Agents
  must not operate the owner's live piqueld instances without explicit
  permission. Don't deploy to them, approve nodes, or create, read or move
  credentials unless asked. Test on a disposable instance with `just dev`.
- **Stop only a process you started**, by the PID you captured, or the one
  listening on your own instance's port. Never kill by name or pattern
  (`pkill -f`, `killall`): your own agent process has this worktree's path in
  its arguments, and other worktrees run `piqueld`, `cargo` and `just` too.

## Conventions

Follow [sourceorigin-standard](https://crates.io/crates/sourceorigin-standard),
as `standard.toml` applies it. `just standard` checks its rules, the crate
boundaries and stable strings among them (the `standard` skill says what to do
on a failure), and `just lint` its Clippy and Dylint lints. Nobody edits the
`standard`, `cleanup`, `docs` and `review-pass` skills here: they sync from it.

Read a dependency's real source in `~/.cargo/registry/src`, at the version in
`Cargo.lock`, rather than trusting memory of a fast-moving crate's API, such as
Leptos, axum or Progenitor. Breaking a hazard, or a rule beyond your branch
(merging, CI, issues), needs the owner's sign-off; for any other, name the rule
and why when you hand back.

Installed builds must still update: never change a migration on `main`, migrate
stored data, and mark breaking configuration changes, with upgrade steps. A
patch release needs none. Keep what builds use of each other in an update or
rollback compatible, such as `check-config`, `restore-compatible`,
`schema-version`, and the system and update status APIs. All else may break.

## Validation

While iterating, run only the changed crate's checks, such as
`just test --package <crate>` and `just lint --package <crate>`.
`just check-changed` (or `just` alone) runs CI's quick checks for what changed
since the merge base with `origin/main`, uncommitted files included, and names
the slow ones it leaves to CI. `just validate` runs every local check on the
whole workspace (`docs/dev/validation.md` lists them; `just fmt` formats): run
it for a workspace-wide change or when asked. If a step cannot run, report the
exact command and why. Under load, the `fake_docker` timing tests and
Playwright's `branches.spec.ts` flake: rerun one once before calling it a
failure. T3 Code runs `just setup-worktree` in a new worktree; run it yourself
if there is no `piqueld.local.toml` or build yet.

The `piqueld-dev` skill runs this worktree's isolated development instance
(`just dev`, `docs/dev/development.md`), to test changes in the CLI and browser.

## Issues

Issues live in Linear (`PQD` team, `sourceorigin` workspace, which also holds
`sourceorigin-dev/infra`): use the Linear MCP server. New issues go to Triage
with a Type label (Feature, Bug, Task, Security or Epic) and a title following
the commit convention below. GitHub issues are only for outside reports, which
Linear copies into Triage: never triage or close them on GitHub.

## Commits & Pull Requests

Titles follow the `feat(server): add docker swarm reconciliation` convention.
Keep pull requests small and focused: one change a reviewer can read in one
sitting. Split refactors from behaviour changes, and stack dependent pull
requests. A pull request names its Linear issue in the description: `Fixes PQD-123`
closes the issue when it merges, and `Part of PQD-123` only links it.

Open pull requests as drafts and mark them ready for review once the work is
done: drafts run only the quick CI jobs, and ready runs the slow ones (Docker,
Playwright, macOS), which must pass before merging. Release builds run after
merging; "Release checks" in `docs/dev/validation.md` says when to run them on
a branch. `main` merges through a merge queue: `gh pr merge` adds a pull request
to it, and the queue reruns CI on the latest main. Never merge with `--admin`.
`docs/dev/releasing.md` describes releases.

## Surfaces

A feature reaches every surface it applies to (dashboard, CLI, manifest,
HTTP API, daemon configuration, documentation). Before handing it back, walk
`docs/dev/surfaces.md` and say which entries applied.

## Documentation

`docs/` is an mdBook: a user guide (`docs/user`) and a developer guide
(`docs/dev`). Update it in the same pull request as the change, following
`docs/dev/documentation.md` and the `docs` skill, and run `just docs`.
