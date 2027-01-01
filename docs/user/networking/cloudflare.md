# Cloudflare

piqueld works with Cloudflare in two independent ways:

- As a **DNS provider**, it proves control of your domains for
  [DNS-01 certificates](wildcards.md#dns-01-certificates), and can
  [manage your routes' DNS records](dns-records.md).
- Through a **Cloudflare Tunnel**, it serves your public routes without any
  inbound port on your server.

## Choose what you need

| Your goal | Start here | Verify it |
| --- | --- | --- |
| Get a certificate for a private domain | [Connect the DNS provider](#use-cloudflare-as-a-dns-provider) | [Check the zone list](#check-that-it-works) |
| Keep records in step with deployments | [Enable record management](dns-records.md#set-it-up) | [Check the records for a route](dns-records.md#check-that-it-works) |
| Serve a public website behind NAT | [Set up a tunnel](#serve-public-routes-through-a-cloudflare-tunnel) | [Test the tunnel](#check-that-the-tunnel-works) |

If you're [leaving a tunnel](#leave-the-tunnel), check where public traffic
will go before disconnecting it.

## Before you start

- Your domain's DNS zone is hosted on Cloudflare. Its registrar can be
  another company.
- Creating or importing a tunnel enables the [gateway](routes.md#enable-the-gateway).
  If the configuration file pins it off, enable it there first.

## Use Cloudflare as a DNS provider

### Create an API token

piqueld calls Cloudflare's API with an API token that has two permissions:

| Permission | piqueld uses it to |
| --- | --- |
| **Zone › Zone › Read** (Zone Read in the permissions reference) | list your zones |
| **Zone › DNS › Edit** (DNS Write in the permissions reference) | create, read, update and delete records |

Limit the token's zone resources to the zones piqueld should use, or allow
them all. Cloudflare's [Create API token](https://developers.cloudflare.com/fundamentals/api/get-started/create-token/)
explains how to create it, and its
[API token permissions](https://developers.cloudflare.com/fundamentals/api/reference/permissions/)
list each permission.

### Set it up

Store the token in piqueld, from the dashboard or `piquelctl`. piqueld
encrypts it, and uses it at once, without a restart. Changing DNS providers
needs the `settings:manage` [permission](../accounts/permissions.md#grants).

1. In the dashboard, open **Settings** under System, then its
   **Connections** tab. In **DNS providers**,
   select **Add provider**.
2. Enter a **Name**, such as `cloudflare`.
3. To let piqueld manage your routes' DNS records, check **Create, update and
   delete routes' DNS records in its zones**.
4. Keep **Cloudflare** as the **Provider**. If you want piqueld to create
   a tunnel, check **Include Cloudflare Tunnel Edit in the token link**.
   Select **Create a token at Cloudflare**. Check the permissions and limit
   them to the intended zones and account. Create the token, then paste it
   into **API token**.
5. Select **Save provider**. piqueld lists the token's zones first, and
   refuses a token Cloudflare rejects, saying why.

![The Add DNS provider dialog: a name, the checkbox letting piqueld manage routes' DNS records, Cloudflare as the provider, a link to create the token at Cloudflare, and the API token field](../../images/networking/dns-provider.png)

**DNS providers** then lists the account with its zones.

With `piquelctl`, which asks for the token without showing it:

```console
$ piquelctl dns provider set cloudflare --cloudflare --manage-records true
API token (hidden):
DNS provider: cloudflare: cloudflare, manages route records (changed at 2026-12-10 09:00:00Z)
```

`--api-token-file PATH` reads the token from a file instead. Over the API,
the same request is
[`PUT /api/v1/system/dns/providers/{name}`](../reference/api.md).

#### In the configuration file

You can also define the provider in the configuration file. It appears as
**Read-only** in **Settings → Connections → DNS providers**. To change or
remove it, edit the file and restart piqueld. You can still add and manage
other accounts in the dashboard or with `piquelctl`.

Give it a `name` to also [create a tunnel](#create-the-tunnel) with its token.
If you already stored an account of that name, piqueld uses the file's
instead; see
[named providers](../reference/configuration.md#name-a-provider).

1. Save the token in a file that only root can read, such as an agenix or
   sops-nix secret.

2. Add the provider to your configuration:

   ```nix
   services.piqueld.settings.dns.providers = [
     {
       name = "cloudflare"; # optional: needed to manage a tunnel
       kind = "cloudflare";
       api_token_file = "/run/secrets/cloudflare-dns-token";
       # Only to let piqueld manage routes' DNS records.
       manage_records = true;
     }
   ];
   ```

   In `/etc/piqueld/config.toml`, pass the file to the service with
   `LoadCredential=`, as for the
   [tailnet auth key](../getting-started/install.md#pass-files-to-the-daemon),
   and refer to it by name:

   ```toml
   [[dns.providers]]
   name = "cloudflare" # optional: needed to manage a tunnel
   kind = "cloudflare"
   api_token_file = "cloudflare-dns-token"
   manage_records = true
   ```

   [`[[dns.providers]]`](../reference/configuration-settings.md#dnsproviders-table)
   lists every provider setting.

3. Restart the daemon, which reads the token only when it starts. On NixOS,
   rebuild the system. Elsewhere, reload the unit you edited first:

   ```console
   sudo systemctl daemon-reload
   sudo systemctl restart piqueld
   ```

### Check that it works

Ask piqueld to list your zones now. In the dashboard, select **Check DNS
providers** in **System status**: the **DNS provider (cloudflare)** row shows
the result.
On the host, with `piquelctl`:

```console
$ sudo piquelctl dns refresh
DNS provider: cloudflare: cloudflare (ready, manages route records): example.com
```

It lists every zone the token can read. piqueld also lists them when it
starts, and every hour. After you change the token's permissions or add a
zone, check again. Checking needs the `system:operate`
[permission](../accounts/permissions.md#grants), and seeing the result
`system:read`.

## Serve public routes through a Cloudflare Tunnel

Without a tunnel, the internet reaches your public routes on your server's
ports 80 and 443. With one, piqueld runs Cloudflare's `cloudflared` beside the
gateway. It connects out to Cloudflare, and Cloudflare sends your public
routes' requests back through that connection. Your server needs no inbound
port at all, which also works behind NAT. Private routes still arrive over
your tailnet.

Consider the trade-offs first:

- **Cloudflare sees all your public traffic unencrypted.** It serves HTTPS to
  your visitors, and forwards their requests through the tunnel. On your
  server, the tunnel's traffic stays on a network that only piqueld's own
  containers join, so your applications can't observe it.
- **Ports 80 and 443 close.** Every public route goes through the tunnel; you
  can't serve some on ports 80 and 443.
- **Cloudflare's free Universal SSL certificate covers one level of
  subdomain.** It covers
  `example.com` and `notes.example.com`, but not deeper names such as
  `x.staging.example.com`; see Cloudflare's
  [Universal SSL limitations](https://developers.cloudflare.com/ssl/edge-certificates/universal-ssl/limitations/).
- **The gateway no longer redirects HTTP to HTTPS.** Turn on Cloudflare's
  **Always Use HTTPS** to do it instead.
- **The tunnel connects with a post-quantum key agreement, or not at all.**
  `cloudflared` agrees on the keys of its connection to Cloudflare with the
  hybrid post-quantum key agreement X25519MLKEM768, so that a future quantum
  computer can't decrypt traffic recorded today. It doesn't fall back to a
  classical key agreement. It still falls back from QUIC, over
  UDP, to HTTP/2, over TCP.

### Create the tunnel

1. Set up a [Cloudflare DNS provider](#use-cloudflare-as-a-dns-provider),
   stored in piqueld or with a `name` in the configuration file. Its token
   needs **Account › Cloudflare Tunnel › Edit** on the account that owns
   your public routes' zones. Enable route records to automate the DNS step.
2. Once you have created your account, open
   **Settings → Connections → Cloudflare Tunnel** and select
   **Connect tunnel**. Onboarding leaves public traffic off.
3. Choose the provider. piqueld lists the accounts that own its zones.
   If several appear, choose the one to use. Check **Tunnel name**, then
   select **Create and connect tunnel**. The gateway applies the change
   without restarting piqueld. You can follow the connection on this page.

Already have a locally managed tunnel? Select **Import an existing tunnel**,
paste the credentials JSON and select **Import and connect**. Importing works
without a DNS provider.

To pause public routes, select **Turn off public traffic**. Private routes
keep running. To keep public routes
running on the host instead, choose **Switch to ports 80 and 443** in
Settings. Both keep the saved tunnel. **Forget tunnel** removes it from
piqueld. **Delete in Cloudflare** also deletes the remote tunnel and is
available only for tunnels piqueld created. Stop using the tunnel before
either action.

### Manage a tunnel on iPhone

On the **Server** tab, open **Cloudflare Tunnel**. The top of the screen says
how public traffic arrives now. With `settings:manage`, choose to create a
tunnel or to import credentials. To create one, choose the DNS provider and
account and enter a name. To import one, paste the credentials JSON. Check what
changes for public routes before you confirm.

To stop using a tunnel, tap **Use ports 80 and 443 instead** or **Turn off
public traffic**. **Forget saved tunnel** removes its credentials from
piqueld. **Delete in Cloudflare** also deletes the tunnel there, and only
works for tunnels piqueld created.

### Create the tunnel with piquelctl

Use the name of a [Cloudflare DNS provider](#use-cloudflare-as-a-dns-provider),
stored or in the configuration file. Its token also needs
**Account › Cloudflare Tunnel › Edit** on the account that owns your public
routes' zones. A successful zone check alone cannot
verify that permission. piqueld checks it when creating the tunnel.

```console
piquelctl tunnel accounts cloudflare
piquelctl tunnel create cloudflare --name piqueld
piquelctl tunnel status
```

With several accounts, add `--account-id <id>` to `create` using an ID from
`accounts`. To connect an existing locally managed tunnel, use
`piquelctl tunnel import --credentials-file <path>` with its JSON file.
piqueld encrypts the saved credentials, enables the gateway and starts
the connector. The gateway briefly interrupts existing routes as it changes
mode. Turn on [Always Use HTTPS](https://developers.cloudflare.com/ssl/edge-certificates/additional-options/always-use-https/)
in Cloudflare.

### Pin a tunnel in the configuration file

An enabled `[ingress.tunnel]` with a credentials file overrides any stored
tunnel. While it does, the API can only forget the stored one. Use this method
for a declarative installation. Removing the override and restarting restores the stored
selection. `enabled = false` is an override too: it
[keeps every tunnel off](#keep-tunnels-off-from-the-configuration-file).

The stored tunnel stays saved while the file overrides it. Settings and
`piquelctl tunnel status` show it as unused. To remove its credentials, select
**Forget saved tunnel**, or run `piquelctl tunnel forget <id>`. The configured
tunnel keeps running, and the forgotten one stays in Cloudflare. If you later
remove the override with no saved tunnel, public routes use ports 80 and 443
unless you [pause public routes](#leave-the-tunnel) first. To delete the
saved tunnel at Cloudflare too, remove the override first, or delete it in
Cloudflare's dashboard.

The tunnel is locally managed: piqueld configures it, and you never add
hostnames to it in Cloudflare.

1. On any machine, install `cloudflared` and log in to your Cloudflare
   account:

   ```console
   cloudflared tunnel login
   ```

2. Create the tunnel:

   ```console
   cloudflared tunnel create piqueld
   ```

   It prints the tunnel's ID, and writes its credentials to
   `~/.cloudflared/<tunnel-id>.json`. Cloudflare's
   [Create a locally-managed tunnel](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/do-more-with-tunnels/local-management/create-local-tunnel/)
   describes both commands. You don't need a `config.yml` or
   `cloudflared tunnel run`: piqueld does that part.

3. Copy the credentials file to your server, readable only by root, such as
   an agenix or sops-nix secret.

4. Turn on [Always Use HTTPS](https://developers.cloudflare.com/ssl/edge-certificates/additional-options/always-use-https/)
   for the zone in Cloudflare.

#### Load the credentials file

1. Point piqueld at the credentials file:

   ```nix
   services.piqueld.settings.ingress = {
     enabled = true;
     tunnel = {
       enabled = true;
       credentials_file = "/run/secrets/cloudflared-tunnel.json";
     };
   };
   ```

   Or in `config.toml`, with the file passed by `LoadCredential=`:

   ```toml
   [ingress.tunnel]
   enabled = true
   credentials_file = "cloudflared-tunnel"
   ```

2. Restart the daemon. It replaces the gateway to switch to the tunnel, which
   briefly interrupts your routes. On NixOS, rebuild the system. Elsewhere,
   reload the unit you edited first:

   ```console
   sudo systemctl daemon-reload
   sudo systemctl restart piqueld
   ```

### Point public hostnames at the tunnel

Point each public hostname at the tunnel with a proxied CNAME record to
`<tunnel-id>.cfargotunnel.com`:

```text
notes.example.com.   CNAME   6ff42ae2-765d-4adf-8112-31c55c1551ef.cfargotunnel.com.   ; proxied
```

If piqueld [manages your DNS records](dns-records.md), it creates them.
Otherwise, create them in Cloudflare, or, on the machine where you ran
`cloudflared tunnel login`, with
`cloudflared tunnel route dns piqueld notes.example.com`.
`piquelctl app route list` shows the record each route needs.

### Check that the tunnel works

On the host:

```console
$ sudo piquelctl status
...
Ingress: ready: Caddy is running and routing configuration is applied
Public traffic: Cloudflare Tunnel 6ff42ae2-765d-4adf-8112-31c55c1551ef (connected)
...
```

In the dashboard, **System status** shows a **Public traffic** row,
**Tunnel connected** once the tunnel reaches Cloudflare. A public route is `ready`
once piqueld reached it through the tunnel over trusted HTTPS.

### Leave the tunnel

To pause public routes, use `piquelctl settings set ingress.public false`.
This stops public routes, keeps private routes running, and keeps the
tunnel. To resume,
use `piquelctl tunnel connect <id>` with the ID from `piquelctl tunnel status`,
or `piquelctl settings set ingress.public true` for a file-pinned tunnel.

If the configuration file [sets public traffic](../operations/settings.md#serve-deployed-routes),
piqueld refuses these commands. Set `public` under `[settings.ingress]` to
`false` or `true` in the file and restart instead. On NixOS, use
`services.piqueld.daemonSettings.ingress.public`. Replace any former
`enabled` under `[ingress]` or `[settings.ingress]`: setting it to `false` can
also stop private routes.

To serve public routes on ports 80 and 443 again:

1. Run `piquelctl tunnel ports <id>`. For a file-pinned tunnel, remove
   `[ingress.tunnel]` from the file and restart first. With no saved tunnel
   selected, the restart itself opens ports 80 and 443 while public traffic
   is on. To keep them closed, turn off public traffic before you restart.
2. Make sure nothing in front of the server, such as a cloud provider's
   firewall, blocks TCP ports 80 and 443; see
   [Enable the gateway](routes.md#enable-the-gateway).
3. Replace each proxied CNAME record to the tunnel with A and AAAA records to
   your server. If piqueld [manages your DNS records](dns-records.md) and you
   set your [public addresses](dns-records.md#set-the-public-addresses), it
   does that itself.

Once stopped or switched to ports, `piquelctl tunnel forget <id>` removes
the connector locally. To delete a tunnel piqueld created, use
`piquelctl tunnel delete <id>` **instead**. This also deletes it at
Cloudflare and needs a DNS provider of the name it was created with, whose
token has Tunnel Edit on the account. Cloudflare
may take a moment to see the last connector disconnect. Imported tunnels
can only be forgotten locally.

### Keep tunnels off from the configuration file

Setting `enabled = false` turns every tunnel off, including one saved in
Settings. Leave the setting out to manage the tunnel in Settings or with
`piquelctl`.

1. To keep ports 80 and 443 closed while no saved tunnel is selected, turn off
   [public traffic](../reference/daemon-settings.md#ingresspublic). Otherwise
   the restart serves public routes on them.
2. Set the following in the daemon configuration. On NixOS, set
   `services.piqueld.settings.ingress.tunnel.enabled = false;`.

   ```toml
   [ingress.tunnel]
   enabled = false
   ```

3. Restart piqueld, or rebuild the system on NixOS. `piquelctl tunnel status`
   and the **Cloudflare Tunnel** card say that the configuration file turns the
   tunnel off, and creating, importing or connecting one is refused.

A running tunnel stops only once piqueld starts. If piqueld refuses to start,
the tunnel keeps running until you fix what the error names. That happens when
the file also
[turns off the tailnet node](tailscale.md#keep-the-node-off-from-the-configuration-file)
that serves the dashboard.

A saved tunnel stays saved. If it is the selected one, its public routes stop,
and ports 80 and 443 stay closed. To serve public routes on the ports instead,
run `piquelctl tunnel ports <id>`. To use the tunnel again, remove the setting
and restart or rebuild.

### Replace credentials after key recovery

If secret key recovery removed your connector, select **Replace tunnel** in
Settings. Import the original credentials or create a tunnel with an unused
name. The CLI accepts `tunnel import` and `tunnel create` in this state too.
If the configuration file [turns tunnels off](#keep-tunnels-off-from-the-configuration-file),
remove that setting and restart piqueld first.
The gateway can keep serving private routes throughout. The old tunnel stays
in Cloudflare. If the ID changes, update any manual CNAME records.

## Troubleshooting

- **`Choose a named Cloudflare DNS provider`.** No Cloudflare provider has
  that name. One from the configuration file needs a
  [`name`](../reference/configuration.md#name-a-provider) and a restart.
- **The host denied the request.** The DNS check runs inside the piqueld
  service. A successful `curl` in your shell doesn't test its access. On
  SELinux hosts, run `ps -C piqueld -o label,pid` and check
  `sudo ausearch -m AVC -ts recent -i` for `name_connect` denials for that
  process. Check service network restrictions before replacing the token.
- **`dns refresh` reports `Zone discovery failed` with `HTTP 403`.** The token
  is wrong or expired, or may lack **Zone › Zone › Read**.
- **`dns refresh` lists `no zones`.** The token's zone resources don't include
  your zone. Edit the token in Cloudflare, then run `dns refresh` again.
- **Certificates fail with `write record` and `HTTP 403`.** The token lacks
  **Zone › DNS › Edit** on that zone.
- **A route reports `dns_conflict` after `cloudflared tunnel route dns`.** With
  `manage_records`, piqueld doesn't own records it didn't create. Delete the
  CNAME record, and let piqueld create it.
- **Cloudflare Tunnel cannot read its configuration or credentials.** On
  the daemon host, check `sudo ls -laZ /var/lib/piqueld/ingress/tunnel`
  and, on SELinux, `sudo ausearch -m AVC -ts recent -c cloudflared -i`.
  The connector runs as the daemon's user. Keep both files private. After
  fixing access, select **Retry connection** in **Settings → Connections**.
  You can keep the tunnel, its DNS records and the private dashboard.
- **The tunnel stays disconnected.** Check [outbound traffic on port
  7844](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/configure-tunnels/tunnel-with-firewall/)
  over UDP and TCP. Keep inbound ports closed. The daemon logs include
  `cloudflared`'s own logs. While it is disconnected, public routes are
  unreachable. In the dashboard's **System status**, the **Public traffic**
  row shows **Tunnel disconnected**, and **HTTPS ingress** shows **Degraded**.
  If the logs show `TLS handshake with edge error: remote error: tls:
  handshake failure` or `CRYPTO_ERROR 0x128`, the TLS handshake with the
  other end failed. One cause is something between the host and Cloudflare,
  such as a proxy or firewall, that refuses X25519MLKEM768: piqueld has no
  setting to connect without it. A proxy that intercepts TLS and supports
  X25519MLKEM768 shows as a certificate error instead, `x509: certificate
  signed by unknown authority`.
- **Startup fails with `is not a cloudflared tunnel credentials file`.** The
  file must be the JSON file `cloudflared tunnel create` wrote, holding
  `AccountTag`, `TunnelSecret` and `TunnelID`, not `cert.pem` or a tunnel
  token.
- **A deeper name, such as `x.staging.example.com`, has no valid certificate
  through the tunnel.** Cloudflare's Universal SSL certificate doesn't cover
  it; see the
  [trade-offs](#serve-public-routes-through-a-cloudflare-tunnel). Use
  Cloudflare's Advanced Certificate Manager, or keep tunnel hostnames one
  level below the zone.
- **An application lost its routes when switching to or from the tunnel.**
  If an application's network is broken, the new gateway can't reach it, so
  piqueld withdraws that application's routes and switches anyway. Ingress
  health reports the application as degraded, its deployments fail with
  `ingress_unavailable` and are retried, and the daemon logs name it. Repair
  its network, for example by redeploying it, to restore its routes.
