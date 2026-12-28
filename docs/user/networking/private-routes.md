# Private routes on your tailnet

A private route serves a hostname, such as `admin.example.com`, only to the
devices on your tailnet, your private [Tailscale](https://tailscale.com)
network. Elsewhere, connections to it fail. Use private routes for admin
tools, staging environments and previews. Routes are private unless you make
them public.

piqueld serves them through a second tailnet device, the apps node, named
`piqueld-apps` by default. Custom domains point to this device. A
[Service address](#use-a-tailscale-service-instead-of-a-domain) points to a
Tailscale Service hosted on it. Both send traffic to the gateway. The
[apps node](tailscale.md) is
separate from piqueld's [own tailnet node](../getting-started/install.md#piquelds-own-tailnet-node),
so you can give it its own tags and access rules.

## Before you start

- Review the [gateway requirements](routes.md#enable-the-gateway). Enabling
  ingress also serves deployed public routes on ports 80 and 443 or through
  the configured tunnel. Check existing routes before turning it on.
- A tailnet, and permission to add a device to it.
- A DNS provider for your domain, [Cloudflare](cloudflare.md) or
  [OVH](ovh.md). The certificate authority can't reach a private route, so
  piqueld gets its certificates through the provider; see
  [DNS-01 certificates](wildcards.md#dns-01-certificates). Without a domain,
  [use a Tailscale Service](#use-a-tailscale-service-instead-of-a-domain)
  instead.
- Run `piquelctl` on the host, or on any machine where it is signed in.
- Browsers and programs recent enough for private routes' TLS; see
  [Clients that can connect](#clients-that-can-connect).

## Set it up

For your own domain, add a DNS provider under **Settings** → **Connections**.
Choose [Cloudflare](cloudflare.md#set-it-up) or [OVH](ovh.md#set-it-up).
Then choose how to sign in the apps node.

- **Interactive login.** In **Settings** → **Networking** → **Ingress**, turn on
  **Private traffic**. Public traffic can stay off. Under **Connections** →
  **Tailscale**, select **Log in the apps node** and follow the
  link. You can also [turn it on with the CLI](../operations/settings.md#serve-deployed-routes)
  and run `piquelctl tailnet status` for the link. Once signed in,
  continue at step 5 below.
- **Automatic login.** Follow the [OAuth setup](#use-a-tailscale-service-instead-of-a-domain)
  through step 4, then continue at step 5 below. One apps node handles
  both custom domains and Tailscale Services.
- **File-based login.** Use the steps below for a dedicated auth key.

### Join with a key file

1. In the Tailscale admin console, create an
   [auth key](https://tailscale.com/kb/1085/auth-keys) for the apps node, and
   give it a [tag](https://tailscale.com/kb/1068/tags). Your tailnet's access
   rules can then control who reaches your private routes, and the node's key
   doesn't [expire](https://tailscale.com/kb/1028/key-expiry).

2. Save the key in a file only root can read, such as an agenix or sops-nix
   secret. **The apps node uses this key only for its first login.** Once
   it joins, remove the setting and service credential before deleting
   the file. Leaving the setting in place requires the file at every start.

3. Store your DNS provider in piqueld from the dashboard or `piquelctl`, as
   [Cloudflare](cloudflare.md#set-it-up) or [OVH](ovh.md#set-it-up)
   describes, or list it in the configuration file's `[[dns.providers]]`.
   Then enable private routes in your configuration:

   ```nix
   services.piqueld.daemonSettings.ingress.private = true;
   services.piqueld.settings = {
     ingress.private = {
       auth_key_file = "/run/secrets/piqueld-apps-ts-auth-key";
     };
   };
   ```

   In `/etc/piqueld/config.toml`, pass the file to the service with
   `LoadCredential=`, as for the
   [tailnet auth key](../getting-started/install.md#pass-files-to-the-daemon):

   ```toml
   [settings.ingress]
   private = true

   [ingress.private]
   auth_key_file = "ts-apps-auth-key"
   ```

   The node is named `piqueld-apps`. To use another name,
   [rename it in Settings](tailscale.md#rename-the-apps-node), or pin it with
   `hostname` in this section. The
   [`[ingress.private]` settings](../reference/configuration-settings.md#ingressprivate-table)
   describe each one.

4. Restart the daemon. On NixOS, rebuild the system. Elsewhere, reload the
   unit you edited first:

   ```console
   sudo systemctl daemon-reload
   sudo systemctl restart piqueld
   ```

5. On the host, check that the node joined the tailnet, and note its
   addresses:

   ```console
   $ sudo piquelctl status
   ...
   Private traffic: apps node piqueld-apps.<tailnet>.ts.net (Running, 100.101.102.103, fd7a:115c:a1e0::5a01:4c3d)
   ...
   ```

   In the dashboard, **System status** shows the **Private traffic** row
   as **Ready**, with the same name and addresses.

6. For each private hostname, create an A record to the node's IPv4 address,
   and an AAAA record to its IPv6 address. If piqueld
   [manages your DNS records](dns-records.md), it creates them.

7. Add a route, as in [Add a route](routes.md#add-a-route), but leave it
   private, then deploy:

   - Under **Routes** on the dashboard's **Networking** tab, select **Add
     route**. Keep **Domain** if the address selector appears. Enter
     `admin.example.com` in **Hostname** and keep **Visibility** private.
   - With `piquelctl`, `app route add` makes private routes by default:

     ```console
     piquelctl app route add notes admin.example.com admin 3000 --deploy
     ```

   - In the manifest, leave out `visibility`:

     ```toml
     [[spec.routes]]
     hostname = "admin.example.com"
     service = "admin"
     port = 3000
     ```

The apps node's identity lives in piqueld's data directory, under
`ingress/tailscale`, so [back it up](../operations/backups.md#back-up)
whole. Without it, the node joins the tailnet as a new device, with new
addresses.

## Check that it works

In the dashboard, the application's **Networking** tab lists the route in
**Where routes are served**. With `piquelctl`:

```console
$ piquelctl app route list notes
HOSTNAME           NAME  ENVIRONMENT  VISIBILITY  STATE  DESTINATION  DNS     RECORDS
admin.example.com  -     production   private     ready  admin:3000   manual  A/AAAA -> 100.101.102.103, fd7a:115c:a1e0::5a01:4c3d
```

`ready` means the hostname resolves to exactly the node's addresses, and that
the gateway serves the route with a trusted certificate. piqueld checks this
from the server, without crossing the tailnet.

From a device on your tailnet, open `https://admin.example.com`: your service
answers, and sees the device's tailnet address in `X-Forwarded-For`. From a
device off the tailnet, the connection fails. On your server's public address,
plain HTTP for the hostname gets a 404, and HTTPS fails, since the gateway has
no certificate for it there. If a public wildcard route covers the hostname,
HTTPS connects with the wildcard's certificate and also gets a 404.

## Use a Tailscale Service instead of a domain

A private route can be served on your tailnet's own domain instead of yours,
such as `notes.tail1234.ts.net`. The hostname names a
[Tailscale Service](https://tailscale.com/kb/1552/tailscale-services),
`svc:notes`, that the apps node hosts. Tailscale's MagicDNS answers for it,
and Tailscale issues its certificate, so you need no domain, DNS provider or
DNS records.

Give piqueld a Tailscale OAuth client once, and everything else is automatic:
piqueld joins the apps node with a short-lived tagged key, creates each
route's Service when deployed, approves the apps node as its host, and deletes
Services it created when their routes are removed. For a Service created by
hand or by another installation, piqueld leaves the definition and host
approvals alone. Ask its owner to [approve the apps node](#manage-services-by-hand).

1. Enable [MagicDNS and HTTPS certificates](https://tailscale.com/kb/1153/enabling-https)
   in your tailnet. Define a [tag](https://tailscale.com/kb/1068/tags)
   such as `tag:piqueld` in the tailnet policy and give your operator
   permission to use it. If the policy restricts access, allow the intended
   clients to reach the Service on TCP 443.

2. Open **Settings** → **Connections** → **Tailscale**, select **Connect**
   or **Edit**, then **Log nodes in with an OAuth client**. Follow
   **Create an OAuth client** to the
   [OAuth clients page](https://login.tailscale.com/admin/settings/oauth).
   Grant [write access](https://tailscale.com/docs/reference/trust-credentials)
   to **Services** (`services`) to manage definitions and **Devices Core**
   (`devices:core`) to approve the host. Include **Auth Keys** (`auth_keys`)
   to register the apps node automatically. Assign the tag to the OAuth client.

3. Back in piqueld, fill in **OAuth client ID**, **OAuth client secret**
   and **Tag** with the same tag. Clear **Dashboard node name** unless you
   also want the dashboard on the tailnet. Select **Connect**.

   If a client is already stored, the dialog offers **Change the OAuth
   client** instead. Select **Replace the OAuth client secret** to enter a
   new secret, then select **Save**. An empty **Dashboard node name** only
   avoids starting a node: to stop a node that already runs, see
   [Change or disconnect a node](tailscale.md#change-or-disconnect-a-node).

   ![The Connect Tailscale dialog with the link to Tailscale, the OAuth client's ID, secret and tag](../../images/networking/tailnet-services.png)

   With the CLI, run the following command and enter the secret at the prompt.

   ```console
   piquelctl tailnet services set --client-id k12345CNTRL --tag tag:piqueld
   ```

   piqueld checks the credentials and stores the secret encrypted. To
   manage them as files, pin the
   [Services settings](../reference/configuration-settings.md#ingressprivateservices-table).
   The OAuth client stays in use for changes to Services. It is separate
   from the one-use key that signs in the apps node.

   ![The Tailscale card with every capability ready, the dashboard node's address and the OAuth client's ID and tag](../../images/networking/tailnet-connected.png)

4. In **Settings** → **Networking** → **Ingress**, turn on **Private traffic**.
   You can also run these commands on the host.

   ```console
   piquelctl settings set ingress.private true
   piquelctl tailnet services status
   piquelctl status
   ```

   Leave `ingress.private.auth_key_file` unset. When the apps node needs
   login, piqueld requests a single-use key with your tag. You don't need
   to tag the device by hand. Check **Private traffic** for the device
   name and addresses and **Tailscale Services API** for credential health.

   If the apps node is already signed in, changing the OAuth tag doesn't
   change its identity. Check the existing device's tags under **Machines**
   in Tailscale. A Service host needs a tag. Signing in the dashboard node
   by its login link doesn't tag the apps node.

5. Note your tailnet's domain (such as `tail1234.ts.net`, shown by
   `piquelctl status` next to the apps node), add a private route on
   `<service>.<tailnet>.ts.net`, and deploy:

   - Under **Routes** on the dashboard's **Networking** tab, choose
     **Tailnet** under **Address** and enter `notes` — piqueld fills in
     `.tail1234.ts.net` and locks **Visibility** to **Private**. Select
     your service and its HTTP port, save and deploy. If **Tailnet** is
     missing, wait for the apps node to report its DNS name.

     ![Add route with Tailnet selected, notes in the name field and the tailnet suffix filled in](../../images/networking/tailnet-route.png)
   - With `piquelctl`:

     ```console
     piquelctl app route add notes notes.tail1234.ts.net web 3000 --deploy
     ```

   - In the manifest:

     ```toml
     [[spec.routes]]
     hostname = "notes.tail1234.ts.net"
     service = "web"
     port = 3000
     ```

Use one label below your tailnet's domain, other than the
[apps node's name](tailscale.md#rename-the-apps-node), `piqueld-apps` by
default. piqueld rejects public routes and wildcards in `ts.net`. If an older
version saved a public `ts.net` route, choose **Edit** on that route. The
editor sets **Visibility** to **Private**. Save and redeploy. You can also run
`piquelctl app route visibility notes notes.tail1234.ts.net private --deploy`.

Saving any edit validates the whole application. If several routes need
repair, set them all to `visibility = "private"` in the same manifest and
[apply it](../reference/cli-commands.md#piquelctl-app-apply), then redeploy.
Until then, piqueld reports each public `ts.net` route as failed and skips
it when creating or advertising Services.

After deployment, `piquelctl app route list` shows the DNS state as
`tailscale`.

```console
$ piquelctl app route list notes
HOSTNAME               NAME  ENVIRONMENT  VISIBILITY  STATE  DESTINATION  DNS        RECORDS
notes.tail1234.ts.net  -     production   private     ready  web:3000     tailscale  MagicDNS -> svc:notes
```

`ready` means the apps node handed piqueld the Service's certificate, and the
gateway serves the route with it. From a device on your tailnet, open
`https://notes.tail1234.ts.net`.

A Service serves one environment. To give each environment or
[preview](../applications/previews.md) its own, render the hostname from a
variable, such as `notes-${{ env.slug }}.tail1234.ts.net`. piqueld marks every
Service it creates with the `piqueld.dev/installation` annotation and tracks
it in its database, so every create, update and delete appears in the daemon's
[events](../operations/history.md).

### Forward TCP ports on a Service

To serve TCP with or without HTTPS, add `tcp_ports` to a private
Tailscale Service route. A number forwards to the same backend port. For example, to serve a web interface on 8080 and IMAP over TLS on
993, declare this route for your `mail` service:

```toml
[[spec.routes]]
hostname = "mail.tail1234.ts.net"
visibility = "private"
service = "mail"
port = 8080
tcp_ports = [993]
```

In the route editor, choose a Tailscale Service and enter **Additional TCP
ports** separated by spaces. With the CLI, repeat `--tcp-port` for each port:

```console
piquelctl app route add mail mail.tail1234.ts.net mail 8080 --tcp-port 993 --deploy
```

For TCP only, omit `port` from the route, leave **HTTP port** blank in
the dashboard, or omit `8080` from the command. The Service then advertises
only its TCP ports. piqueld skips HTTPS certificates, probes and URLs for it.
The application handles TLS, including its certificates.

Allow the clients that need it to reach `svc:mail` on TCP 993 in your tailnet
policy. If you manage the Service yourself, add `tcp:993` to its definition
too. Check `piquelctl app route list mail` and connect from an allowed device.
The route's HTTPS status checks only the web endpoint.

The apps node forwards the byte stream. The application handles TLS. By
default it sees the forwarder's address. To receive the connecting device's
tailnet IP on a PROXY v2 listener, set
`tcp_ports = [{ port = 993, target = 1993, proxy_protocol = true }]` or enter
`993:1993+proxy` in the dashboard or CLI. Omit `target` to keep the same port.
Only enable this for a backend that expects PROXY v2 and restricts who can
connect to that listener. A client with direct access could forge an address. No host port or grant is needed. Ports 80 and 443
belong to the gateway. To withdraw a port, remove it from the route and
deploy. Changing which environments have extra ports restarts the apps
node and can interrupt other private connections.

### Use TCP on a private custom domain

Set `tcp_ports` on an exact private hostname, such as `mail.example.com`.
Enable automatic Tailscale Service management. piqueld creates a dedicated
Service named `svc:pqd-vip-…` for the domain. Grant clients access to that
Service in your tailnet policy. Wildcards cannot select a TCP backend.

The `pqd-vip-` prefix is reserved. Existing deployments with a Tailscale
Service name starting with that prefix remain readable. Choose another
name before submitting the manifest again.

With managed records, piqueld points the domain at the Service's virtual
addresses. Otherwise copy the A and AAAA values from the route status.
HTTPS on the same name still uses DNS-01 and the gateway. The application
supplies any certificate its TCP clients require. Removing the last TCP
listener returns a web route to the shared apps node.

**Settings → Ports** and `piquelctl ports` list the applied private TCP
routes you can read, including previews. Check the client address, backend
port and PROXY setting here. Test access from a device with the intended
tailnet permissions.

### Test TCP ports in previews

An operator can enable `previews.private_tcp` in the daemon settings. It is
off by default. Give the preview its own first DNS label, for example
`hostname = "${{ env.slug }}.tail1234.ts.net"`. Each Service has its own IP
addresses, so previews can all use port 993. Restrict access with tailnet
policy and use test credentials and data.

Without both the setting and the preview's slug, deployments warn with
`preview_tcp_disabled` and omit TCP forwarding. An HTTP backend still
serves HTTPS. Turning the setting off withdraws existing preview listeners.
Delete a preview to withdraw its Service. Host port grants never apply to
previews.

### Rotate credentials or stop managing Services

1. To rotate the client secret, select **Edit** on **Tailscale**, then
   **Change the OAuth client** and **Replace the OAuth client secret**. Save the new secret
   and verify the status before revoking the old one. With the CLI, repeat
   `tailnet services set` with the client ID and `--replace-secret`.
   Omitting `--tag` keeps the current tag. Use `--no-tag` to remove it
   from managed Services and stop automatic apps-node login. This leaves
   the existing device signed in.
2. To retire a Service, remove its last route and deploy while credentials
   are still connected. Confirm removal in Tailscale. Turning off
   private traffic also removes Services piqueld manages. Route definitions
   stay saved.
3. To stop automation while keeping existing Services, select **Edit** on
   the card, then **Remove OAuth client**, or run
   `piquelctl tailnet services remove`. This removes the stored
   credentials. The dashboard node and the apps device stay signed in, and
   the Services stay in Tailscale. Remove a file pin separately. Review
   remaining Services before revoking the OAuth client.

### Manage Services by hand

If you prefer not to give piqueld an OAuth client, leave Tailscale Services
unconnected, set up the apps node with a tagged `auth_key_file` as in
[Set it up](#set-it-up), define each Service on the **Services** page of the
Tailscale admin console with ports `tcp:443` and `tcp:80`, and approve the
apps node under the Service's **Service hosts** (or with an
`autoApprovers.services` rule in your tailnet policy). A Service nobody
defined or approved keeps its route failing until an admin approves it.

## Make an environment's routes private

An environment can cap the visibility of its routes. To keep `staging` off the
internet, whatever its routes say:

- **In the dashboard**, open the environment's **Settings** tab. In its
  **Visibility** card, set **Route visibility** to **Private: every route is
  tailnet-only**, then select **Save visibility**.

  ![The Settings tab of the production environment of hello. Its Visibility card has Route visibility set to Private: every route is tailnet-only, above the Save visibility button](../../images/networking/environment-visibility.png)

- **With `piquelctl`**, use
  [`env visibility`](../reference/cli-commands.md#piquelctl-env-visibility):

  ```console
  piquelctl env visibility notes staging private
  ```

- **In the manifest**:

  ```toml
  [spec.environments.staging]
  visibility = "private"
  ```

Deploy the environment to apply it. A
[promoted environment](../reference/manifest.md#promoted-environments) applies
it once its source records a new release and you promote it.

Each route gets the stricter of its own visibility and the environment's, so a
cap can make a route private, but never public. Environments default to
`public`, which restricts nothing. Previews default to `private`; set
`[spec.previews] visibility` to change it, as
[previews](../applications/previews.md) describes.

For example, with these routes:

```toml
[spec.variables]
domain = "piquel.fr"

[spec.environments.production]

[spec.environments.staging]
visibility = "private"

[spec.environments.staging.variables]
domain = "staging.piquel.fr"

[[spec.routes]]
hostname = "${{ vars.domain }}"
service = "web"
port = 3000
visibility = "public"

[[spec.routes]]
hostname = "admin.${{ vars.domain }}"
service = "admin"
port = 3000
```

| Environment | Hostname | Reachable from |
| --- | --- | --- |
| production | `piquel.fr` | the internet |
| production | `admin.piquel.fr` | your tailnet |
| staging | `staging.piquel.fr`, `admin.staging.piquel.fr` | your tailnet |

## Change a route's visibility

**Making a route private doesn't close the connections already open.**
WebSockets opened from the internet stay open for up to five minutes after the
change. Other responses already in progress, such as server-sent events or
long downloads, continue until they end. To revoke their access at once, have
your application end those connections itself.

In the dashboard, select **Edit** on the route under **Routes**, on the
application's **Networking** tab, change
its **Visibility**, select **Save route**, then **Deploy to \<environment>**.

With `piquelctl`, change it with
[`app route visibility`](../reference/cli-commands.md#piquelctl-app-route-visibility),
and deploy:

```console
piquelctl app route visibility notes admin.example.com public --deploy
```

In the manifest, change the route's `visibility`, then deploy it with
`piquelctl app apply --file notes.toml --deploy`.

When you deploy, a route made private stops serving new requests from the
internet once piqueld updates the gateway's routes. That happens after the
deployment prepares its sources and runs its
[before-rollout jobs](../applications/jobs.md), and before it rolls out
the services. A deployment that fails before then leaves the route public. A
route made public is published once its service is ready. Its DNS
records must change too: you update the records piqueld doesn't manage, and
piqueld updates the ones it manages once the gateway has the new routes. It
may delete and recreate them on the way, and cached answers can delay the
change.

## DNS for private routes

- **A wildcard record per environment saves work.** With A and AAAA records
  for `staging.example.com` and `*.staging.example.com`, every new staging
  route already has its DNS.
- **Names aren't secret.** Private hostnames appear in public DNS, and in
  certificate transparency logs unless a wildcard certificate covers them.
  Only who can connect is restricted.
- **Some routers drop DNS answers for tailnet addresses.** Their DNS-rebinding
  protection refuses answers in `100.64.0.0/10`. Allow your domain in the
  router's settings, or use Tailscale's
  [split DNS](https://tailscale.com/kb/1054/dns).

## Serve the dashboard on your own domain

The dashboard and API are normally served at piqueld's own address, such as
`https://piqueld.<tailnet>.ts.net`. You can serve them on your own domain
instead, through the apps node. Like a private route, the hostname is then
only reachable from your tailnet, and gets its certificate through your DNS
provider. Applications can't route it, or any name below it.

Keep one DNS account for the dashboard's zone so piqueld can renew its
certificate. You can rotate the account's credentials if the new ones
cover the zone. To remove the account, move the dashboard first. piqueld
refuses changes that would leave the dashboard without a matching zone
or with two providers claiming it. If you delegated `apps.example.com`,
a provider for `example.com` alone cannot renew the certificate for
`dashboard.apps.example.com`.

For a new installation, choose **Your own domain** in
[onboarding](../getting-started/first-account.md). The hostname is saved
across restarts. To leave this address before creating an account, select
**Choose another address** in onboarding. After setup,
[move the dashboard](moving-the-dashboard.md) to or from this address with
`piquelctl addresses move-dashboard`, which gives you a passkey there. Or
use the configuration below to override the saved address. To stop private
routes, [move the dashboard off the gateway](routes.md#move-the-dashboard-off-the-gateway)
first. Keep the new address in your configuration to override the saved one.

**Switching breaks your passkeys.** The dashboard only works at the address
`auth.public_url` names, so leave it unset or set it to
`https://dashboard.example.com`. A passkey only works at the address it was
created on, so the passkeys you have stop working, at the old address too.
The steps below add a new one.

1. [Sign `piquelctl` in](../getting-started/first-account.md#sign-piquelctl-in)
   with your account. The host operator can't create enrollment links.

2. Set the hostname in your configuration, with private routes
   [enabled](#set-it-up):

   ```nix
   services.piqueld.settings.ingress.private.dashboard_hostname = "dashboard.example.com";
   ```

   Or, in `config.toml`:

   ```toml
   [ingress]
   enabled = true

   [ingress.private]
   enabled = true
   dashboard_hostname = "dashboard.example.com"
   ```

3. Rebuild the system, or restart the daemon.

4. Create A and AAAA records for the hostname to the apps node's addresses,
   as for a private route. If piqueld [manages your DNS records](dns-records.md),
   it creates them.

5. Create a link that adds a passkey to your account:

   ```console
   piquelctl account enroll alice
   ```

6. Open the link on a device on your tailnet, and save the new passkey.

If no CLI login works any more,
[recover administrator access](../accounts/recovery.md#no-administrator-can-sign-in).

If you run piqueld's own tailnet node (`[tailscale]`), it keeps serving the
API at its address, for `piquelctl`. `piquelctl status` then reports
`Passkeys: Serving HTTPS at https://piqueld.<tailnet>.ts.net. The dashboard's address is another one, so passkeys don't work here`,
which is expected. The **Tailnet node**
[installation check](../reference/cli.md#installation-checks) stays `ready`
and names both addresses. Otherwise, run `sudo piquelctl` on the host, over the
daemon's Unix socket.

The [audit trail](../operations/audit.md) records the tailnet
user of each request, and
[tailnet-bound tokens](../accounts/cli-and-tokens.md#bind-a-token-to-tailnet-devices) work
on this hostname. piqueld asks the apps node who each client is.

## Clients that can connect

Private routes and the dashboard hostname accept only TLS 1.3 with the
`X25519MLKEM768` key exchange. It combines X25519 with ML-KEM-768, so a
connection recorded today can't be decrypted later by a quantum computer.
Public routes offer it too, and still accept clients without it.

A client without it fails the TLS handshake, before any request reaches your
application. These connect:

- Chrome and Edge 131 or later and Firefox 132 or later on a computer, and
  Safari on macOS 26 or later. On iOS and iPadOS, every browser uses the
  system's TLS, which offers it from version 26.
- `piquelctl` of the daemon's release or a later one.
- `curl` and other programs that use OpenSSL 3.5 or later, or LibreSSL 4.4
  or later.
  `curl --version` and `openssl version` print the version.
- Programs built with Go 1.24 or later, unless their `go.mod` declares an
  earlier Go. `go version -m <program>` prints the Go version, and its
  `DefaultGODEBUG` line contains `tlsmlkem=0` when the program leaves the
  hybrid out.

These don't:

- Older browsers, and an older `piquelctl`: upgrade it along with the daemon.
- Programs that use OpenSSL 3.4 or earlier, which many distributions still
  ship, or a LibreSSL before 4.4.
- `git` on Debian and Ubuntu, which uses GnuTLS rather than OpenSSL.
- Programs built with Go 1.23 or earlier, and those whose `go.mod` declares
  Go 1.23 or earlier without setting `tlsmlkem=1`.
- Clients limited to TLS 1.2.

Check a client's machine with `curl`:

```console
curl -sv -o /dev/null https://admin.example.com 2>&1 | grep 'SSL connection'
```

It prints the protocol and key exchange it negotiated, such as
`TLSv1.3 / TLS_AES_128_GCM_SHA256 / X25519MLKEM768`.

## Troubleshooting

- **A program can't connect while a browser can, with an error such as
  `handshake failure`, `HandshakeFailure` or `tlsv1 alert`.** The program
  lacks the key exchange private routes require; see
  [Clients that can connect](#clients-that-can-connect).
- **Private routes are `disabled`.** Check that **Private traffic** is on in
  **Settings** → **Networking** → **Ingress**. If a switch is pinned, change the file and restart.
- **`The apps node needs login`.** The node has no auth key, its auth key
  expired before its first login, or, without a tag, its node key
  [expired](https://tailscale.com/kb/1028/key-expiry). For manual login, use
  **Log in the apps node** under **Settings** → **Connections** →
  **Tailscale** or run `piquelctl tailnet status`.
  For automatic login, check the OAuth client's tag and auth key scope.
- **A route on a `ts.net` hostname is `failed` with `No Tailscale
  certificate`.** The Service isn't defined in your tailnet, or the apps node
  isn't approved to host it; see
  [Use a Tailscale Service](#use-a-tailscale-service-instead-of-a-domain).
  piqueld asks again every minute, then less often, up to every ten minutes.
- **A route on a `ts.net` hostname is `failed` with `Tailscale Service
  failed`, or `Tailscale Services API` is failing.** Check that the OAuth
  client in **Settings** → **Connections** → **Tailscale** (or
  `[ingress.private.services]`) has write access to **Services** and
  **Devices Core**. A client that can list Services can still lack permission
  to approve a host. For automatic login, check **Auth Keys** write access,
  the configured tag and the client secret. piqueld retries automatically.
- **A route on a `ts.net` hostname is `failed` with `is not in the apps
  node's tailnet`.** The hostname names another tailnet's domain. Use the one
  `piquelctl status` shows for the apps node.
- **Saving a route on a `ts.net` hostname fails with `hostname_conflict` and
  `the name reserved for the apps node`.** The Service would share its name
  with the apps node. Choose another hostname, or
  [rename the apps node](tailscale.md#rename-the-apps-node). A name that a
  configuration file pin replaces stays reserved too. If the route had the
  name first, piqueld keeps serving it and logs `the apps node's name failed
  its check` when it starts.
- **Devices can't resolve or reach a Tailscale Service.** Linux devices
  running Tailscale 1.93 or earlier only reach Services after
  `sudo tailscale set --accept-routes`. Check that your access rules let the
  device connect to the Service.
- **A route is `failed` with `No DNS-01 certificate`.** The rest of the
  message says why. `no configured DNS provider zone contains …` means no
  provider covers the zone. Anything else is the latest issuance error; see
  [renewal and failures](wildcards.md#renewal-and-failures).
- **`Private HTTPS is not verified yet`.** Check that the hostname's A and AAAA
  records point at the apps node's addresses, and nothing else.
- **A deployment fails with `ingress network subnet <subnet> overlaps the
  tailnet ranges`.** Your Swarm was set up with custom address pools, and
  Docker gave the environment's network addresses from them. piqueld can't
  tell those apart from tailnet devices, so it withdraws all of that
  environment's routes until the Swarm's pools are outside `100.64.0.0/10`
  and `fd7a:115c:a1e0::/48`. Other environments are unaffected. If all your
  Swarm's pools overlap, every environment's routes are withdrawn, public ones
  included, and their DNS records are deleted.
- **Devices on the tailnet can't resolve the hostname.** Check your router's
  [DNS-rebinding protection](#dns-for-private-routes).
- **The daemon doesn't start, with `ingress.private.dashboard_hostname requires
  private traffic, ingress.private`.** Turn private traffic on, as in
  [Set it up](#set-it-up). To turn private traffic off, first
  [move the dashboard off it](routes.md#move-the-dashboard-off-the-gateway).
