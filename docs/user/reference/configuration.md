# Configuration

`piqueld` reads `/etc/piqueld/config.toml` when no option is supplied. An
explicit file is selected with:

```console
piqueld --config /path/to/config.toml
```

[Configuration file settings](configuration-settings.md) lists every
setting with its type and default.

Daemon settings, the installation's policy, such as how long history is kept
and how many previews may exist, usually change from the dashboard or
`piquelctl settings`, without a restart (see
[changing daemon settings](../operations/settings.md)).
[Daemon settings](daemon-settings.md) lists them. This file can pin one
instead, in its `[settings]` table, under the setting's section:

```toml
[settings.retention]
audit_days = 730

[settings.previews]
max_total = 50
```

A setting pinned here can't be changed from the dashboard, `piquelctl` or the
API until you remove it from the file and restart the daemon. To pin a
setting that allows no limit, such as `auth.max_token_days`, to none, write
`"none"`: TOML has no null. Loading the file checks each value as the API
checks a change: an unknown section or setting, a value the setting doesn't
take, fails `piqueld check-config` and startup, naming the setting. A setting
that only applies with something the API can also connect, such as
`build.unavailable`, which needs a build machine, may be pinned without it.

Check a file without starting the daemon:

```console
piqueld check-config --config /path/to/config.toml
```

It applies the same parsing and validation as startup and exits nonzero with a
diagnostic on the first problem. It touches nothing on the host: no state,
sockets, Docker, or network. Credential files are only located, not read, so it
runs where they are absent, such as a Nix build: relative `_file` paths are
accepted without `$CREDENTIALS_DIRECTORY`, and their contents (readable regular files,
non-empty, a valid tunnel credentials file or webhook URL) are checked at
startup.

`--log-file <path>` also appends the daemon's logs to a file as JSON lines,
created with mode `0600`. Standard output keeps its format: plain text on a
terminal or the systemd journal, JSON elsewhere.

`RUST_LOG` filters the daemon's logs, such as `RUST_LOG=piqueld=debug`.
Unset or empty, the daemon logs at `info`. A filter that doesn't parse stops
the daemon from starting, and the error says which value and why.
`piqueld check-config` doesn't check it.

The daemon serves its API and dashboard even while Docker is down, not yet
started (its socket missing), or not a Swarm manager. Reconciliation, image
cleanup and ingress start once Docker answers
as its Swarm's only manager, retried with backoff up to 10 seconds apart and
journaled as an `ensure_swarm` action. Until then requested deployments wait.
Readiness probes Docker and Swarm directly, so once they recover it can report
ready up to 10 seconds before deployments resume.

SIGINT or SIGTERM stops the daemon gracefully: open connections get 10
seconds, and every task one minute, before it exits anyway. A second signal
exits at once.

An explicitly supplied file must exist and pass validation; a missing or
invalid file is an error with its path included in the diagnostic. If the
production default file is absent, the daemon uses its validated built-in
defaults and explains how to select the repository's complete development
example with `--config examples/piqueld.toml`. The development example
keeps its state in `/tmp/piqueld-dev`, with its Unix API socket at
`/tmp/piqueld-dev-run/piqueld.sock`.

The daemon keeps persistent state in a private data directory: the embedded
database (`piqueld.db`) and future user data. Missing data-directory components
are created with mode `0700`; existing components are never chmodded.

The Unix API socket is separate, at `<runtime_dir>/piqueld.sock`. It is always
`0660`, owned by the daemon's user and effective group. Group membership allows
connections; account authentication is also required, except for root and the
daemon's own user, who act as the
[host operator](../accounts/recovery.md#the-host-operator).

The service manager or installer must create the runtime directory before
startup. Use daemon ownership and mode `0750` for group access, or `0700` for
private development. Group-readable/traversable runtime directories must use
the daemon's effective group. Group write and all access by others are rejected.
Both paths reject symlinks and ancestors vulnerable to replacement by untrusted
users. Both final directories must grant their owner read, write, and execute
access. Existing directory permissions are never changed.

For the development example, run `mkdir -p -m 0700 /tmp/piqueld-dev-run` first;
`just dev` handles this automatically.

Reconciliation intervals and timeouts are bounded to `1..=86400` seconds.
The convergence timeout bounds how long a deployment waits without progress:
it restarts each time a service converges, so each link of a
[startup dependency](manifest.md#startup-dependencies) chain gets
the full timeout.
Image builds
run one at a time unless
[`build.parallel`](daemon-settings.md#buildparallel) allows more.
Waiting environment builds go before waiting preview builds,
except that a preview build goes next once three environment builds went ahead
of it, so a steady stream of environment builds cannot starve previews. A
running build is never interrupted. Waiting for a build slot counts against
the preparation timeout.

The data directory is the only persistent daemon state: back it up whole, as
[what to back up](../operations/backups.md#what-to-back-up) describes. The daemon holds
exclusive OS locks on both directories for its lifetime. Separate instances
require separate data and runtime directories. A competing process fails before
opening the database or replacing a socket. Process exit (including a crash)
releases the locks; there are no lock files to remove.

The runtime directory is dedicated to piqueld. Its lock coordinates cooperating
daemon instances, and its permissions prevent operator-group members from
replacing entries. Processes running as the daemon user or root must also honor
the lock; an unrelated process with that identity can otherwise replace the
socket during recovery. The lock is not an isolation boundary between processes
sharing the daemon's identity.

Under the runtime lock, startup probes an existing socket. An active listener is
left untouched; a connection-refused socket is removed and rebound. Unexpected
files, symlinks, timeouts, and other probe errors stop startup without replacing
the path. Both listeners are bound before reconciliation starts.

`piquelctl` connects to `/run/piqueld/piqueld.sock` by default. With another
`runtime_dir`, give it the socket with `--socket` or a
[connection profile](cli.md#connection-profiles).

The dashboard is not configurable at runtime. The daemon that the NixOS module
and `cargo install piqueld` install embeds it; one built from a checkout
embeds it only with the `embedded-ui` cargo feature. It is served on the TCP
listener only, so a TCP listen mode must be enabled to reach it; the Unix API
socket serves the API alone.

## Previews

The [`previews` daemon settings](daemon-settings.md#previews-section) bound
what [previews](manifest.md#previews), often created by agents, may use on
the node that also runs production. The dashboard or `piquelctl settings`
changes them without a restart:

```console
piquelctl settings set previews.max_total 50
```

Creating a preview that would take its application's previews past
`max_per_application`, or the installation's past `max_total`, fails with
`preview_limit_reached`. The error lists the previews counted, with their
branch, slot, slug and last deployment, so a caller can delete one. Previews
being deleted count until they are gone, since their resources are not freed
before then, and repeating the creation of an existing preview always
succeeds. The check runs in the creating transaction, so
concurrent creations cannot pass a limit together. Zero refuses every new
preview.

When a preview's manifest is rendered, each CPU or memory limit a service
leaves unset gets `default_cpu_millis` or `default_memory_bytes`, and replicas
above `max_replicas` are capped. Explicit limits are kept, even above the
defaults. Each change is a warning on the plan and the deployment, and is shown
on the preview. Environments are never bounded. The defaults must be values a
manifest could set: 1–1048576 millicores, a nonzero memory limit, and 1–100
replicas.

Lowering a limit never deletes or redeploys anything. Previews over a lowered
count keep running and only new ones are refused; `piquelctl status` and the
dashboard show the overage. Previews pick up changed resource bounds on their
next deployment. Previews are never deleted automatically.


The `build_history` daemon settings bound persisted build output:
`log_max_bytes` defaults to 4194304 (maximum 64 MiB), and `log_retention_days`
to 30 (1–3650). Build metadata remains until its deployment is pruned from
[deployment history](../operations/history.md#how-long-history-is-kept) and
its output has expired. Expiration removes output chunks while retaining the
attempt and an explicit expired indicator.

The `images` daemon settings control cleanup of the images this installation
builds. It keeps what every environment and preview runs or is deploying, plus
each environment's last `keep_deployments` successful deployments, so their
releases can be promoted again, and removes the rest one by one, by ID. Images
other installations built on the same Docker Engine, images built by hand, and
pulled registry images are never removed. Builds on the host are tagged
`piqueld-build/<instance>:<image ID>`, where `<instance>` is the
installation's ID that `piquelctl status` prints, so `docker image prune`
leaves them. Images from a [build machine](#build-machine) have no tag: on
Docker's legacy image store, `docker image prune` may remove them, and piqueld
then pulls them again from the registry when a restore or rollback needs them.
`docker image prune --all` removes any image no container uses, and restoring
or rolling back to a build from the host then fails with `image_unavailable`.
Images built on the host before piqueld tagged builds stay untagged, so
`docker image prune` can still remove them until `keep_deployments` newer
deployments replace them. With a build machine, cleanup also deletes images
from the build registry; see [cleaning up the
registry](#cleaning-up-the-registry). See [image
retention](daemon-settings.md#images-section).

## Local snapshots

The `snapshots.max_upload_bytes` daemon setting, at least 1, bounds the Git bundle `piquelctl preview deploy --local`
uploads, which is streamed to `<data_dir>/snapshots` and refused with 413
`snapshot_too_large` once it exceeds the limit. It is separate from the 2 MiB
limit of other request bodies. Bundles are usually thin, carrying only what
the application's repository lacks, so the limit mostly matters for branches
whose history the repository does not have. `<data_dir>/snapshots` keeps only
the snapshots previews' latest deployments use; the others are removed on the
next full reconciliation scan. It need not be backed up.

A bundle is kept as uploaded, so receiving one takes about as much disk as the
upload, and every allocation Git makes for it is capped at 1 GiB, so a small
bundle of huge objects cannot exhaust memory. Its files must also fit
[`checkouts.max_bytes`](#git-checkouts), or no deployment could check it out:
a larger snapshot is refused with 413 `snapshot_too_large`, as is one whose
base history, fetched from the application's repository, takes more than
`max_bytes`. An upload holds
one of two receiving slots until its deployment is accepted or refused, so at
most two unaccepted uploads are on disk at once.

## Git checkouts

Deployments check Git repositories out to read their manifest and build
`git` sources, in `<data_dir>/checkouts`, which is emptied at startup. The
[`checkouts.max_bytes` daemon setting](daemon-settings.md#checkoutsmax_bytes),
4 GiB by default and at least 1, bounds the bytes all checkouts, history and
working tree, take at once. `max_bytes` under `[checkouts]` still pins it, as
`[settings.checkouts]` would; set it in only one of them:

```toml
[checkouts]
max_bytes = 4294967296
```

A change applies at once. Raised, it lets waiting checkouts go; lowered, it
keeps every checkout held, lets waiting ones go once those finish and free
enough, and refuses those that no longer fit. piqueld downloads the branch tip or pinned
commit, about one compressed copy of its tree. Pinned checkouts keep the
`origin` remote and follow tags pointing to the fetched commit. If the
server refuses a direct fetch, piqueld tries the history of all branches
under the same limit. At most four downloads run at once. Each download
has a cap of a quarter of `max_bytes` when it starts. If you lower the limit
from 4 GiB to 1 GiB, downloads already running keep their 1 GiB cap, while
new ones get 256 MiB each.
Each tree is then measured before its files are written, each file and
directory charged its size in whole 4 KiB blocks, at least one, plus 256
bytes for Git's index; the history counts as the disk it takes. A checkout
waits until it fits beside the others, and one larger than `max_bytes`, or with
more than 500,000 files and directories, fails. Once checked out, the disk a
checkout really takes is compared with what it was charged: a checkout that
takes more than the budget has room for fails. Allow extra disk space for downloads,
which only count toward the shared budget once the checkout reserves space.
Files are checked out as
committed: the repository's attributes cannot run filters such as LFS's, or
convert encodings, line endings or `$Id$`. Their modes are Git's too,
whatever the daemon's umask: `0644`, or `0755` for executables and
directories, so a service whose image runs as an unprivileged user can read
the files it was built with. Git runs with the daemon user's
configuration and credentials but ignores the host-wide `/etc/gitconfig`, so an
operator setting such as rewriting GitHub URLs to SSH does not reach checkouts.
`GET /api/v1/system/status` reports the limit, so `piquelctl
preview deploy --local` can refuse a snapshot that would not fit before
packing it.

`[[checkouts.ssh_hosts]]` pins verified server keys by host and port.
`[[checkouts.ssh_repositories]]` pins deploy keys by repository URL.

```toml
[[checkouts.ssh_hosts]]
host = "github.com"
host_keys = ["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl"]

[[checkouts.ssh_repositories]]
repository = "git@github.com:example/notes.git"
private_key_file = "/run/agenix/notes-deploy-key"

[[checkouts.ssh_repositories]]
repository = "git@github.com:example/website.git"
private_key_file = "/run/agenix/website-deploy-key"
```

Declare each host and repository once. Use a lowercase DNS name or IPv4
address with an optional nonstandard port. Each repository needs a matching
host with at least one trusted server key. The daemon must be able to read
each OpenSSH key without a passphrase at startup. See
[reading private repositories over SSH](../applications/git-builds.md#read-private-repositories-over-ssh).

## Machines

The host is its Swarm's only manager. Other machines join it as workers, and
are [machines](../operations/machines.md), which you add from the dashboard,
`piquelctl machine`, the API, or this file.

```toml
[docker]
swarm_address = "100.64.0.1"

[machines.nixosbtw]
docker = "tcp://100.64.0.2:2375" # its Docker Engine; the host takes none
priority = 10                    # optional, 0 by default
state = "active"                 # optional: active (default), draining or disabled
alert = false                    # optional, true by default

[machines.nixosbtw.previews]     # optional: without it, no previews run there
previews = 5                     # optional limits: cpu_millis, memory_bytes, previews
```

[`docker.swarm_address`](configuration-settings.md#dockerswarm_address) is
where the Swarm listens and what it advertises to the machines, such as the
host's tailnet address. Without it, piqueld initializes the Swarm on
127.0.0.1, where no other machine can join. Swarm can't move a manager to
another address, so a Swarm initialized on another one must be re-created,
with the daemon stopped and as its user:

```console
piqueld --config /etc/piqueld/config.toml swarm recreate --yes
```

**This restarts every application.** It deletes every service, network,
secret and config of the Swarm, keeping volumes and images, and the daemon
deploys them all again once it starts. Until then, the daemon logs a warning
at startup, and the dashboard's **Machines** page shows the problem.

Each `[machines.<name>]` table pins the machine of its name, `host` for the
host. Settings it leaves out take their defaults, as for a machine added in
the dashboard, so `[machines.host]` needs `[machines.host.previews]` to keep
running previews on the host. The API refuses to change a pinned machine
with 409 `integration_pinned`. A machine of the same name saved through the
API is kept, unused, and can still be deleted.

Before each change, the daemon checks the Swarm: any node other than itself
must be a worker labelled as a machine. It labels a machine's node itself, by
asking the machine's Docker Engine for its node ID. Any other node fails
deployments with `swarm_topology_unsupported`.

## Build machine

`[build]` can name a build machine: another machine that builds images instead
of the host, which keeps builds from competing with the applications the host
runs. `builder` and `repository` pin it: the dashboard and `piquelctl builder
connect` can't change it then. Without them, the build machine connected
there applies, else images build on the host's Docker Engine. Either way,
how many build at once is the
[`build.parallel` daemon setting](daemon-settings.md#buildparallel), one by
default. `parallel` under `[build]` still pins it, as `[settings.build]`
would; set it in only one of them.

```toml
[build]
builder = "tls://build.example.ts.net:1234"
repository = "registry.example.ts.net:5000/piqueld"
```

What a deployment that has to build does while the build machine can't be
reached is the [`build.unavailable` daemon setting](daemon-settings.md#buildunavailable):
`fail` by default, or `local`. It applies only with a build machine, from the
file or connected through the API.

Set `builder` and `repository` together, or neither. The host still checks repositories out, so Git
credentials stay there, and sends each build's files to the build machine.
[Building on another machine](../applications/build-machine.md) sets up
the two pieces the host needs:

- **A BuildKit daemon** listening where `builder` says, as `tls://host:port`.
  The build's files and arguments travel over that connection, and the image
  digest it returns is what the host runs, so the host connects over TLS and
  refuses a daemon whose certificate isn't for that host, or isn't from a
  certificate authority the host's system trusts. Tailscale Serve presents
  such a certificate for a tailnet name. The daemon reads the authorities
  from the file `SSL_CERT_FILE` names, else from the system's own, and
  doesn't start without one. TLS doesn't say who connects, and the host
  sends no credentials, so only the host should be able to reach that port,
  as with a tailnet whose access rules allow nothing else.
  `tcp://host:port` connects without TLS. The daemon only accepts it for
  `localhost` or a loopback address, such as `127.0.0.1`, and refuses to
  start with any other host.
- **A build registry** holding the repository `repository` names, as
  `registry-host[:port]/path` without a tag. It can be on the build machine,
  on another machine, or any registry that takes pushes and pulls without
  credentials. BuildKit pushes every image there under a tag naming this
  installation, and the host's Docker Engine pulls it by digest under the
  same name, so only the layers the host lacks travel. Neither sends
  credentials, so anyone who can reach the registry can pull every image,
  with its build arguments, or push to it: only the host and the build
  machine should be able to. Docker requires HTTPS of a registry on another
  machine. Image cleanup deletes the images no deployment keeps, which needs
  the registry to allow deletes: see
  [cleaning up the registry](#cleaning-up-the-registry).

Images are built for the platform of the host's Docker Engine, whatever the
build machine's, which then needs
[emulation](../applications/build-machine.md#on-nixos)
for another architecture.

The host's `docker` command still needs the Buildx plugin. The daemon keeps
Buildx's configuration in `<data_dir>/buildx`, one directory for each build
machine in use, which it removes at startup and once no build uses it, so
nothing depends on the daemon user's Docker configuration.

The build machine only has to be reachable while a deployment builds; see
[what works while it is
off](../applications/build-machine.md#while-the-build-machine-is-off).

Before each build, the host allows up to 5 seconds each for Buildx to
report a running BuildKit node and for the registry to answer `GET /v2/`
without credentials or a redirect. The registry must return HTTP 200 with
`Docker-Distribution-Api-Version: registry/2.0` or, without that header,
an empty JSON object (`{}`).
The same `build.unavailable` setting applies if either check fails or if
Buildx could not register the saved build machine at startup.

- `fail`, the default, fails the deployment with `builder_unavailable`.
  Nothing retries it: deploy again, or run `piquelctl env reconcile <app>
  <environment>`, once the build machine and its registry are back. It
  counts as a build failure for
  [notifications](../operations/notifications.md).
- `local` builds the image on the host's Docker Engine instead, as without a
  build machine, and the build's output says so. A build then competes with
  the applications the host runs.

To see whether the build machine answers, run `piquelctl builder check`, which
checks it now, or `piquelctl builder status`, which shows its latest check
and where it is set. The dashboard shows it on the **Build machine** card in
**Settings** → **Connections** and at the top of the **Builds** page, with
**Check now**. Each
build shows where it ran: `piquelctl build list` ends its line with `on the
build machine` or `on the host`, and the dashboard lists it as **Built on**.

### Cleaning up the registry

Image cleanup also deletes from the build registry, wherever it runs, the images the host's builds
pushed that no deployment keeps there. The registry keeps what every
environment and preview runs or is deploying, plus each environment's last
`images.registry_keep_deployments` successful deployments, 10 by default and
never fewer than `images.keep_deployments`. It also keeps every image the
host still has, which a deployment may reuse.

The registry usually has the larger disk, so it can keep more than the host.
A restore of a deployment whose image the host no longer has pulls it from
the registry, so it works as long as the registry keeps that deployment.

piqueld deletes each image by digest, through the registry's API over HTTPS,
without credentials, which needs deletes enabled, such as with
`REGISTRY_STORAGE_DELETE_ENABLED=true`, and a certificate from a public
authority, such as the tailnet's. Each deletion is a `delete_registry_image`
daemon action in [history](../operations/history.md). While the registry
doesn't answer, or answers with an error, cleanup skips it. A deletion the
registry refuses fails with `registry_delete_failed`: when the registry
refuses every deletion, such as with deletes disabled, cleanup stops there,
and otherwise it goes on with the next image, unless three in a row fail.
Either way, it tries again at its next run. A registry without deletes
keeps every image, and each cleanup reports its refusal.

Cleanup finds the images to delete by their tags: every push is tagged
`<instance ID>.<unique ID>`, with the ID `piquelctl status` prints, and only
images in the repository of the build machine in use with this
installation's tags are deleted. After the build machine changes, cleanup
leaves the previous registry alone, and a pass during the change skips the
registry.
Builds label each image with their installation, so another installation's
images in the same repository are different images, and are left alone.
Images pushed before piqueld tagged them aren't found, nor are those of an
earlier `build.repository` once you change it: they stay until you delete
them.

Deleting an image frees no disk by itself: the registry's garbage
collection, run on its machine, frees the layers no other image uses. Plain
collection is enough. With `--delete-untagged`, it also deletes every
untagged image, such as those pushed before piqueld tagged them.

`piquelctl status` shows how many pushed images the registry still holds, how
many cleanup deleted since the daemon started, and why the last cleanup
couldn't delete them all, if it couldn't. The dashboard shows the same in its **Registry images**
row.

## TCP listen modes and Tailscale

The Unix socket always serves the API. `server.listen_mode` controls plain
HTTP for the dashboard and API. Its default, `off`, opens no HTTP port.
To serve HTTP locally, set the following and restart the daemon.

```toml
[server]
listen_mode = "localhost"
port = 7845
```

piqueld binds `127.0.0.1` and `::1` on the same port (1–65535). Startup
fails if it cannot bind either address. A local proxy can forward to these
listeners. For direct remote access, [connect a tailnet node](../networking/tailscale.md)
and use its HTTPS address. That connection works with either listen mode.

TCP requests must use `localhost`, a literal IP address, or a DNS hostname listed
in `server.allowed_hosts`. If a local proxy preserves a custom hostname,
add it with `allowed_hosts = ["dashboard.example.com"]`. Entries are exact
hostnames without ports, schemes or wildcards. Only add names controlled by
trusted operators to prevent an unrelated domain from rebinding to the
daemon's address.

Authentication validates API mutations against `auth.public_url`: any supplied
`Origin` must match it, and browser login, registration, and cookie-authenticated
mutations require it. A TLS-terminating proxy must preserve the browser's HTTPS
`Origin`, even when forwarding over HTTP; piqueld does not trust forwarded headers.
Keep both the proxy and daemon private, reachable only over a trusted LAN or
tailnet, never the internet.

TCP also rejects mutations with cross-site or same-site Fetch Metadata.
Native clients without browser headers continue to work. The Unix socket skips
the TCP hostname and Fetch Metadata checks; authentication and its origin checks
still apply on every API transport.

See [telemetry](../operations/telemetry.md) for telemetry export.
`[telemetry] endpoint` pins the collector: while it is set, the collector
can't be set from the dashboard or `piquelctl`, which refuse with 409
`integration_pinned`. Leave it out to set the collector there instead;
`containers` stays in this file either way. See
[history and diagnostics](../operations/history.md#how-long-history-is-kept)
for retention. [Notification destinations](../operations/notifications.md)
are managed through the API, CLI and dashboard rather than this file; a
`[notifications]` table is rejected as unknown.

## Tailnet node

See [Connecting piqueld to Tailscale](../networking/tailscale.md) to choose
between dashboard access and private application addresses.

With `[tailscale]` enabled, piqueld joins the tailnet as its own node and serves
the website and API over HTTPS on port 443 (`https_port`) of that node. piqueld starts and
supervises a dedicated `tailscaled` in userspace-networking mode, separate from
any host Tailscale daemon, so `tailscaled` must be on `PATH`. piqueld reads the
node's state through the `tailscaled` socket, and runs `tailscale` to log the
node in and change its Serve configuration, so `tailscale` must be on `PATH`
too.
That `tailscaled` terminates TLS with the tailnet-issued certificate and
forwards connections to a loopback listener with a PROXY protocol header that
carries the client's tailnet address. The listener accepts connections only
from processes running as the daemon's own user that still hold their end of
the connection, checked against the kernel's socket table, so other local
users cannot pose as a tailnet peer.

```toml
[tailscale]
enabled = true
hostname = "piqueld"      # piqueld.<tailnet>.ts.net
auth_key_file = "ts-auth-key" # $CREDENTIALS_DIRECTORY/ts-auth-key
```

- The tailnet needs MagicDNS and HTTPS certificates enabled.
- Node state and the `tailscaled` socket live in `<data_dir>/tailscale`, so the
  node identity, its name and the passkeys bound to it follow the data directory
  rather than the host.
- piqueld owns the node's preferences and its Serve configuration for
  `https_port`, and rewrites both at every start.
- **The auth key is used only for the first login.** While `auth_key_file`
  is set, the file must exist on every start. Remove the setting before
  removing the file. Without a saved login or a key, startup waits. Run
  `sudo piqueld tailnet-login-url` on the host and open the printed link.
  If the daemon starts with `--config`, pass the same file, for example
  `sudo piqueld --config /etc/piqueld/custom.toml tailnet-login-url`.
- An unset `auth.public_url` becomes `https://<hostname>.<tailnet>.ts.net`,
  unless `ingress.private.dashboard_hostname` is set. A value that differs is
  allowed, but is reported in `piquelctl status`
  and the dashboard, because passkeys only work on `auth.public_url`.
- The node name is trusted automatically; it does not need to be listed in
  `server.allowed_hosts`.
- The node has its own tailnet IP, so it never competes with managed ingress
  for port 443.
- piqueld asks its `tailscaled` who each peer is, through its socket, one
  lookup per address at a time. The [audit trail](../operations/audit.md) records
  that tailnet user or tag and node, cached for a minute per address. API
  tokens can be [bound to a tailnet identity](../accounts/cli-and-tokens.md#bind-a-token-to-tailnet-devices),
  which is always checked with a fresh lookup.

Startup fails if the node cannot start or obtain a certificate. While running,
piqueld refreshes the login state and certificate every minute; Tailscale renews
the certificate before it expires. `piquelctl status` and the dashboard report
the login state, certificate expiry, and whether `auth.public_url` matches. If
`tailscaled` exits, piqueld stops so the service manager can restart both.
`tailscaled` logs are forwarded at debug level.

### Connecting the node without the configuration file

Instead of `[tailscale]`, you can connect the node while piqueld runs. This
needs `settings:manage`.

On the dashboard, open **Settings**, then its **Connections** tab, and
select **Connect** on the **Tailscale** card, or **Edit** if an OAuth client
is already stored. Enter a **Dashboard node name**, such as `piqueld`, then
select **Connect** (**Save** when editing). Once the card shows **Log in the dashboard
node**, open it, log the node in, and approve it if your tailnet asks. With a
tagged OAuth client, piqueld logs it in itself.
The card then shows the node's address, `https://<hostname>.<tailnet>.ts.net`. **Edit** changes the
name, and its **Disconnect dashboard node** stops the node.

With `piquelctl`, wherever it reaches the daemon, such as on the host:

```console
piquelctl tailnet connect piqueld
```

The command warns with the URL that logs the node in, then waits until the
node runs and prints its name. `piquelctl tailnet status` shows the node,
and `piquelctl tailnet disconnect` stops it.

Over the HTTP API, `PUT /api/v1/system/tailnet` with
`{"hostname": "piqueld"}` connects the node, `GET /api/v1/system/tailnet`
shows its login URL and then its name, and `DELETE /api/v1/system/tailnet`
stops it.

You don't need an auth key. The node needs `tailscale` and `tailscaled` on
the daemon's `PATH`. The card and `piquelctl tailnet status` name a missing
program. The API returns 409 `tailscale_missing` and leaves the stored
connection unchanged.

Once you connect, piqueld saves the name and reconnects at every start.
A disconnected node's login stays in the data directory, so connecting it
again needs no new login.

A node connected this way differs from `[tailscale]` in a few ways:

- It doesn't change `auth.public_url`, so passkeys keep working at the
  address you created them on.
- If it fails, piqueld keeps running and its status says why. Connect it
  again to retry, such as with **Connect again** on the card.
- A tailnet-bound token works while the node runs and serves HTTPS, as
  with a pinned node or a private dashboard hostname.
- Without `enabled = true` in `[tailscale]`, `https_port` still sets the
  node's port. `hostname` and `auth_key_file` only apply to a pinned node.

While `[tailscale] enabled = true`, piqueld uses that node, and
refuses to connect or disconnect one with 409 `integration_pinned`.

### Turning the node off

`enabled = false` isn't the same as leaving it out. It turns the node off,
even one connected in Settings, and refuses to connect one with 409
`integration_pinned`. The saved name and login stay, so removing the line and
restarting brings the node back, unless you forget the node with
**Disconnect dashboard node** in Settings or `piquelctl tailnet disconnect`.

Once a node is saved or has run here, piqueld refuses to start with
`enabled = false` if nothing else serves the dashboard, and names its address:

- The address is a `ts.net` one, unless your
  [own reverse proxy](../getting-started/install.md#your-own-reverse-proxy)
  serves it. List its hostname in `server.allowed_hosts`, even if the proxy
  changes the `Host` header, or piqueld can't tell that it serves the
  dashboard.
- No address is set, or a localhost one, and `server.listen_mode` is `off`.

If the node is saved in Settings, remove the line, [move the
dashboard](../networking/moving-the-dashboard.md), sign in at the new address
as an administrator, then add it again. If only the file sets the node, set
`server.listen_mode = "localhost"` along with `enabled = false`, or
`ingress.private.dashboard_hostname` with `private = true` under
`[settings.ingress]`. Remove an `auth.public_url` that names the node's
address. An address chosen during onboarding, before the first account exists,
is forgotten instead.

With the localhost listener on and no address set, piqueld starts and serves
the dashboard at localhost only, where passkeys for the node's address don't
work.

Check this line when you update piqueld from a version that read `false` as
left out. If the file says `false` and you connected the node in Settings,
remove the line before you update.

## Authentication origin

`auth.public_url` is the canonical HTTPS website origin. It defaults to
`https://<ingress.private.dashboard_hostname>` when that is set, then to the
tailnet node's URL when `[tailscale]` is enabled, then to the address chosen
during onboarding, and to `http://localhost:<server.port>` otherwise, which
only the localhost listener serves. Remote passkey login requires HTTPS even over Tailscale. See
[your own reverse proxy](../getting-started/install.md#your-own-reverse-proxy),
[creating your account](../getting-started/first-account.md),
[invitations](../accounts/accounts.md#invite-someone), and
[credential lifetimes](../accounts/cli-and-tokens.md#how-long-credentials-last).

The [`auth.max_token_days` daemon setting](daemon-settings.md#authmax_token_days)
limits the lifetime of new API tokens. Unset (the default) allows any lifetime,
including tokens that never expire; with a limit, tokens must expire within
it. Existing tokens are unaffected. See
[API tokens](../accounts/cli-and-tokens.md#create-an-api-token).

```console
piquelctl settings set auth.max_token_days 90
```

## Credential files

Settings that carry credentials are only accepted as `_file` settings, which
read the value from a file at startup. Surrounding whitespace, such as a
trailing newline, is removed, and an empty file is rejected, as is anything but
a regular file (symlinks to one are followed).
Relative paths resolve against `$CREDENTIALS_DIRECTORY` and may not contain
`.` or `..` components, so systemd
`LoadCredential=`, agenix and sops-nix work unchanged:

```toml
[telemetry]
endpoint = "https://otel.example.com:4317"
headers_file = "otlp-headers" # $CREDENTIALS_DIRECTORY/otlp-headers
```

`tailscale.auth_key_file` follows the same path rules. Tailscale uses the key
only for the first login. The file must exist on every start while configured.
Remove the setting and restart before deleting the file.
piqueld reads `ingress.private.auth_key_file` at
startup and writes it, mode 0600, to `<data_dir>/ingress/tailscale/config/auth-key`
for the apps node's container, which only uses it for its first login.
piqueld reads `ingress.tunnel.credentials_file` at
startup, checks that it is a tunnel credentials file, and writes it, mode 0600, to
`<data_dir>/ingress/tunnel/credentials.json` for the `cloudflared` container.
piqueld reads `telemetry.headers_file` at
startup and sends its `name: value` lines as gRPC headers with every
[telemetry export](../operations/telemetry.md).

Errors name the file a value came from, never the value. Restart the daemon
after changing a credential file.

## Secret storage

The first secret write creates `secrets.key` in `server.data_dir`, atomically and
with mode 0600. It holds a 32-byte master key. Back up this key together with the
database; losing it makes encrypted values unrecoverable. Once the database has
accepted a secret, a missing key is only regenerated after explicit lost-key
recovery, even when all secrets are deleted. New writes authenticate a persistent
key verifier; replacing the key with a different valid 32-byte file fails closed.
Restore the original key, owned by the daemon user with private permissions.
Secret metadata remains readable without it. Key failures are recorded as
`secret_storage_unavailable` diagnostics; see
[history and diagnostics](../operations/history.md#find-out-why-something-failed).

Secret values use authenticated XChaCha20-Poly1305 encryption, binding ciphertext
to application, logical name and version. The implementation uses
[RustCrypto's existing AEAD implementation](https://docs.rs/chacha20poly1305/0.10.1/chacha20poly1305/).
Docker receives values only when provisioning a service's immutable secret file
versions. File mounts use Docker's read-only 0444 permissions inside the container.

### Recovering from a lost key

Restore `secrets.key` from backup whenever possible. If it cannot be recovered,
`piquelctl secrets recover-key --yes` discards **all stored values for every
application on the daemon**. It refuses while the current key still works. It
needs `system:operate` and a
[passkey sign-in within the last 2 minutes](../accounts/cli-and-tokens.md#confirm-a-sensitive-action),
which `piquelctl` asks you to confirm in a browser and API tokens never have.
Run it as the host operator, with `sudo` on the host, to skip both.
Names, generations, file references and deployment history remain; discarded
versions are marked unavailable. Stored [notification destinations](../operations/notifications.md),
whose URLs are encrypted with the same key, are deleted, and so are the DNS provider
accounts piqueld stores, whose credentials are; create them again. Those in the
configuration file stay. Recovery deletes saved [GitHub App](../applications/github.md)
credentials too. An app set in the configuration file stays active.
Recovery deletes a saved [telemetry collector](../operations/telemetry.md)
only if it has encrypted headers.
Recovery deletes the [SSH repositories](../applications/git-builds.md#read-private-repositories-over-ssh)
saved in the dashboard, whose keys are encrypted with it; save them again
with new keys. Recovery also removes the stored Tailscale Services OAuth client. Reconnect it
to resume Service management. Existing Services and file pins remain.
Recovery discards stored Cloudflare Tunnel credentials but keeps the selected
public route mode. A disconnected tunnel never switches to ports 80 and 443
on its own. Recovery leaves the tunnel in your Cloudflare account.
To reconnect, open **Settings → Connections → Cloudflare Tunnel** and
select **Replace tunnel**. Import a backup of the credentials or create
a new tunnel. You can also use `piquelctl tunnel import` or `piquelctl tunnel create`.
The gateway can stay on throughout, including when it serves the dashboard.
Docker secrets and running services are left in
place. An unusable key file is renamed to `secrets.key.retired-<ms>` rather than
deleted, since it may match another database backup.

Supply new values under the existing names, then explicitly Deploy. The first new
value generates a fresh key. Deployments pinned to discarded values fail with
`secret_unavailable` before changing running services. Recovery replaces the
storage key, not the passwords or API tokens themselves, and is not a guarantee of
secure erasure from existing backups. Back up the new key with the database.

## Managed application ingress

**Settings** → **Networking** → **Ingress** controls public traffic, on ports 80
and 443 or through a Cloudflare Tunnel, and private traffic on the tailnet,
each on its own. The [daemon settings](../operations/settings.md)
`ingress.public` and `ingress.private` default to off, and the gateway runs
while either is on. `public` and `private` under `[settings.ingress]` pin them,
including `false`. Omit them to allow live changes. The former `[ingress]
enabled` and `[ingress.private] enabled` still pin them, as
[former switch names](../operations/settings.md#former-switch-names) says.
Running the gateway requires Docker Engine 28+ and API 1.48+; the daemon reports gateway
startup, port conflicts, and version failures through ingress health without
stopping application management. Application images' own ports remain private.

Restart after changing the TOML. While the gateway runs, stopping piqueld leaves
Caddy serving independently and renewing the certificates it obtains itself.
The gateway publishes ports 80 and 443 only while public traffic is on without a
tunnel; private traffic alone opens no host port. Turning both off removes the
managed gateway container and its restart policy, and its network, while
retaining route intent, reservations, and Caddy's certificates. While both are
off, DNS-01 certificates are not renewed and are deleted once expired, and
managed DNS records are deleted. Turning traffic back on restores deployed
routes, including deployments made while it was off, without activating
saved-but-undeployed changes.

`public_addresses` lists the server's public IPv4 and IPv6 addresses. Where a
DNS provider manages records, direct public routes get A/AAAA records to them;
without any, those records stay manual. Tunnel mode does not use them. Setting
it, even to `[]`, pins it. Leave it out to manage the addresses in Settings or
with `piquelctl dns addresses`. See
[managed DNS records](../networking/dns-records.md).

```toml
[ingress]
public_addresses = ["203.0.113.10", "2001:db8::10"]

[settings.ingress]
public = true
```

Routes cannot use the `auth.public_url` hostname or its subdomains, and the
website's reverse proxy cannot share the gateway's ports on the same address.

`[ingress.private]` serves private routes to the tailnet through a second tailnet
node, the apps node, run as a container beside the gateway:

```toml
[ingress.private]
hostname = "piqueld-apps"            # optional: pins piqueld-apps.<tailnet>.ts.net
auth_key_file = "ts-apps-auth-key"   # $CREDENTIALS_DIRECTORY/ts-apps-auth-key
```

`hostname` pins the apps node's name, the daemon setting
`ingress.apps_hostname`. It must be a single DNS label, different from
`tailscale.hostname` while `[tailscale]` is enabled. Without it, the name is
`piqueld-apps` until you
[rename the node in Settings](../networking/tailscale.md#rename-the-apps-node).
The apps node uses a key only for its first login. While
`auth_key_file` is set, piqueld reads it on every start. Without one, use
a tagged OAuth client or open **Log in the apps node** under **Settings**
→ **Connections** → **Tailscale**. While private traffic,
`ingress.private`, is off, private routes report `disabled`.
See [private routes](../networking/private-routes.md).

`ingress.private.dashboard_hostname` serves the website (dashboard and API) to the
tailnet on your own domain, through the private listener like a private route.
An unset `auth.public_url` becomes its HTTPS origin, and applications may not
route it or its subdomains. It requires private traffic, `ingress.private`,
but not public traffic, and is read once at startup. See
[dashboard hostname](../networking/private-routes.md#serve-the-dashboard-on-your-own-domain).

`[ingress.tunnel]` serves public routes through a locally managed Cloudflare
Tunnel instead of ports 80/443, which are then closed:

```toml
[ingress.tunnel]
enabled = true
credentials_file = "cloudflared-tunnel.json"   # from `cloudflared tunnel create piqueld`
```

The file is read once at startup. It pins how public traffic arrives, not
whether it is on, which `ingress.public` decides, and overrides any selection
saved in **Settings → Connections**. Remove the
override and restart to restore that selection.

`enabled = false` isn't the same as leaving it out. It turns every tunnel off,
and refuses to create, import or connect one with 409 `integration_pinned`. A
tunnel saved in Settings stays saved. If it is the selected one, public routes
aren't served and ports 80 and 443 stay closed until you run
`piquelctl tunnel ports <id>`, so turning a tunnel off never opens the ports by
itself. A tunnel only the file describes isn't saved: changing its `true` to
`false`, or removing it, serves public routes on the ports after a restart. Turn
off `ingress.public` first to keep them closed.

Check this line when you update piqueld from a version that read `false` as
left out. If the file says `false` and you connected the tunnel in Settings,
remove the line before you update.

With a tunnel, each public hostname needs a
proxied CNAME to
`<tunnel-id>.cfargotunnel.com`, and Cloudflare sees public traffic in plaintext.
See [Cloudflare Tunnel](../networking/cloudflare.md#serve-public-routes-through-a-cloudflare-tunnel).

`ingress.webhook_hostname` serves GitHub push webhooks, and nothing else, on a
dedicated public hostname, for applications whose repository syncs with
`webhook`. The daemon then always serves the webhook socket; the gateway
forwards to it while ingress is enabled. It is read once at startup. When
unset, the hostname stored in Settings or with `piquelctl addresses
set-webhook` applies. See [push webhooks](../networking/webhooks.md).

`ingress.mcp_hostname` serves the MCP endpoint and its OAuth discovery, and
nothing else, on a dedicated public hostname, so MCP clients on the internet,
such as claude.ai, can reach it. The daemon then always serves the MCP socket;
the gateway forwards to it while ingress is enabled. It is read once at
startup. See [letting claude.ai connect](../networking/mcp.md).

`ingress.traffic`, on by default, makes the gateway count each route's
requests, for each environment's traffic. It is a
[daemon setting](../operations/settings.md), so a change applies within
seconds. See [seeing who visits an application](../operations/traffic.md).

Gateway certificates, accepted configuration, and the private administration socket
live below `<data_dir>/ingress`. Only dedicated subdirectories are mounted into
Caddy; it receives neither the Docker socket nor the daemon API socket/database.
The control mount also holds the webhook socket, which serves only webhook
deliveries, the MCP socket, which serves only the MCP endpoint and its OAuth
discovery, and the traffic socket the gateway writes its access log to.
See [Serving an application over HTTPS](../networking/routes.md) for route
status, and [managing DNS records](../networking/dns-records.md) for DNS.

## Notification destinations

Each `[[notifications.destinations]]` table declares a
[notification destination](../operations/notifications.md). Its webhook URL
comes from the credential file `url_file`. piqueld reads it at startup
and keeps it in memory. Back up the credential file separately.
Choose a name of
1–63 lowercase letters, digits or hyphens. Start with a letter and end
with a letter or digit.

```toml
[[notifications.destinations]]
name = "ops"
kind = "discord"                     # json (default), discord or slack
url_file = "ops-webhook"             # HTTPS, or HTTP to a loopback address
enabled = true                       # optional, true by default
categories = ["build_failures", "deployment_failures", "recovery"]
messages = { build_failures = "<@&123456789>" } # optional, by category
# applications = ["<application-id>"] # optional, replace with a full application ID
previews = false                     # optional, false by default
```

Leaving out `categories` receives every category but
`deployment_succeeded`. Leaving out `applications` receives every
application, and `applications = []` only daemon-wide notifications. An
application ID matches only events for that application.

Each table pins the destination of its name. The API refuses to change it
with 409 `integration_pinned`. A destination of the same name stored through
the API is kept, receives nothing, and can still be deleted. It receives
again once the file no longer declares the name. A
changed URL counts as a new receiver, as it does through the API.

## GitHub App

`[github.app]` sets an existing [GitHub App](../applications/github.md) for
piqueld to act as, from its settings page on GitHub, in place of one
connected in the dashboard:

```toml
[github.app]
id = 123456
slug = "piqueld-example"
owner = "example"
organization = true                           # optional, false by default
private_key_file = "github-app-key"           # PEM
webhook_secret_file = "github-webhook-secret" # optional: accept its pushes
```

The key must be an unencrypted RSA private key in PEM format. piqueld reads
it and the webhook secret at startup and keeps them in memory. While the
table is set, the API
refuses to connect an app or turn push delivery on or off with 409
`integration_pinned`. Removing the table and restarting restores the
previously saved app. Disconnecting permanently deletes the saved
credentials, leaving nothing to restore. The configured app stays active.

## DNS providers

`[[dns.providers]]` lists DNS provider accounts. piqueld uses them to obtain
certificates through ACME DNS-01 for hostnames a public CA cannot reach, such as
private routes, and, with `manage_records = true`, to create and maintain routes'
A/AAAA/CNAME records in their zones (see
[managed DNS records](../networking/dns-records.md)). Credentials are accepted only as `_file` settings; relative
paths resolve against `$CREDENTIALS_DIRECTORY`. They are read once at startup and
never enter a container. Settings show only their file paths.

Each `[ingress.acme]` field pins the
[certificate authority setting](../networking/wildcards.md#choose-the-certificate-authority)
it sets; omitted ones take the values saved in Settings.

```toml
[ingress.acme]
# directory = "https://acme-v02.api.letsencrypt.org/directory"
email = "admin@example.com" # optional

[[dns.providers]]
name = "cloudflare"                       # optional
kind = "cloudflare"
api_token_file = "cloudflare-dns-token"   # Zone:Read and DNS:Edit
manage_records = true                     # optional, off by default

[[dns.providers]]
kind = "ovh"
endpoint = "ovh-eu"                       # or "ovh-ca", "ovh-us"
application_key_file = "ovh-application-key"
application_secret_file = "ovh-application-secret"
consumer_key_file = "ovh-consumer-key"
```

The OVH consumer key needs `GET /domain/zone`, `GET /auth/time`, and `POST`,
`DELETE` on `/domain/zone/*`; with `manage_records`, also `GET` and `PUT` on
`/domain/zone/*`. Zones are discovered through each provider's API at
startup and hourly, which also checks the credentials; a provider whose
discovery failed is retried after a minute, then less often, up to every 15
minutes. To check now, for example after changing a token's
permissions or adding a zone, run `piquelctl dns refresh`, press **Check DNS
providers** in the dashboard's System status panel, or call
`POST /api/v1/system/dns/refresh`. Replacing a credential file needs a restart.

piqueld uses these accounts alongside any you add under **Settings →
Connections → DNS providers**, with `piquelctl dns provider set` or through
`PUT /api/v1/system/dns/providers/{name}`. It encrypts the credentials of
those stored accounts and applies changes at once. Only the configuration
file can change or remove a provider listed here. Restart piqueld after
editing the file.

### Name a provider

`name` is optional. It is 1–63 lowercase letters, digits and dashes, starting
with a letter and ending with a letter or digit, and unique in the file. With
a name, piqueld can use a Cloudflare provider's token to list Cloudflare
accounts and [create or delete a tunnel](../networking/cloudflare.md#create-the-tunnel).
The token also needs Cloudflare Tunnel Edit. piqueld uses it in place and
never stores it. An unnamed provider serves DNS only.

A name in the file takes precedence over a stored account of the same name:

- piqueld uses only the file's credentials, zones and `manage_records` for
  that name. The stored account is kept, unused.
- You can't create or change an account of that name in the dashboard,
  with `piquelctl` or over the API, which answers 409 `integration_pinned`.
- You can still delete the stored account. The file's provider stays in use.

piqueld doesn't check the file's zones against the stored account's. If the
stored account renews the
[dashboard's certificate](../networking/private-routes.md#serve-the-dashboard-on-your-own-domain),
make sure the file's credentials reach the same zone before you restart, and
keep the stored account until `piquelctl status` shows
the file's provider healthy with that zone.

Removing the provider from the file and restarting brings the stored account
back into use, if you kept it. If you only remove its `name`, both are used:
delete the stored account first if they reach the same zones, since a zone
claimed by two providers is not used.

If piqueld saves a change but can't read back the stored credentials, it
reports the error and keeps the previous providers active, even after a
deletion. Check the saved accounts with `piquelctl dns provider list`.
Fix the storage problem and restart piqueld to load them.

If you upgrade from a version that ignored stored accounts while this file
listed providers, run `piquelctl dns provider list` before upgrading.
Previously unused accounts become active, including any with
`manage_records` enabled. Remove obsolete accounts with
`piquelctl dns provider delete NAME` to avoid duplicate zones.

A hostname belongs to the provider with the longest matching
zone; a zone claimed by two providers is a conflict and is not used. See
[DNS-01 certificates](../networking/wildcards.md#dns-01-certificates) for issuance and renewal.
