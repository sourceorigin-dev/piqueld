# Connecting piqueld to Tailscale

Use Tailscale to open the dashboard, reach a private application, or both.
You can do either without buying a domain. Choose the address you want
before you connect a device.

| You want to open | Where to start | What serves it |
| --- | --- | --- |
| `https://piqueld.tail1234.ts.net` | [Connect a dedicated node](#connect-a-dedicated-node) | A device for the dashboard and API |
| `https://server.tail1234.ts.net:7846` | [Share a node](#share-a-node) | One HTTPS port on a device you already run |
| `https://notes.tail1234.ts.net` | [Connect Tailscale Services](private-routes.md#use-a-tailscale-service-instead-of-a-domain) | The apps node hosting `svc:notes` |
| `https://admin.example.com` | [Use your own domain](private-routes.md#set-it-up) | The apps node and a certificate issued through your DNS provider |
| `https://dashboard.example.com` | [Serve the dashboard on your own domain](private-routes.md#serve-the-dashboard-on-your-own-domain) | The apps node forwarding to piqueld |

Replace `tail1234.ts.net` with your tailnet's DNS name. The **Tailscale**
card in **Settings** → **Integrations** connects the dashboard node, the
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
- Install the `tailscale` CLI on the daemon host. A dedicated node also
  needs `tailscaled` on the daemon's `PATH`. The NixOS module provides both.
  If **Connect** is disabled in the dialog, check the program named on the
  **Tailscale** card. If only `tailscaled` is missing,
  [sharing a node](#share-a-node) can still use the host's running node.
- Have a way back in, such as the host's Unix socket, before changing the
  address you're using. Run `piquelctl` on the host as the
  [host operator](../accounts/recovery.md#the-host-operator) or on a machine
  already signed in to piqueld.
- Reading **Settings** needs `system:read`. Connecting devices, seeing
  pending login links and changing settings need `settings:manage`.
  Keep login links private. Whoever opens one can choose the tailnet
  the device joins.

## Connect a dedicated node

1. Open **Settings** → **Integrations** → **Tailscale** and select
   **Connect**, or **Edit** if an OAuth client is already stored.
2. Enter a single label in **Dashboard node name**, such as `piqueld`. The
   apps node's name (`piqueld-apps` by default) is reserved even while
   private traffic is off. To skip the login link, also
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

In **Settings** → **Integrations** → **Tailscale**, select **Connect** or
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
unchanged. A working HTTPS address can therefore show a passkey warning.
If you want to move sign-in, keep a signed-in CLI or host access, set
[`auth.public_url`](../reference/configuration.md#authentication-origin)
to the new origin and restart. Follow the
[account recovery instructions](../accounts/recovery.md) to enroll a
passkey for the new origin. Test it before giving up the old access path.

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
| Change or disconnect | **Edit** or **Disconnect**, applied live | Edit the file and restart |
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

## Share a node

Use this when the host already runs a signed-in `tailscaled` as the **same
Unix user** as piqueld. A system service running as root and piqueld
running as a different user don't meet this requirement. In that case use
a dedicated node. Only share a node with services you trust. Browser
cookies on the same hostname can be sent to different ports.

1. Choose an unused Tailscale Serve port, such as `7846`. The daemon uses
   `/var/run/tailscale/tailscaled.sock` unless the host sets
   [`tailscale.socket`](../reference/configuration.md#sharing-a-tailscaled).
2. On the host, run:

   ```console
   piquelctl tailnet share 7846
   ```

3. Open the address it prints. The existing device keeps its name, login
   and other Serve ports.

Settings shows a shared node on the **Tailscale** card, but connects only
dedicated nodes. **Edit** keeps the shared node while **Dashboard node
name** is empty, and starts a dedicated node once you enter one. The
HTTP API shares a node with `PUT /api/v1/system/tailnet` and
`{"shared_port":7846}`. This connection follows
the same passkey and retry rules as a live dedicated connection. To require
the shared node at startup, pin both `socket` and `https_port` and enable
`[tailscale]`. A shared node never takes an auth key from piqueld.

## Change or disconnect a node

If the dashboard uses this node's address, move it first. During onboarding,
select **Choose another address**. After setup,
[move the dashboard](moving-the-dashboard.md) with
`piquelctl addresses move-dashboard`, or, when the configuration file sets
its address, set `auth.public_url` to a working replacement and restart
piqueld. You will need to
[enroll a passkey for the new address](routes.md#move-the-dashboard-off-the-gateway).

Use another connection first. Changing modes or ports stops the previous
forward before the replacement is ready. A failed replacement can leave
that address unavailable.

1. Select **Edit** to change the dedicated name or the OAuth client. With
   the CLI, repeat `tailnet connect` or `tailnet share` with the new value.
2. To stop serving the dashboard address, run
   `piquelctl tailnet disconnect`. To also remove the stored OAuth client,
   select **Disconnect** in Settings or run
   `piquelctl tailnet disconnect --all`. A shared device keeps running. piqueld
   releases its own forward if it still owns it. A dedicated device keeps
   its login under `<data_dir>/tailscale`.
3. To retire the dedicated device permanently, also remove it from the
   Tailscale admin console. Disconnecting the dashboard leaves the apps
   node and private routes alone.

For automation, [the HTTP API](../reference/api.md) connects both parts with
`PUT /api/v1/system/tailscale`, such as
`{"hostname":"piqueld","oauth":{"oauth_client_id":"…","oauth_client_secret":"…","tag":"tag:piqueld"}}`.
`GET` on the same path reports each capability, and `DELETE` disconnects
both. `PUT /api/v1/system/tailnet` takes the node alone, as
`{"hostname":"piqueld"}` or `{"shared_port":7846}`. A file pin takes
precedence over a stored connection. Removing the pin makes the stored
choice active again.

## Check that it works

- Run `piquelctl tailnet status`. It lists the dashboard node, the apps
  node, Tailscale Services and tailnet-bound tokens, each as `ready`,
  `pending`, `blocked`, `degraded`, `disabled` or `unconfigured`, with
  what to do next:

  ```text
  ready         Dashboard node: Serves the dashboard and API at https://piqueld.tail1234.ts.net
  disabled      Apps node: Private routes are off, so the apps node doesn't run
  ready         Tailscale Services: Tailscale API reachable; manages Services with tag:piqueld
  ready         Tailnet-bound tokens: Tokens and agents can be bound to a tailnet user or tag

  Tailnet node: https://piqueld.tail1234.ts.net (Running, certificate expires at 2027-03-14 09:12:44Z)
  Tailscale Services API (healthy)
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
  waiting for device approval needs action in Tailscale. A shared node
  needs to be signed in by its operator.
- **The shared connection fails.** Check the socket, Unix user, permission
  to configure Serve, HTTPS certificates and port. Select a different
  port if another service uses it, then retry.
- **Moving from plain HTTP.** The daemon accepts `off` and `localhost` for
  [`server.listen_mode`](../reference/configuration.md#tcp-listen-modes-and-tailscale).
  If your file still sets `tailscale` or `both`, replace it before starting
  piqueld. Use `localhost` to keep local browser access or `off` for the
  Unix socket. Connect a dedicated or shared node, then use its HTTPS
  address in your browser and CLI profiles.
- **Private routes are unavailable.** Check the
  [private route diagnostics](private-routes.md#troubleshooting), including
  the apps node's login, Service approval, DNS and TLS.
