# Connecting piqueld to Tailscale

Use Tailscale to open the dashboard, reach a private application, or both.
You can do either without buying a domain. Choose the address you want
before you connect a device.

| You want to open | Where to start | What serves it |
| --- | --- | --- |
| `https://piqueld.tail1234.ts.net` | [Connect a dedicated node](#connect-a-dedicated-node) | A device for the dashboard and API |
| `https://notes.tail1234.ts.net` | [Connect Tailscale Services](private-routes.md#use-a-tailscale-service-instead-of-a-domain) | The apps node hosting `svc:notes` |
| `https://admin.example.com` | [Use your own domain](private-routes.md#set-it-up) | The apps node and a certificate issued through your DNS provider |
| `https://dashboard.example.com` | [Serve the dashboard on your own domain](private-routes.md#serve-the-dashboard-on-your-own-domain) | The apps node forwarding to piqueld |

Replace `tail1234.ts.net` with your tailnet's DNS name. The **Tailscale**
card in **Settings** → **Connections** connects the dashboard node, the
OAuth client that manages private application names, or both. It lists how
ready each capability is: the dashboard node, the apps node, Tailscale
Services and tailnet-bound tokens, each with what to do next.

The apps node, usually `piqueld-apps`, carries private traffic to the gateway.
One device can host many Services. Each Service has its own address, but
still needs a device to receive connections. You can give that device
different access rules from the dashboard. If you only need private apps,
you can leave the dashboard node out. If you only need the dashboard on
its own tailnet name, leave ingress off.

## Before you start

- Enable [MagicDNS and HTTPS certificates](https://tailscale.com/kb/1153/enabling-https)
  for your tailnet. Choose names you can disclose. Public certificate
  transparency logs can reveal names even when the services are private.
- Install the `tailscale` CLI and `tailscaled` on the daemon's `PATH`. The
  NixOS module provides both. If **Connect** is disabled in the dialog,
  check the program named on the **Tailscale** card.
- Have a way back in, such as the host's Unix socket, before changing the
  address you're using. Run `piquelctl` on the host as the
  [host operator](../accounts/recovery.md#the-host-operator) or on a machine
  already signed in to piqueld.
- Reading **Settings** needs `system:read` or `settings:manage`. Connecting
  devices, seeing pending login links and changing settings need
  `settings:manage`.
  Keep login links private. Whoever opens one can choose the tailnet
  the device joins.

## Connect a dedicated node

1. Open **Settings** → **Connections** → **Tailscale** and select
   **Connect**, or **Edit** if an OAuth client is already stored.
2. Enter a single label in **Dashboard node name**, such as `piqueld`. The
   [apps node's name](#rename-the-apps-node) (`piqueld-apps` by default)
   is reserved even while private traffic is off. To skip the login link, also
   [connect an OAuth client](#log-nodes-in-without-a-link). Select
   **Connect** (**Save** when editing).

   ![Connect Tailscale with the dashboard node's name and the preview of its address](../../images/networking/tailnet-dedicated.png)

3. On the **Tailscale** card, select **Log in the dashboard node**. Open the
   link in your browser, sign in to the intended tailnet and approve the
   device if your policy requires it. You don't paste the URL into piqueld.

   If both devices are waiting, each has its own link. **Log in the apps
   node** connects the gateway for private routes.

   ![The Tailscale card with separate login buttons for the dashboard and the apps node, and what each capability needs](../../images/networking/tailnet-login.png)

4. Return to the card. Once it shows **Address**, open that link from a
   device on the tailnet. Use the address shown, including any port.

With the CLI, run the following command and open the login link it prints.
It waits for the node and prints the final address.

```console
piquelctl tailnet connect piqueld
```

If you close the terminal or tab, reopen **Tailscale** or run
`piquelctl tailnet status`. The pending link stays available until the node
signs in. piqueld remembers your choice across restarts.

### Log nodes in without a link

A Tailscale OAuth client with a tag lets piqueld log its nodes in itself.
It mints a single-use, preauthorized key carrying the tag for a node that
has no login, so neither the dashboard node nor the apps node shows a
login link. The same client manages
[Tailscale Services](private-routes.md#use-a-tailscale-service-instead-of-a-domain).

In **Settings** → **Connections** → **Tailscale**, select **Connect** or
**Edit**, then **Log nodes in with an OAuth client** (**Change the OAuth
client** once one is stored). Fill in **OAuth client ID**, **OAuth client
secret** and **Tag**, and select **Connect** or **Save**. piqueld checks the
client with Tailscale before it stores the secret, encrypted.

![The Connect Tailscale dialog with the OAuth client's ID, secret and tag](../../images/networking/tailnet-services.png)

With the CLI:

1. In the [Tailscale admin console](https://login.tailscale.com/admin/settings/oauth),
   create an OAuth client with write access to **Services**, **Devices
   Core** and **Auth Keys**, and assign it a tag such as `tag:piqueld`.
   Your tailnet policy must let the client own that tag.
2. On the host, save the client secret to a file only you can read.
3. Connect the client and the node in one step:

   ```console
   piquelctl tailnet connect piqueld --client-id <client-id> \
     --client-secret-file ./oauth-secret --tag tag:piqueld
   ```

   piqueld checks the client with Tailscale and stores it before starting
   the node. The command waits and prints the node's address.

The node joins as a tagged device: it belongs to no user, and your tailnet
policy's rules for the tag decide who reaches it. If piqueld can't mint a
key, the node falls back to a login link, and the daemon log says why. If
Tailscale refuses a minted key, the node fails: check the client's **Auth
Keys** scope and its tag, then select **Connect again**. A
node already waiting for a login starts again when you connect a tagged
client. A node with a saved login keeps it.

### Choose where passkeys work

Connecting a node while piqueld runs leaves the existing sign-in address
unchanged. The node is ready, and the **Tailscale** card says that passkeys
don't work at its address. To sign in there instead,
[move the dashboard](moving-the-dashboard.md):

```console
piquelctl addresses move-dashboard --tailscale
```

### Start the daemon with a dedicated node

Choose this mode when the node must be ready before piqueld starts.
It uses the same dedicated device, saved state and HTTPS forwarding as a
dedicated node connected in Settings. The difference is when piqueld needs
the address.

| | Connected in Settings | Pinned with `[tailscale] enabled = true` |
| --- | --- | --- |
| First login | The dashboard and CLI are already available | Startup waits for login and a certificate |
| Passkey origin | Existing origin stays in effect | Defaults to the node unless you set `auth.public_url` or a private dashboard hostname |
| If the dedicated process stops | The card reports the failure and offers **Connect again** | piqueld exits so its service manager can restart both |
| Change or disconnect | **Edit**, applied live | Edit the file and restart |
| Create tailnet-bound tokens | Available once the node serves | Available |

1. On the host, set the following in the daemon configuration. On NixOS,
   use the corresponding `services.piqueld.settings.tailscale` options.

   ```toml
   [tailscale]
   enabled = true
   hostname = "piqueld"
   ```

2. Restart piqueld. While it waits, run this in another terminal on the
   host as root or the daemon user.

   ```console
   sudo piqueld tailnet-login-url
   ```

   If the service uses a different configuration, put
   `--config /path/to/config.toml` before `tailnet-login-url`. The command
   reads the pending link directly from the dedicated node. The dashboard
   and `piquelctl` can't answer yet.
3. Open the printed link in a browser. Once the device joins, check
   `piquelctl tailnet status`. A device with a valid saved login skips this
   step on subsequent starts.

**An auth key is used only for the first login.** For unattended setup,
[pass a one-use key file to the daemon](../getting-started/install.md#piquelds-own-tailnet-node)
before starting. After the node is running, remove `auth_key_file` and
the corresponding service credential declaration, apply the configuration,
and then remove the file. Leaving the setting in place requires the file
on every start. Losing the device state or revoking the device can require
a new login. A spent key cannot enroll a replacement.

## Change or disconnect a node

If the dashboard uses this node's address, move it before renaming or
disconnecting the node. Changing or removing the OAuth client doesn't need
that. During onboarding, select **Choose another address**. After setup,
[move the dashboard](moving-the-dashboard.md) with
`piquelctl addresses move-dashboard`, or, when the configuration file sets
its address, set `auth.public_url` to a working replacement and restart
piqueld. You will need to
[enroll a passkey for the new address](routes.md#move-the-dashboard-off-the-gateway).

Use another connection first. Changing the name stops the previous node
before the replacement is ready. A failed replacement can leave that
address unavailable.

1. Select **Edit** to change the dedicated name or the OAuth client. With
   the CLI, repeat `tailnet connect` with the new name.
2. To disconnect, select **Edit**, then one of these under **Disconnect**, or
   run its command:

   | Button | Command | What it stops |
   | --- | --- | --- |
   | **Remove OAuth client** | `piquelctl tailnet services remove` | piqueld forgets the stored OAuth client. Both nodes stay connected, so this works while you use the dashboard at the node's address. |
   | **Disconnect dashboard node** | `piquelctl tailnet disconnect` | The dashboard node's address. The OAuth client stays. |
   | **Disconnect everything** | `piquelctl tailnet disconnect --all` | Both. |

   The dashboard node keeps its login under `<data_dir>/tailscale`. While
   the dashboard uses the node's address, piqueld refuses the last two. What
   the configuration file sets has no button, but a saved node it
   [turns off](#keep-the-node-off-from-the-configuration-file) does. If the
   file runs its own node, `disconnect --all` leaves that node running and
   removes only the stored OAuth client.

   ![Edit Tailscale while the dashboard uses the node: only Remove OAuth client is available](../../images/networking/tailnet-disconnect.png)

3. To retire the dedicated device permanently, also remove it from the
   Tailscale admin console. Disconnecting the dashboard leaves the apps
   node and private routes alone.

### Rename the apps node

The apps node joins your tailnet as `piqueld-apps`. The daemon setting
`ingress.apps_hostname` changes that name:

1. Open **Settings** → **Networking** → **Ingress** and edit **Apps node
   name**. On your machine, run:

   ```console
   piquelctl settings set ingress.apps_hostname team-apps
   ```

2. Confirm. piqueld restarts the apps node with its new name, so private
   routes, and a [dashboard on your own domain](private-routes.md#serve-the-dashboard-on-your-own-domain),
   stop for a few seconds. The node keeps its login and its addresses, so
   routes, DNS records and Tailscale Services stay as they are.
3. Run `piquelctl tailnet status` to see the name Tailscale gave the node.
   If another device already has the name, Tailscale adds a number to it. If
   you renamed the machine in the Tailscale admin console, that name stays:
   turn on **Auto-generate from OS hostname** there.

The name is one DNS label. piqueld refuses the dashboard node's name, and a
name that a private route's
[Tailscale Service](private-routes.md#use-a-tailscale-service-instead-of-a-domain)
uses, before anything changes. In the same way, neither the dashboard node nor
a new route's Service can take the apps node's name. While private traffic is
off, a new name applies once you turn it on. To go back to `piqueld-apps`,
[reset the setting](../operations/settings.md#reset-a-setting).

To fix the name in the configuration file, set `hostname` under
`[ingress.private]`, or, on NixOS,
`services.piqueld.settings.ingress.private.hostname`. The name it replaces
stays reserved, since removing the pin brings it back; so does the name of a
dashboard node that `[tailscale]` replaces or turns off. piqueld doesn't start
with the dashboard node's name. With a name a private route's Tailscale Service
uses, it starts and logs an error.

### Automate with the API

For automation, [the HTTP API](../reference/api.md) connects both parts with
`PUT /api/v1/system/tailscale`, such as
`{"hostname":"piqueld","oauth":{"oauth_client_id":"…","oauth_client_secret":"…","tag":"tag:piqueld"}}`.
`GET` on the same path reports each capability, and `DELETE` disconnects
both. `PUT /api/v1/system/tailnet` takes the node alone, as
`{"hostname":"piqueld"}`. A file pin takes
precedence over a stored connection. Removing the pin makes the stored
choice active again.

### Keep the node off from the configuration file

`tailscale.enabled` in the configuration file has three states:

| `[tailscale] enabled` | The dashboard node |
| --- | --- |
| Omitted | The one connected in Settings or with `piquelctl`, if any |
| `true` | The one the file describes |
| `false` | Off. A connected one stays saved, but doesn't start |

1. If the dashboard uses the node's address, [move it](moving-the-dashboard.md)
   first. Otherwise piqueld refuses to start or, if nothing but the node set
   the address, may serve the dashboard at localhost only. See
   [turning the node off](../reference/configuration.md#turning-the-node-off).
2. Set the following in the daemon configuration. On NixOS, set
   `services.piqueld.settings.tailscale.enabled = false;`.

   ```toml
   [tailscale]
   enabled = false
   ```

3. Restart piqueld, or rebuild the system on NixOS. `piquelctl tailnet status`
   and the **Tailscale** card say that the configuration file turns the node
   off, and connecting one is refused. The apps node and private routes keep
   running.

To use the saved node again, remove the line and restart or rebuild. It needs
no new login. To forget it instead, select **Edit**, then
**Disconnect dashboard node**, or run `piquelctl tailnet disconnect`. Both
work while the node is off.

## Check that it works

- Start in **Settings** → **Connections** → **Tailscale**. Check the node
  that serves the address you chose. A working dashboard node tells you
  nothing about the apps node. If the device is still waiting for login,
  finish signing it in before testing a route.
- With the CLI, run `piquelctl tailnet status`. It lists the dashboard node, the apps
  node, Tailscale Services and tailnet-bound tokens, each as `ready`,
  `pending`, `blocked`, `degraded`, `disabled` or `unconfigured`, with
  what to do next:

  ```text
  ready         Dashboard node: piqueld.tail1234.ts.net is logged in and serves https://piqueld.tail1234.ts.net
  disabled      Apps node: Private routes are off, so the apps node doesn't run
  ready         Tailscale Services: Tailscale API reachable; manages Services with tag:piqueld
  ready         Tailnet-bound tokens: Tokens and agents can be bound to a tailnet user or tag

  Tailnet node: https://piqueld.tail1234.ts.net (ready, Running, certificate expires at 2027-03-14 09:12:44Z)
  Tailscale Services API (ready)
  Source: changed
  OAuth client ID: k12345CNTRL
  Tag: tag:piqueld
  Status: Tailscale API reachable; manages Services with tag:piqueld
  ```

  Below the list come the dashboard node's details and the OAuth
  client's. A file-pinned node adds **Set by**, and a missing `tailscale`
  or `tailscaled` program is named first.

- Check **Overview** → **System status**, `piquelctl status` and
  `piquelctl doctor`. A dashboard address, the private listener and
  Tailscale Services credentials have separate health checks.
- Open the actual address from a permitted tailnet device. For an app,
  check the route with `piquelctl app route list notes` too. A healthy
  OAuth client alone doesn't prove the route is reachable.
- The [audit trail](../operations/audit.md) can show the peer device and
  its user or tag. To restrict automation to a particular peer identity,
  [bind an API token](../accounts/cli-and-tokens.md#bind-a-token-to-tailnet-devices).
  A tagged device uses its tags as its identity.
- [Remote builds](../applications/build-machine.md) use the host's own
  network access to BuildKit and the registry. Connecting a dashboard or
  apps node doesn't connect the host to those machines.

## Troubleshooting

- **No login link.** Check which device is waiting on the **Tailscale**
  card or with `piquelctl tailnet status`. For a pinned dashboard node, use
  the startup command above. A node
  waiting for device approval needs action in Tailscale.
- **Moving from plain HTTP.** The daemon accepts `off` and `localhost` for
  [`server.listen_mode`](../reference/configuration.md#tcp-listen-modes-and-tailscale).
  If your file still sets `tailscale` or `both`, replace it before starting
  piqueld. Use `localhost` to keep local browser access or `off` for the
  Unix socket. Connect a dedicated node, then use its HTTPS
  address in your browser and CLI profiles.
- **Private routes are unavailable.** Check the
  [private route diagnostics](private-routes.md#troubleshooting), including
  the apps node's login, Service approval, DNS and TLS.
