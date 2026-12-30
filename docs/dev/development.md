# Development instances

`just dev` runs an isolated piqueld for the current worktree: its own
configuration, data, Unix socket, localhost port, and Docker engine. Any
number of worktrees can run one at once. None of them touches another
instance's state, and each uses the host's Docker Engine only for its own
engine's container and volume.

## Check which instance you're using

Run these from the worktree you plan to change.

```console
just dev status
just dev start
just ctl status
```

On a checkout without `piqueld.local.toml`, start with `just dev start`
to create the configuration. If the instance is running, skip startup. After editing
the daemon or dashboard, use `just dev wait` before checking the result.
Open the URL it prints. A different worktree can be serving an older
build at the same time.

Use `just ctl` for every operation on this instance. Bare `piquelctl` or
`just run` can reach a real installation. For a first exercise, follow the
[worktree deployment](quickstart.md).

## Start

Run `just dev` in the foreground to rebuild and restart on save, or
`just dev start` in the background. Data and sessions survive a
restart. Start an unfinished sign-in again after a rebuild.

`piqueld.local.toml` belongs to this worktree. If the watcher reports
an old shared runtime path, save any local edits before replacing the
file. Run `just dev stop`, then `just dev config --force`. Check the
new directories and socket before restarting.

## Browser

Open `<public_url>/dashboard/`, as printed by `just dev start` and
`just dev status`. `public_url` is `http://<instance>.localhost:<port>`, and
passkeys and browser sign-in only work there.

Browsers resolve every `*.localhost` name to the local machine and allow
passkeys on it over HTTP. Use the instance's host, not `localhost` or
`127.0.0.1`: browsers send a host's cookies to all its ports, so on a shared
host every instance would receive the others' session cookies.

### From another machine

When the instance runs on another machine, such as a T3 Code environment over
SSH, forward its port to your own:

1. In the T3 Code desktop app, turn on forwarding for the instance's port in
   the thread's Servers list, or open **Forwarded ports** from the command
   palette and enter the port.
2. Open the same `http://<instance>.localhost:<port>/dashboard/` on your
   machine.

The forward listens on your machine's loopback and relays each connection to
the instance, so the address your browser uses is still `public_url`. Without
T3 Code, `ssh -L <port>:localhost:<port> <host>` does the same.

The forward must keep the instance's port. When something on your machine,
such as an instance of your own, already uses it, T3 Code forwards another
port instead, and sign-in fails there because the address no longer matches
`public_url`. Free the port, or give the instance another one: change
`server.port` and the port in `auth.public_url` in `piqueld.local.toml`.

The daemon runs as your user, so `just ctl` acts as the
[host operator](../user/accounts/recovery.md#the-host-operator) without signing in
(unless `PIQUELD_TOKEN` or a saved login selects an account), and
`just ctl sign-in-link` prints a one-time link that signs the browser in the
same way, even on a new instance. The link works once within 10 minutes; the
session lasts 12 hours and survives restarts. Only features that need an
account, such as passkeys, tokens, and invitations, need one: open the setup
link from `just ctl setup` and register its passkey.

## Tailnet features

Instances are only on localhost. To try a feature that needs the daemon's
[tailnet node](../user/reference/configuration.md#tailnet-node), such as
tailnet-bound tokens, give the instance a node of its own in
`piqueld.local.toml`, and remove `auth.public_url` so it becomes the node's
HTTPS URL:

```toml
[tailscale]
enabled = true
hostname = "piqueld-dev-<instance>"
```

The daemon then starts its own `tailscaled`, with its state in the instance's
data directory. While the first start waits for login, open another terminal
in the worktree with the same `CARGO_TARGET_DIR` as `just dev` and run

```console
"${CARGO_TARGET_DIR:-target}/debug/piqueld" --config piqueld.local.toml tailnet-login-url
```

Open the printed link. `just dev start` reports ready after login.
To log in without approval, set `auth_key_file`
to the absolute path of a file holding an auth key. `tailscale` and
`tailscaled` must be on `PATH`, and the tailnet needs MagicDNS and HTTPS
certificates.

## Docker

Each instance runs a private Docker-in-Docker engine in the privileged
container `piqueld-dev-<instance>`, listening on
`<runtime_dir>/docker/docker.sock`. Its images, Swarm, and services persist in
a volume of the same name across restarts. Like the
[Docker test suites'](validation.md#docker-test-suites) engines, it pulls
Docker Hub images through `mirror.gcr.io`, whose tags can lag Docker Hub's.
Inspect it with:

```console
docker -H unix:///tmp/piqueld-dev-<uid>/<instance>/docker/docker.sock service ls
```

Use the Docker socket from `just dev status` in place of the example
path. Keep `-H` even if you have a default context. Pointing
`docker.socket` at the host engine disables the instance's private engine
and puts other workloads on that machine in reach.

## Commands

Use `just dev wait` after saving an edit. It waits for the build that
includes the edit and reports a compilation or startup failure.
`just dev stop` stops the daemon and watcher and keeps the engine.

**Data loss:** `just dev clean` also deletes this instance's data, engine
and images. Avoid it for a normal restart. `just dev prune` removes
instances whose worktrees no longer exist.

## Worktree setup

T3 Code runs `just setup-worktree` when it creates a worktree. Run it
yourself from the repository root for a worktree you created by hand.
It runs `just dev config`, then builds the workspace on Linux. On macOS
it runs the same configuration step and builds only the
[CLI](../user/reference/cli.md#macos-support) in debug mode.

The build runs at low priority (`nice -n 10`) on half the available CPUs
unless you set Cargo's `build.jobs` or `CARGO_BUILD_JOBS`.

## Logs

The runtime directory keeps:

- `output.log`: the latest build's output, followed by the daemon's errors.
- `daemon.log`: the daemon's logs as JSON lines, from `piqueld --log-file`, e.g.
  `grep '"level":"ERROR"'`. It keeps every run; `just dev clean` removes it.
- `dev.log`: the terminal output of an instance started with `just dev start`.

The terminal keeps the daemon's usual human-readable output.

## Implementation

`just dev`, `just docker-test`, and `just test-playwright` run
Rust tasks from `tools/xtask`: `cargo xtask --help` lists them. They talk to
Docker through its API, so they need no Docker CLI beyond resolving the current
context.
