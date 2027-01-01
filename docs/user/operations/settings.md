# Changing daemon settings

Daemon settings are your installation's policy: how long history and the
audit trail are kept, how many previews may exist, how often piqueld checks
for drift. Change them from the dashboard or `piquelctl`, and they apply at
once, without restarting the daemon.

The **Settings** page also connects the services piqueld uses, such as a
DNS provider or a build machine; see
[where each setting lives](#where-each-setting-lives). A few settings
describe the host itself, such as its listeners and its Docker socket. Those
only change in the [configuration file](../reference/configuration.md), with
a restart.

## Check connections on iPhone

From **Administration → Connections**, use the **Section** menu to
switch views. **Network** shows the dashboard, MCP and webhook addresses.
Choose **DNS** for provider accounts and certificates. With `system:read`, inspect the tailnet, DNS provider health,
certificate expiry and telemetry. **Check DNS providers** refreshes provider
health and needs `system:operate`. Use **Capacity** to compare preview
usage with installation limits. Search **Host** for a listener or directory.
Host settings change in the configuration file and need a restart.

With `settings:manage`, tap **MCP** or **GitHub pushes** under **Network**
to change or remove a public hostname. **Check hostname** previews a
webhook change. Saving a different hostname restarts the daemon. Update
the GitHub App on GitHub too when prompted.

Tap **Public DNS** and enter IP addresses separated by spaces or newlines.
Tap **Preview DNS records** to review each record before **Save addresses**.
Clearing or resetting the addresses leaves current records in place and
stops keeping them up to date. Host configuration takes precedence.

Under **Tailscale**, expand **Capabilities** to check private routes and
token bindings. With `settings:manage`, expand **OAuth client** to save
a client and optional node tag, then enter a dashboard node name and tap
**Connect dashboard node**. If prompted, sign in with Tailscale. Connecting
leaves the dashboard address unchanged. Switch away from the node’s
address before disconnecting it.

For other connection changes, open **Configure connections** and verify your
dashboard account. Tap **Done** to return and refresh.

## Before you start

- Reading the daemon settings needs `system:read` or `settings:manage`.
- Changing and resetting them needs `settings:manage`. It can shorten how
  long the audit trail is kept, so granting it needs a recent passkey
  sign-in, like `accounts:manage`; see
  [permissions](../accounts/permissions.md).
- Reading the host's settings needs `system:read`. With only
  `settings:manage`, **Settings** has no **Host** tab, and `piquelctl
  settings` lists only the daemon settings.

## Change settings on iPhone

From the overview, tap **Administration** → **Settings**. Search by
label, section or key. **Changed** lists overrides and **Configured**
lists settings pinned by the host. Tap a row to compare its value with
the default. Choose a value or **Reset to default**, check the installation
and any interruption or pruning warning, then confirm. Resetting a
retention period cannot recover records already removed.

## See the settings

In the dashboard, open **Settings** under System. Its tabs group the
settings by what they affect; see
[where each setting lives](#where-each-setting-lives).

On **General**, **Resources** and **Retention**, select **Find settings** to
filter the tab by name, section or key. Escape clears the search.
Each section of daemon settings, such as
**History** or **Previews**, lists the name, key and current value of
each setting. Hover over the question mark, focus it or tap it to see what
the setting does. Escape hides the explanation. Changed values show their
default and a reset button.

![Retention settings after saving Application events (days) at 30, with its default of 90 and a reset button](../../images/operations/settings.png)

On your machine, `piquelctl settings` lists the daemon settings, after the
host's if you have `system:read`, with where each value comes from:

- **default**: nobody changed it.
- **changed**: someone changed it from the dashboard, `piquelctl` or the API.
- **configuration file**: the daemon's configuration file sets it, so it
  can't be changed here.

```console
piquelctl settings
```

```text
…
History:
  retention.finished_operation_days: 10 (default)
  …
  retention.event_days: 30 (changed)
  …
  retention.audit_days: 365 (default)
…
```

Show one setting with its range, default and what it does:

```console
piquelctl settings get retention.event_days
```

### Where each setting lives

| Tab | What it holds |
| --- | --- |
| **General** | **Updates**, **Authentication**, **Reconciliation** and **Telemetry**, with links to the Agents page and, with `system:read`, the Notifications page |
| **Networking** | The **Ingress** switches, the dashboard, [MCP](../networking/mcp.md) and [webhook](../networking/webhooks.md) addresses, the [public addresses](../networking/dns-records.md#set-the-public-addresses) and the [certificate authority](../networking/wildcards.md#choose-the-certificate-authority) |
| **Connections** | The services piqueld uses, listed below |
| **Resources** | **Builds**, **Previews**, **Git checkouts** and **Local snapshots** |
| **Retention** | The settings that keep history and images, which keeping less deletes: **History**, **Build output** and **Images** |
| **Host** | What only the configuration file sets, read-only: the state directory, API socket, HTTP listener and allowed hosts, the Docker socket, the dashboard node's HTTPS port, and where update feeds come from |

**Connections** has a card for each service. The card shows the one in use,
whether you connected it here or the configuration file sets it:

- **[GitHub](../applications/github.md)**: the GitHub App for private
  repositories and deploying on push.
- **[SSH repositories](../applications/git-builds.md#read-private-repositories-over-ssh)**:
  repositories read over SSH, with their deploy keys and trusted server keys.
- **DNS providers**: [Cloudflare](../networking/cloudflare.md#set-it-up) and
  [OVH](../networking/ovh.md#set-it-up) accounts. Those marked **Read-only**
  come from the
  [configuration file](../reference/configuration.md#dns-providers). A saved
  account is unused while the file has a provider of the same name.
- **[Cloudflare Tunnel](../networking/cloudflare.md#create-the-tunnel)**: the
  tunnel that carries public routes without opening ports 80 and 443.
- **[Tailscale](../networking/tailscale.md)**: the dashboard's tailnet node
  and the OAuth client for
  [Tailscale Services](../networking/private-routes.md#use-a-tailscale-service-instead-of-a-domain).
- **[Build machine](../applications/build-machine.md)**: another machine that
  builds images instead of this host.
- **[Telemetry collector](telemetry.md#set-the-collector-from-the-dashboard)**:
  where piqueld exports its traces, metrics and logs.

Connections change without a restart. Changing the dashboard's, MCP or webhook
address restarts piqueld.

## Change a setting

> Before shortening retention, save any history you still need. The next
> pruning pass can delete older records. Raising the limit again can't
> bring them back.

Note the current value and its source. To undo a change to a custom value,
enter that value again. [Reset](#reset-a-setting) returns to the default.

In the dashboard, select a value to open **Edit setting**. Enter a number
or choose an option and select **Save**. You can also press Enter in a
number field. Escape or **Cancel** discards your edit. A switch saves as
soon as you change it. Leave **Longest token lifetime (days)** empty to
set no limit.

With `piquelctl`:

```console
piquelctl settings set retention.event_days 30
```

Settings that allow no limit take `none`, switches `true` or `false`, and
choices one of their values:

```console
piquelctl settings set auth.max_token_days none
piquelctl settings set ingress.traffic false
piquelctl settings set build.unavailable local
```

The new value applies at once. Pruning uses new retention periods on its next
pass, the reconciliation scan and image cleanup move to their new interval,
new previews, tokens and uploads are checked against the new limits, the
gateway starts or stops counting traffic, and the next build follows
`build.unavailable`. A new `build.parallel` starts waiting builds at once
when raised; lowered, it lets running builds finish and starts the next only
once fewer run. When you raise `checkouts.max_bytes`, waiting Git
checkouts can use the extra space immediately. Checkouts reserve space in
the order they request it, so a smaller checkout waits behind a larger one
even if it would fit. Lowering the limit keeps held checkouts and refuses
any waiting checkout larger than the new limit, regardless of its place in line.
Lowering a limit never removes what already exists: existing previews keep
running, and existing tokens keep their lifetime.

Keeping less history does remove it. Lowering a setting under **History**,
or **Output kept (days)**, deletes what the new value no longer keeps the
next time piqueld prunes, and nothing brings it back. The dashboard asks you
to confirm such a change, and a reset that does the same. `piquelctl settings
set` doesn't ask.

Lowering how many deployments keep their images, under **Images**, removes
images too, at the next cleanup: from this host, and with a build machine,
from its registry for good. A deployment whose images are gone can't be
restored from this host, or, once the registry has deleted them, at all.
Lowering `images.keep_deployments` also lets history keep fewer
deployments. The dashboard asks you to confirm these changes too.

[Renaming the apps node](../networking/tailscale.md#rename-the-apps-node)
interrupts private routes for a few seconds. The dashboard and `piquelctl`
both ask you to confirm it, and a reset. In a script, pass `--yes`.

Every change is recorded in the [audit trail](audit.md), with the old and the
new value.

[Daemon settings](../reference/daemon-settings.md) lists every setting, with
its range and default.

Some settings apply only with what the installation has:
`build.unavailable` needs a [build machine](../applications/build-machine.md).
Without one, the dashboard shows its value without a field, `piquelctl
settings` says what it needs, and changing it fails with
`setting_unavailable`. A value changed while the build machine was there can
still be reset.

## Serve deployed routes

Public and private traffic are two independent switches. Turn on either,
both or neither: piqueld runs its gateway while either is on.

| Public traffic | Private traffic | What runs |
| --- | --- | --- |
| Off | Off | Nothing. No route is served. |
| Off | On | Private routes on your tailnet. Ports 80 and 443 stay closed. |
| On, ports 80 and 443 | Off or on | Public routes on the host's ports, plus private routes when on. |
| On, Cloudflare Tunnel | Off or on | Public routes through the tunnel, plus private routes when on. Ports 80 and 443 stay closed. |

Before turning public traffic on, check which routes are public. Turning it
on serves deployed public routes, including ones deployed while it was off.
Those routes can take several reconciliation scans to come online while
piqueld attaches the applications to the gateway network. Turning a switch
off stops that kind of route and keeps it saved. With both off, piqueld also
removes its managed DNS records and managed Tailscale Services.

1. Open **Settings** → **Networking** → **Ingress** and turn on **Public
   traffic**, **Private traffic**, or both. Public traffic uses ports 80 and
   443 unless a [Cloudflare Tunnel](../networking/cloudflare.md) is
   selected.
2. Check **Overview** → **System status** for the **Public traffic** and
   **Private traffic** rows. For a pending device login, see
   [Tailscale](../networking/tailscale.md).

![The Ingress section with the public traffic, private traffic and traffic counting switches](../../images/networking/ingress.png)

On your machine, use the same switches with `piquelctl`.

```console
piquelctl settings set ingress.public true
piquelctl settings set ingress.private true
piquelctl settings get ingress.private
```

Set a switch to `false` to stop it. Resetting it restores the default, off.
`piquelctl tunnel status` shows how public traffic arrives. The
[HTTP API](../reference/api.md) takes `{"value":true}` at
`PUT /api/v1/system/settings/ingress.public` and
`PUT /api/v1/system/settings/ingress.private`.

The file can pin these switches under `[settings.ingress]` as `public` and
`private`. Use one spelling per switch: setting two fails, naming them. A
private dashboard hostname requires private traffic pinned on, so you can't
turn off access to it from the dashboard.

### Former switch names

Before public and private traffic were independent, `ingress.enabled` turned
every route on or off, and `ingress.private_enabled` added private routes
while it was on. piqueld still takes the former names:

- `piquelctl settings` and the API take `ingress.enabled` and
  `ingress.private_enabled` as `ingress.public` and `ingress.private`. Setting
  `ingress.enabled` to `false` now stops only public routes: turn
  `ingress.private` off too to stop every route.
- In the configuration file, `[ingress] enabled` and `[settings.ingress]
  enabled` pin `ingress.public`, and `[ingress.private] enabled` and
  `[settings.ingress] private_enabled` pin `ingress.private`. `[ingress]
  enabled = false` still stops private routes too, unless `[settings.ingress]
  private` sets private traffic.
- On its first start, piqueld moves values saved under the former names. A
  private switch saved while every route was off is dropped, so private
  traffic stays off, at its default, and nothing starts serving.

## Reset a setting

A changed setting goes back to its default with the reset button beside its
field in the dashboard, which then says what the value was, or:

```console
piquelctl settings reset retention.event_days
```

## Pin a setting in the configuration file

To keep a setting at one value, so that nobody changes it from the dashboard,
`piquelctl` or the API, set it in the daemon's configuration file, under
`[settings]` and its section, then restart the daemon:

```toml
[settings.retention]
audit_days = 730
```

On NixOS, set the same value in the [module](../reference/nixos.md) and
rebuild the system.

```nix
services.piqueld.daemonSettings.retention.audit_days = 730;
```

In the dashboard, the setting shows its value without a field, with **Set in
the configuration file** under it. `piquelctl settings` shows its source as
**configuration file**. Changing or resetting it fails with
`setting_configured`.

A value changed through the API before stays stored, unused, while the file
sets the setting. The dashboard names it under the value, as in **Set in the
configuration file, over 30**, and `piquelctl settings` as `overrides stored 30`.
Remove the setting from the file and restart the daemon, and that value
applies again; without one, the default does. For example, with
`retention.audit_days` changed to 730 and pinned to 1095 in the file, the
daemon keeps 1095 days. Unpinning it brings back 730, and resetting it then
brings back the default, 365.

To pin a setting that allows no limit, such as `auth.max_token_days`, to none,
write `"none"`:

```toml
[settings.auth]
max_token_days = "none"
```

This isn't the same as leaving it out, which keeps the limit set through the
API, if any.

Starting the daemon, and `piqueld check-config`, check each value as a change
through the API is checked, and fail naming the setting for an unknown one, a
value it doesn't take, or one needing what the installation lacks.

## Check that it works

`piquelctl settings get <key>` shows the value in effect, its source, any
value the configuration file overrides, and whether a change applies at once
or after a restart. The
[audit trail](audit.md) shows who changed it, and when:

```console
piquelctl audit
```

## Troubleshooting

- **`setting_invalid`.** The value is out of the setting's range. The error,
  and `piquelctl settings get <key>`, say which values it takes.
- **`setting_unavailable`.** The installation lacks what the setting needs,
  such as a build machine for `build.unavailable`.
- **`setting_configured`.** The daemon's configuration file sets the
  setting. Change it in the file, then restart the daemon.
- **`setting_unknown`.** No setting has this key. `piquelctl settings` lists
  them.
- **`permission_denied`.** Changing a setting needs `settings:manage`, and
  reading them `system:read` or `settings:manage`.
- **The Host tab is missing.** It needs `system:read`.
