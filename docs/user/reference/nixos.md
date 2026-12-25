# NixOS module

Import the flake module and enable the service:

```nix
{
  imports = [ inputs.piqueld.nixosModules.default ];
  services.piqueld.enable = true;
  users.users.alice.extraGroups = [ "piqueld" ];
}
```

## Follow a channel

The flake's `stable` and `nightly` tags each point at their channel's newest
build: the latest release, or the latest nightly build of `main`. Follow one
with your flake's input, and update to its newest build with
`nix flake update piqueld`, then rebuild:

```nix
{
  inputs.piqueld.url = "github:sourceorigin-dev/piqueld/stable";
  # Or the nightly builds of main:
  # inputs.piqueld.url = "github:sourceorigin-dev/piqueld/nightly";
}
```

The daemon setting `updates.channel` tells the daemon which channel's newer
builds to tell you about. Pin it to the channel you follow:

```nix
{
  services.piqueld.daemonSettings.updates.channel = "stable";
  # Or, following the nightly builds:
  # services.piqueld.daemonSettings.updates.channel = "nightly";
}
```

See [updating piqueld](../operations/updates.md#choose-a-channel).

## Update without rebuilding

By default, the flake decides the version piqueld runs, and updating it means
updating the flake and rebuilding the system. With managed updates, piqueld
installs its own updates instead, like a host the install script set up: from
the dashboard's **Update** button, `piquelctl update apply`, or
`sudo piqueld update` on the host. Managed updates need an `x86_64-linux`
host, the only platform with release builds, and the default `runtimeDir`,
`/run/piqueld`, where the updater takes requests:

```nix
{
  services.piqueld.managedUpdates = true;
  # The channel whose builds it installs, stable by default:
  services.piqueld.daemonSettings.updates.channel = "nightly";
}
```

It installs the builds of the channel the daemon setting `updates.channel`
names. Managed updates leave the configuration and systemd units at the
version in your flake. If **Connect** on the **Tailscale** card is disabled
because piqueld can't find Tailscale, update the piqueld flake input and
rebuild NixOS. Older modules add Tailscale to the service's `PATH` only
when you set `settings.tailscale.enabled`.

Builds go to
`/var/lib/piqueld-builds`, and the service runs the current one, or the
flake's package before the first update; `piqueld` and `piquelctl` on the
host are the running build's. A rollback returns to the build before, and
from the first update, to the package. When a build doesn't start after
updating the database, it restores the backup it took before, with its own
`piqueld restore-compatible`, and goes back; see
[updating piqueld](../operations/updates.md).

Rebuilding keeps the build piqueld installed, unless you update the flake to
a newer version, by version number: the service then runs the package until
piqueld installs a newer build. It also runs the package while the installed
build rejects the configuration, such as a setting newer than the build. As
the package runs instead of an older build, piqueld refuses to install or
roll back to one, and while it runs instead, offers no rollback: roll back
the system to go back. To give the version back to the
flake for good, set `managedUpdates` to false and rebuild, once the build
piqueld runs hasn't updated the database past what the flake's version
reads.

## Daemon and CLI

The default package embeds the dashboard. `services.piqueld.package` can select
`inputs.piqueld.packages.${pkgs.system}.daemon` for API-only operation.
The default module installs the CLI when the daemon is enabled; set
`programs.piquelctl.enable = false` to omit it. For a remote-management machine
with only the CLI, import `inputs.piqueld.nixosModules.piquelctl` and enable
`programs.piquelctl`. This module does not enable Docker or create the daemon
service or user.

Connection profiles use the same typed-settings style as the daemon:

```nix
{
  imports = [ inputs.piqueld.nixosModules.piquelctl ];
  programs.piquelctl = {
    enable = true;
    settings.default = "production";
    settings.profiles.production = {
      url = "http://127.0.0.1:7845";
      timeout = "2m";
    };
  };
}
```

Each profile must set exactly one of `socket` or `url`; `timeout` is optional.
`settings.default`, also optional, names the profile `piquelctl` uses when
neither `--profile` nor `PIQUELD_PROFILE` selects one.
The module writes `/etc/piqueld/profiles.toml` and installs `piquelctl`.
Every user and every CLI build, including `cargo run -p piquelctl`, discovers
these profiles without environment setup. User profiles can add or replace named
system profiles; `--profiles-file` and `PIQUELD_PROFILES_FILE` bypass discovery.
Run `piquelctl profiles` to see the effective names and endpoints.

For nix-darwin, import `inputs.piqueld.darwinModules.piquelctl` and use the same
`programs.piquelctl` options. The shared CLI module does not require the daemon.

Profile settings enter the public Nix store and must not contain credentials.

The module runs [`piqueld check-config`](configuration.md) on the generated
file while building the system, so an invalid setting fails `nixos-rebuild
build` instead of `piqueld.service`. Credentials are not read during the check.
Set `services.piqueld.checkConfig = false;` when the package cannot run on the
build machine, such as when cross-compiling.

[Daemon settings](../operations/settings.md), such as
`retention.event_days`, change from the dashboard or `piquelctl settings`,
which keep them in the daemon's database across generations. To pin one
instead, set it in `daemonSettings`, by section and setting, which the module
writes to the configuration file's `[settings]` table:

```nix
services.piqueld.daemonSettings = {
  retention.audit_days = 730;
  previews.max_total = 50;
};
```

The dashboard, `piquelctl` and the API then show the setting as set in the
configuration file, and refuse to change it. To pin a setting that allows no
limit, such as `auth.max_token_days`, to none, set it to `"none"`; `null`
isn't accepted. `piqueld check-config` checks each value while the system
builds, so an unknown setting or a value it doesn't take fails the build.

`dataDir` defaults to `/var/lib/piqueld`, with mode `0700`, holding `piqueld.db`.
The daemon keeps the backups it takes before an upgrade in its `backups`
directory. Set `services.piqueld.restoreCompatible = true;` to run
[`piqueld restore-compatible`](../operations/backups.md#roll-back) as the
`piqueld` user before each start: after a system rollback to a generation
that also sets it, it restores the newest backup that generation's piqueld
can open, and moves the state it replaces into `dataDir`'s
`rolled-back-<time>` directory. It does nothing while piqueld can open the
database. With it, the unit's start timeout is 15 minutes, room to copy and
check a large database.
Without it, roll back by hand with `piqueld restore`, as the `piqueld` user,
with `--data-dir`, which doesn't read the configuration.
The module puts the daemon's package, with `piqueld`, on the system `PATH`.
`runtimeDir` defaults to `/run/piqueld`, prepared by systemd with mode `0750`.
The socket is `/run/piqueld/piqueld.sock`, owned by `piqueld:piqueld` with mode
`0660`. After logging in again to refresh group membership, users can connect
to the socket without sudo. Membership permits only a socket connection; run
`piquelctl login` to authenticate an account before `piquelctl status` or other
API operations. It grants no direct access to private state or permission to
replace the socket. Root (`sudo piquelctl …`) and the `piqueld` user act as the
[host operator](../accounts/recovery.md#the-host-operator) without logging in.
Only the existing `piqueld.service` is needed; no proxy or socket unit is required.

Custom `dataDir` values must be dedicated directories below `/var/lib`, without
`:` or `,`. Custom `runtimeDir` values must be dedicated directories below
`/run`, and rule out managed updates. Configure
CLI profiles or `--socket` explicitly when overriding this default.
The module enables Docker and grants the service user Docker access, which is
host-administrative authority. To run Docker some other way, set
`virtualisation.docker.enable = false;` and point `settings.docker.socket` at
a socket the `piqueld` user can reach. The service starts after Docker but does not
require it: a Docker failure or restart leaves piqueld serving, and it resumes
deploying once Docker is back. The module opens no firewall port, and
`networking.firewall` doesn't govern the HTTPS gateway's ports 80 and 443,
which Docker publishes through its own iptables rules: see
[enabling the gateway](../networking/routes.md#enable-the-gateway). Plain HTTP is
disabled by default. Set `settings.server.listen_mode = "localhost";` to
serve plain HTTP on loopback for local access or
[your own reverse proxy](../getting-started/install.md#your-own-reverse-proxy).
Until it is on, or a tailnet node serves the dashboard, `sudo piquelctl setup`
prints no link: it says which of these to configure instead.

For remote HTTPS access, [connect a tailnet node](../networking/tailscale.md)
in Settings or configure it at startup as shown below. In this example,
piqueld runs a dedicated, unprivileged `tailscaled` from
`services.tailscale.package` rather than using the host's, and its state lives
in `dataDir`. The host does not need `services.tailscale.enable`:

```nix
services.piqueld.settings.tailscale = {
  enabled = true;
  hostname = "piqueld"; # https://piqueld.<tailnet>.ts.net
  auth_key_file = config.age.secrets.piqueld-ts-auth-key.path; # first login only
};
```

`settings.auth.public_url` defaults to the node's HTTPS URL. See
[the tailnet node](configuration.md#tailnet-node) for details.

`settings.tailscale.enabled` and `settings.ingress.tunnel.enabled` default to
`null`, which leaves the node and the tunnel to Settings and `piquelctl`.
`true` sets them from your configuration, and `false` turns them off, even
ones connected in Settings, which stay saved. See
[turning the node off](configuration.md#turning-the-node-off) and
[keeping tunnels off](../networking/cloudflare.md#keep-tunnels-off-from-the-configuration-file)
before you set `false`.

`settings` declares typed options for `server.listen_mode`, `server.port`,
`server.allowed_hosts`, `auth.public_url`, `tailscale.enabled`,
`tailscale.hostname`, `tailscale.auth_key_file`, `tailscale.https_port`,
`docker.socket`, `docker.auto_initialize_swarm`,
`docker.swarm_address`, `machines`, `build.parallel`, `build.builder`, `build.repository` (set both, which pins the build machine, or neither),
`ingress.enabled`, `ingress.public_addresses`, `ingress.acme.directory`,
`ingress.acme.email`, `ingress.private.enabled`, `ingress.private.hostname`
(pins the apps node's name; unset, you rename it in Settings),
`ingress.private.auth_key_file` (passed as a systemd credential, like the
other `_file` settings), `ingress.private.dashboard_hostname`,
`ingress.tunnel.enabled`, `ingress.tunnel.credentials_file` (also a systemd
credential, required while the tunnel is enabled), `ingress.webhook_hostname`,
`ingress.mcp_hostname`,
`dns.providers`, `notifications.destinations`, `github.app`,
`checkouts.max_bytes`,
`checkouts.ssh_hosts`, `checkouts.ssh_repositories` (each `private_key_file` a systemd credential),
`telemetry.endpoint`, `telemetry.headers_file` (a systemd credential), and
`telemetry.containers`, with the daemon's defaults. Unknown settings are
rejected; [daemon settings](daemon-settings.md) go in `daemonSettings`, as
above.

Pin public and private traffic with `daemonSettings.ingress.public` and
`daemonSettings.ingress.private`, or leave them unset to control
[both switches in Settings](../operations/settings.md#serve-deployed-routes).
Setting either one, even to `false`, pins it. `settings.ingress.enabled` and
`settings.ingress.private.enabled` are their
[former names](../operations/settings.md#former-switch-names), and still pin
them; setting a former and a current name together is refused. Likewise, leave
`settings.build.parallel` and `settings.checkouts.max_bytes` unset to change
[how many images build at once](daemon-settings.md#buildparallel) and
[the disk Git checkouts take](daemon-settings.md#checkoutsmax_bytes) from the
dashboard or `piquelctl settings`; setting one pins it. To automate Tailscale Services
with a file pin, use `settings.ingress.private.services.oauth_client_id`,
`oauth_client_secret_file` and `tag` together.

[Notification destinations](../operations/notifications.md) are
`settings.notifications.destinations`. Keep each webhook URL in a file
outside the Nix store. Set `url_file` to its absolute path. systemd passes
the file to the daemon as the `notification-<name>` credential.
Options left null keep the daemon's
defaults, and an empty list declares none, leaving destinations to the
dashboard and `piquelctl notification`:

```nix
services.piqueld.settings.notifications.destinations = [
  {
    name = "ops";
    kind = "slack";
    url_file = config.age.secrets.ops-webhook.path;
    categories = [ "build_failures" "deployment_failures" "recovery" ];
  }
];
```

An existing [GitHub App](../applications/github.md#set-an-existing-app-in-the-configuration-file)
is `settings.github.app`. Its private key and webhook secret are passed to
the daemon as the `github-app-key` and `github-webhook-secret` systemd
credentials, so neither enters the Nix store. Leave it null to connect the
app in the dashboard:

```nix
services.piqueld.settings.github.app = {
  id = 123456;
  slug = "piqueld-example";
  owner = "example";
  organization = true;
  private_key_file = config.age.secrets.github-app-key.path;
  webhook_secret_file = config.age.secrets.github-webhook-secret.path; # optional
};
```

[Telemetry export](../operations/telemetry.md) pushes traces, metrics
and logs to an OTLP/gRPC collector, along with the
[logs and resource usage of every container](../operations/telemetry.md#what-piqueld-sends)
unless the daemon setting
[`telemetry.containers`](daemon-settings.md#telemetrycontainers) is off.
`containers = false` pins it off; leave it unset to change it from the
dashboard or `piquelctl settings`. A collector token goes in `headers_file`, which
systemd passes to the daemon as the `otlp-headers` credential:

```nix
services.piqueld.settings.telemetry = {
  endpoint = "https://otel.example.com:4317"; # or "unix:///run/otel/otlp.sock"
  headers_file = config.age.secrets.otlp-headers.path; # `authorization: Bearer …`
};
```

[DNS providers](configuration.md#dns-providers) take their credentials only as
files:

```nix
services.piqueld.settings = {
  ingress.acme.email = "admin@example.com"; # optional
  dns.providers = [
    {
      name = "cloudflare"; # optional: needed to manage a Cloudflare Tunnel
      kind = "cloudflare";
      api_token_file = config.age.secrets.cloudflare-dns-token.path;
      manage_records = true; # optional: maintain routes' DNS records
    }
    {
      kind = "ovh";
      endpoint = "ovh-eu";
      application_key_file = config.age.secrets.ovh-application-key.path;
      application_secret_file = config.age.secrets.ovh-application-secret.path;
      consumer_key_file = config.age.secrets.ovh-consumer-key.path;
    }
  ];
};
```

A `name` [replaces the stored account](configuration.md#name-a-provider) of
that name.

[SSH repositories](../applications/git-builds.md#read-private-repositories-over-ssh)
share server trust. Each receives its own deploy key.

```nix
services.piqueld.settings.checkouts.ssh_hosts = [
  {
    host = "github.com";
    host_keys = [ "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl" ];
  }
];
services.piqueld.settings.checkouts.ssh_repositories = [
  {
    repository = "git@github.com:example/notes.git";
    private_key_file = config.age.secrets.notes-deploy-key.path;
  }
];
```

Settings enter the world-readable Nix store, so credentials are only accepted
as `_file` settings taking a host path, such as an agenix or sops-nix secret:
the Tailscale auth key as `auth_key_file`, DNS provider credentials as
their `_file` settings, and SSH deploy keys as `private_key_file`. The module passes every `_file` path to systemd
`LoadCredential=`: systemd reads the file as root and hands the service a
private copy, so the secret can stay root-only. Restart piqueld after a secret
changes.

The module always supplies
`server.data_dir` from `dataDir` and `server.runtime_dir` from `runtimeDir`. Git, SSH, and Docker executables
are present on the service PATH. Configure SSH credentials and known hosts for
the service user, not the interactive operator; host home directories are protected.

## Machines

With `settings.docker.swarm_address` set, the module opens the Swarm's ports
on `swarmInterface`, `tailscale0` by default: 2377/tcp, 7946/tcp, 7946/udp
and 4789/udp. `settings.machines` declares
[machines](configuration.md#machines) by name, read-only in the dashboard
and `piquelctl`:

```nix
services.piqueld.settings.machines = {
  host.previews = { }; # keep running previews on the host
  nixosbtw = {
    docker = "tcp://nixosbtw.example.ts.net:2375";
    previews.previews = 5;
    priority = 10;
    alert = false;
  };
};
```

[Adding machines](../operations/machines.md) walks through it.

`inputs.piqueld.nixosModules.piqueld-machine` sets up another machine that
joins the host's Swarm. Import it on that machine, not on the host:

```nix
services.piqueld-machine = {
  enable = true;
  manager = "100.64.0.1"; # the host's docker.swarm_address
  address = "100.64.0.2"; # this machine's tailnet address
  interface = "tailscale0"; # the default
  port = 2375; # the default
  joinTokenFile = config.age.secrets.piqueld-machine-token.path;
};
```

It enables Docker, listening on loopback at `port` too, without TLS, and
`piqueld-machine-serve.service` exposes that port on the machine's tailnet
name with Tailscale Serve, as TCP. The host adds the machine with
`tcp://<tailnet name>:<port>`. The engine takes no credentials, so the
tailnet's access rules should let only the host reach it.
`piqueld-machine-join.service` joins the Swarm once, as a worker advertising
`address`, with the worker join token from `joinTokenFile`, passed as a
systemd credential. It tries again every 30 seconds until it joins. The
module opens 7946/tcp, 7946/udp and 4789/udp on `interface`, and requires
`services.tailscale.enable`.

## Build machine and build registry

Two modules set up the machines a host with a [build
machine](configuration.md#build-machine) uses, as [building on another
machine](../applications/build-machine.md) describes; the default module
includes neither. Import `piqueld-builder` on the build machine, not on the
host. The build registry can run on the build machine, on the host, on
another machine, or be any other registry.

`inputs.piqueld.nixosModules.piqueld-builder` runs the build machine's BuildKit
daemon:

```nix
services.piqueld-builder = {
  enable = true;
  port = 1234; # the default
  cacheSize = "20GB"; # the default
  emulatedSystems = [ "aarch64-linux" ]; # none by default
};
```

It runs `buildkitd.service` as the `buildkit` user, without root privileges,
through RootlessKit, with an automatically allocated range of subordinate IDs.
Build steps get their own network namespace, through slirp4netns, which
doesn't reach the machine's loopback. Its state and build cache are in
`/var/lib/buildkit`, and it removes the least recently used cache beyond
`cacheSize`. `package` selects the BuildKit package. `emulatedSystems` sets
`boot.binfmt.emulatedSystems`, with static emulators, which work inside build
containers, unless `boot.binfmt.preferStaticEmulators` is set to `false`.

`inputs.piqueld.nixosModules.piqueld-registry` runs a build registry:

```nix
services.piqueld-registry = {
  enable = true;
  port = 5000; # the default
  garbageCollectDates = "Sun 04:00"; # the default
};
```

It enables `services.dockerRegistry` on loopback, with deletes enabled, so its
storage and package are that module's options. `docker-registry-collect.service`
runs at `garbageCollectDates`, or when the machine is next on if it was off
then: it stops the registry, frees the layers no remaining image uses, and
starts it again. The module refuses
`services.dockerRegistry.enableGarbageCollect`, which collects while the
registry accepts pushes.

Both listen on loopback only. `buildkitd-tailnet.service` and
`docker-registry-tailnet.service` expose them on the machine's tailnet name
with Tailscale Serve, BuildKit over TLS and the registry over HTTPS, both with
the tailnet's certificate, and remove their Serve entries when they stop. Both
modules require `services.tailscale.enable`, and open no firewall port. The
host names that BuildKit as `build.builder = "tls://<tailnet name>:1234"`.

## Packages

Nix packages and development shells support x86_64 Linux and aarch64 macOS,
where only the CLI package is available. Each package installs the manual
pages of its programs, `piqueld(8)` and `piquelctl(1)`, and the CLI's shell
completions. Configuration and
package changes require rebuilding NixOS; application state remains under
`dataDir`.
