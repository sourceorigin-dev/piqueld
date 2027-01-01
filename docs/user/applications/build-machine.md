# Building on another machine

Move image builds to another machine on your tailnet when they compete
with running applications for CPU, memory or disk. Follow one build from
the host to the other machine and back.

1. The piqueld host checks out the repository and sends the build to BuildKit.
2. The build machine pushes the resulting image to the build registry.
3. The host pulls the image and runs it. [Rebuild a test application](#check-that-it-works)
   to check all three steps. **Check now** only tests connectivity.

If builds are already set up, see [what still works during an outage](#while-the-build-machine-is-off)
or [switch back to local builds](#change-or-disconnect-it).

The build machine and the build registry are separate pieces. The registry
can be on the build machine, on another machine, or any registry that meets
[its requirements](#use-another-registry).

## Before you start

- Your piqueld host builds [images from Git](git-builds.md), its `docker`
  command has the Buildx plugin, and it has the usual certificate authorities
  installed, such as the `ca-certificates` package.
- A [Tailscale](https://tailscale.com) tailnet, which the host and the build
  machine have joined, with
  [HTTPS certificates](https://tailscale.com/kb/1153/enabling-https) enabled.
  The build machine serves BuildKit over TLS with the tailnet's certificate,
  and so does a registry on your tailnet: the host checks BuildKit's
  certificate, and Docker requires HTTPS of a registry on another machine.
- A Linux machine for the builds.
- A build registry. Keep it on a machine that is always on: the host pulls an
  image from it whenever it no longer has one, such as when you restore an
  older deployment.
- Neither BuildKit nor the registry asks for credentials, and every build runs
  whatever its Dockerfile says. TLS keeps a build's files and arguments
  private on the way, but doesn't say who connects. Only the host should
  reach BuildKit, and only the host and the build machine the registry.
  [Limit who reaches them](#limit-who-reaches-them) with your tailnet's access
  rules. Both also listen on their machine's loopback, so every local user of
  those machines can reach them too.
- Connecting the build machine and changing `build.unavailable` need the
  `settings:manage` [permission](../accounts/permissions.md#grants), and
  checking it needs `system:operate`.
- Build only repositories you trust. A build step can reach BuildKit itself,
  the registry, and whatever else listens on the build machine's addresses
  other than its loopback.

## Set up the build machine

### On NixOS

piqueld's flake has a module for the build machine,
`nixosModules.piqueld-builder`. On the build machine:

1. Enable BuildKit:

   ```nix
   {
     imports = [ inputs.piqueld.nixosModules.piqueld-builder ];
     services.tailscale.enable = true;
     services.piqueld-builder = {
       enable = true;
       cacheSize = "50GB"; # the build cache's limit, 20GB by default
       emulatedSystems = [ "aarch64-linux" ]; # only for a host of another architecture
     };
   }
   ```

2. Rebuild it, such as with `nixos-rebuild switch`.

BuildKit runs as its own user, `buildkit`, without root privileges. Its build
steps run in a user namespace, as that user's subordinate IDs, and in a
network namespace of their own: they reach the internet and the tailnet as the
build machine does, but not its loopback. BuildKit listens on loopback, and the
module exposes it on port 1234 of the machine's tailnet name with
[Tailscale Serve](https://tailscale.com/kb/1312/serve), over TLS with the
tailnet's certificate, so no firewall port opens. It keeps its cache in
`/var/lib/buildkit`. The [NixOS module
reference](../reference/nixos.md#build-machine-and-build-registry) lists every
option.

The images are built for the host's architecture. When it differs from the
build machine's, such as an arm64 host and an x86_64 build machine, the build
machine emulates it, which `emulatedSystems` enables. Emulated builds are much
slower than native ones.

### Without NixOS

1. Run [BuildKit](https://github.com/moby/buildkit) without root privileges,
   as its
   [rootless guide](https://github.com/moby/buildkit/blob/master/docs/rootless.md)
   describes, listening on loopback:

   ```console
   rootlesskit --net=slirp4netns --disable-host-loopback --copy-up=/etc \
     --port-driver=builtin --publish=127.0.0.1:1234:1234/tcp \
     buildkitd --addr tcp://0.0.0.0:1234
   ```

   The build steps then run in a network namespace of their own, which can't
   reach the machine's loopback, and only BuildKit's port is published there.
   Run it as a service of its own user, which needs subordinate IDs in
   `/etc/subuid` and `/etc/subgid`.

2. Serve it on the tailnet, over TLS:

   ```console
   sudo tailscale serve --bg --tls-terminated-tcp=1234 tcp://127.0.0.1:1234
   ```

   Tailscale answers on port 1234 of the machine's tailnet name with the
   tailnet's certificate, and passes the connection on to BuildKit. It keeps
   this setting across restarts.

3. To build for another architecture, install QEMU's emulators:

   ```console
   sudo docker run --privileged --rm tonistiigi/binfmt --install arm64
   ```

## Set up the build registry

### On NixOS

piqueld's flake has a module for a build registry,
`nixosModules.piqueld-registry`. It can run on the build machine or on another
machine. On that machine:

1. Enable the registry:

   ```nix
   {
     imports = [ inputs.piqueld.nixosModules.piqueld-registry ];
     services.tailscale.enable = true;
     services.piqueld-registry.enable = true;
   }
   ```

2. Rebuild it, such as with `nixos-rebuild switch`.

The registry listens on loopback, and the module exposes it on port 5000 of the
machine's tailnet name, over HTTPS. It keeps its images in
`/var/lib/docker-registry`. It allows deletes, which [image
cleanup](../reference/configuration.md#cleaning-up-the-registry) needs to
delete the images no deployment keeps. Every Sunday at 04:00, or when the machine is next on if it was off then,
it stops for a few minutes to free the layers of the deleted images; set
`garbageCollectDates` to change when.

### Without NixOS

1. Run a registry with deletes enabled, listening on loopback:

   ```console
   sudo docker run -d --name registry --restart always \
     -p 127.0.0.1:5000:5000 -v /var/lib/registry:/var/lib/registry \
     -e REGISTRY_STORAGE_DELETE_ENABLED=true -e REGISTRY_HTTP_RELATIVEURLS=true \
     registry:3
   ```

2. Serve it on the tailnet, over HTTPS:

   ```console
   sudo tailscale serve --bg --https=5000 http://127.0.0.1:5000
   ```

3. Once a week, stop the registry to free the layers of deleted images, such
   as from a systemd timer:

   ```console
   sudo sh -c 'docker stop registry || exit
     docker run --rm -v /var/lib/registry:/var/lib/registry registry:3 \
       garbage-collect /etc/distribution/config.yml
     collected=$?
     docker start registry && exit "$collected"'
   ```

   The registry starts again even if collection fails, and the command fails
   when either does.

   piqueld tags every image it pushes, so `--delete-untagged` leaves them, but
   it deletes any untagged image. A push during collection could lose layers,
   so the registry stays stopped meanwhile.

### Use another registry

Any registry works as the build registry if:

- the build machine can push to it, and the host pull from it, under the
  one name `build.repository` gives, without credentials: piqueld has none to
  give;
- it serves HTTPS with a certificate from a public authority, such as the
  tailnet's;
- it allows deletes, which [image
  cleanup](../reference/configuration.md#cleaning-up-the-registry) needs,
  and deleting an image by digest removes its tags; without deletes, the
  registry keeps every image.

piqueld pushes every image to the one repository `build.repository` names,
under a tag naming this installation, by which cleanup finds it.

## Limit who reaches them

In your tailnet's [access rules](https://tailscale.com/kb/1393/access-control),
let only the host reach BuildKit, and only the host and the build machine reach
the registry. Rules only add access: first remove the default rule that lets
every device reach every other, and any other rule that covers these
machines' ports, or the rules below restrict nothing. With
[tags](https://tailscale.com/kb/1068/tags) for each machine, such as
`tag:piqueld`, `tag:build` and `tag:registry`:

```json
"grants": [
  { "src": ["tag:piqueld"], "dst": ["tag:build"], "ip": ["tcp:1234"] },
  { "src": ["tag:piqueld", "tag:build"], "dst": ["tag:registry"], "ip": ["tcp:5000"] }
]
```

Containers on the host reach the tailnet as the host itself. If your
applications shouldn't reach BuildKit or the registry, keep them off the
tailnet with the host's firewall.

## Point the host at them

Connect BuildKit and the build registry by their tailnet names. `builder`
starts with `tls://` and gives the build machine's full tailnet name, which
its certificate is for. `repository` is a repository on the registry, such as
`piqueld`. Give each piqueld installation its own repository.

In the dashboard, open **Settings**, then **Connections**, and select
**Connect** on the **Build machine** card.

On iPhone, open **Administration → Connections → Sources**. Choose
**Connect build machine** or **Change build machine**. Enter the BuildKit
address and registry repository, then tap **Check and connect**. To return
to local builds, choose **Disconnect saved machine**. A machine set in the
configuration file stays active even if you disconnect a saved machine.

Or run on your machine:

```console
piquelctl builder connect --builder tls://build.example.ts.net:1234 \
  --repository registry.example.ts.net:5000/piqueld
```

All three need the `settings:manage`
[permission](../accounts/permissions.md#grants). piqueld checks the BuildKit
node and the registry API [before saving the pair](#check-that-it-works).
If either check fails, `build_machine_check_failed` names the service and
the previous connection stays in use. Builds that start after a successful
change use the new machine without a restart.

### Pin it in the configuration file

On a declarative host, such as NixOS, name them in the host's [daemon
configuration](../reference/configuration.md#build-machine) instead. The file
then decides, and the dashboard and `piquelctl` can't change it. On NixOS:

```nix
services.piqueld.settings.build = {
  builder = "tls://build.example.ts.net:1234";
  repository = "registry.example.ts.net:5000/piqueld";
};
```

In `config.toml`:

```toml
[build]
builder = "tls://build.example.ts.net:1234"
repository = "registry.example.ts.net:5000/piqueld"
```

The daemon only reads its configuration when it starts. On NixOS, rebuild the
host, such as with `sudo nixos-rebuild switch`, which restarts it. Otherwise,
restart it:

```console
sudo systemctl restart piqueld
```

Set both or neither. Without them, the build machine connected in the
dashboard or with `piquelctl` applies, else images build on the host.

## Change or disconnect it

> **Before changing repositories or disconnecting**, keep the old repository
> reachable. A restore or rollback can still need an image the host no longer
> has. piqueld leaves images in the old repository and stops
> [cleaning it up](../reference/configuration.md#cleaning-up-the-registry).
> Delete it yourself only when no deployment needs its images.

Connect again with the new BuildKit daemon or registry: the dashboard's
**Change** does the same. Builds already running finish where they started,
and a refused change keeps the build machine in use.

To build on the host again, select **Disconnect** on the card, or run:

```console
piquelctl builder disconnect
```

While the configuration file pins a build machine, disconnecting only
removes the one saved through the dashboard or `piquelctl`.

`piquelctl builder status` shows the build machine in use, where it comes
from (`configured` for the file, `changed` for one connected through the API,
`default` for builds on the host), and its latest check.

## Check that it works

On the host, check the BuildKit node and the registry API.

```console
$ piquelctl builder check
Build machine: reachable at 2026-11-18 21:04:12Z
```

In the dashboard, the **Build machine** card on the **Connections** tab of
**Settings**, and the top of the **Builds** page, show the build machine and
its latest check, and **Check now** checks it again.

When you connect, run a check or start a build, piqueld asks Buildx to
inspect the remote node and sends `GET /v2/` to the registry. Buildx must
report a running node and the registry must answer without credentials.
The host verifies both TLS certificates for remote services.

The check creates no images. To confirm that the build machine can push to
the repository and the host can pull from it, rebuild an application.
Select **Rebuild** on its page in the dashboard or run this command on
your machine.

```console
piquelctl app deploy welcome --rebuild
```

`piquelctl build list` ends the build's line with `on the build machine`, and
the dashboard lists it as **Built on** the build machine.

## While the build machine is off

The build machine only has to be on while a deployment builds. Applications
keep running without it, and so do restores, promotions, restarts and
deployments that [reuse an image](git-builds.md#how-it-builds), such as one
that only changes a secret.

A deployment that has to build fails with `builder_unavailable`, as it does
while the registry is off. Deploy it again once both are back, or build on
the host instead, where builds compete with your applications: set **While
the build machine is unavailable** to `local` on the **Resources** tab of
the dashboard's **Settings** page, or run on your machine:

```console
piquelctl settings set build.unavailable local
```

It applies to the next build, without a restart; set it back to `fail` once
the build machine is back. It only applies while a build machine is
connected: once you disconnect it, builds run on the host anyway, and the
saved value applies again when you connect one. `build.unavailable` is a
[daemon setting](../operations/settings.md): the configuration file can
[pin it](../operations/settings.md#pin-a-setting-in-the-configuration-file)
instead, and then only a change to the file changes it.

A restore whose image the host no longer has pulls it from the build registry,
so it needs the registry to be reachable, wherever it runs.

## Troubleshooting

- **Connecting fails with `build_machine_check_failed`.** The message names
  the service that failed its check, BuildKit or the registry. Follow the entry
  for it below, then connect again. Nothing was saved, and the build machine
  in use, if any, stays.
- **`piquelctl builder connect` fails with `integration_pinned`.** The
  host's configuration file sets `[build] builder` and `repository`: change
  them there, or remove both to manage the build machine from the dashboard.
- **The Overview or `piquelctl doctor` says the build machine could not be
  registered with Buildx.** The daemon couldn't register the saved build
  machine when it started, such as when the host's `docker` lacks the Buildx
  plugin or certificate authorities. Deployments that need a build fail
  unless you set `build.unavailable` to `local`. Check the daemon log,
  fix the cause and connect the build machine again.
- **The daemon doesn't start, or the NixOS rebuild fails, with
  `build.builder must be tls://host:port`.** `builder` starts with `tcp://`,
  which sends builds without TLS and is only accepted for a BuildKit daemon
  on the host's own loopback. Serve BuildKit over TLS on the build machine,
  as in [Set up the build machine](#set-up-the-build-machine), then change
  `builder` to `tls://` on the host.
- **`piquelctl builder check` reports a failed BuildKit check.**
  Check that BuildKit runs, with `systemctl status buildkitd`
  on NixOS, that `tailscale serve status` on the build machine lists port
  1234, and that your access rules let the host reach it.
- **Buildx finds no running node even though the port is open.** Check
  that the port serves BuildKit and that TLS works from the host.

  ```console
  openssl s_client -connect build.example.ts.net:1234 \
    -verify_hostname build.example.ts.net -verify_return_error -brief </dev/null
  ```

  `Verification: OK` means TLS works. `wrong version number` means the build
  machine still serves BuildKit without TLS: `tailscale serve status` on it
  must show port 1234 as `TLS-terminated TCP`. A certificate error means
  `builder` doesn't give the build machine's full tailnet name, or the
  tailnet has no HTTPS certificates enabled. The first build on a new build
  machine can also time out while Tailscale gets its certificate, which may
  take up to a minute: build again.
- **The registry check fails.** A 401 or 403 means the host lacks
  anonymous access. A redirect or a login page can mean the address points
  to a web interface. Use the registry API address instead. Check
  that the machine running the registry is on, with `tailscale status` on the
  host, then that it answers, as the next entry says.
- **The build fails to push, or the host fails to pull.** The build machine
  or the host can't reach the registry under its name. Check that
  `curl https://registry.example.ts.net:5000/v2/` answers `{}` on both. A
  machine whose resolvers come before Tailscale's MagicDNS may not resolve
  tailnet names at all.
- **A build fails with `exec format error`.** The host's architecture differs
  from the build machine's, which doesn't emulate it. Add it to
  `emulatedSystems`, or install QEMU's emulators without NixOS.
- **`buildkitd-tailnet` or `docker-registry-tailnet` fails after a
  rebuild.** Tailscale isn't logged in yet, and the unit tries again every
  10 seconds until it is: run `sudo tailscale up` on that machine. For the
  registry, also check that the tailnet has HTTPS certificates enabled.
- **A build or a pull fails on Sunday at 04:00.** The registry the
  `piqueld-registry` module runs is collecting garbage. Deploy again a few
  minutes later, or move collection to a quieter time with
  `garbageCollectDates`.
