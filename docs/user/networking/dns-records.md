# Managing DNS records

piqueld can create your routes' DNS records itself, keep them pointing at the
right place, and delete them when you remove a route. This page turns that on.
Without it, you create each route's records by hand, as the other networking
pages describe.

## Choose what piqueld should manage

- To point a hostname at a service, [connect Cloudflare](cloudflare.md#use-cloudflare-as-a-dns-provider)
  or [OVH](ovh.md#set-it-up), then [enable record management](#set-it-up).
  For public routes on ports 80 and 443, [set the public addresses](#set-the-public-addresses).
  Check [which records piqueld owns](#records-piqueld-owns)
  before changing an existing zone.
- To prove control of a domain for a certificate, follow
  [DNS-01](wildcards.md#dns-01-certificates). This is also how you get a
  certificate for a [wildcard](wildcards.md#add-a-wildcard-route).

After setup, [check the records](#check-that-it-works). Before you
[turn management off](#turn-it-off), decide who will keep them up to date.

## Before you start

- A [Cloudflare](cloudflare.md) or [OVH](ovh.md) account hosting the zone,
  with the credentials those pages describe.
- For public routes on ports 80 and 443, your server's public IP addresses.
- Run `piquelctl` on the host, or on any machine where it is signed in.

## Manage providers on iPhone

From **Administration → Connections → DNS**, choose **Add provider**.
Enter a unique name, choose Cloudflare or OVH and supply the credentials.
For OVH, choose the account region. Leave **Manual records** selected
to use DNS for certificates only, or choose **Manage records** to let
piqueld change route records. **Verify and save** checks zone access first.

Tap a saved account to replace credentials or change record management.
Deleting a saved account leaves its records in place and may interrupt
renewals. Configured accounts take precedence. Deleting an overridden
account leaves the configured one active. Changes need `settings:manage`.

## Set it up

1. Let the provider manage records. In the dashboard, open **Settings**
   under System, then its **Connections** tab, and select **Edit** on the
   provider in **DNS providers**. Check **Create, update and delete routes'
   DNS records in its zones**, and select **Save provider**. Or, with
   `piquelctl` (replacing `NAME` with the account's name, such as
   `cloudflare` or `ovh`):

   ```console
   piquelctl dns provider set NAME --manage-records true
   ```

   Changes to named accounts take effect immediately. For a provider marked
   **Read-only**, set
   [`manage_records`](../reference/configuration-settings.md#dnsprovidersmanage_records)
   in the configuration file and restart piqueld. On NixOS, rebuild the
   system after changing the provider:

   ```nix
   services.piqueld.settings.dns.providers = [
     {
       kind = "cloudflare";
       api_token_file = "/run/secrets/cloudflare-dns-token";
       manage_records = true;
     }
   ];
   ```

   Or, in `config.toml`:

   ```toml
   [[dns.providers]]
   kind = "cloudflare"
   api_token_file = "cloudflare-dns-token"
   manage_records = true
   ```

2. For public routes on ports 80 and 443, set your server's public
   addresses, as [Set the public addresses](#set-the-public-addresses)
   describes. With a
   [Cloudflare Tunnel](cloudflare.md#serve-public-routes-through-a-cloudflare-tunnel),
   piqueld writes a CNAME record instead, and doesn't need them.

piqueld only manages records in the zones of providers that set
`manage_records`. Other providers' zones stay yours to manage.

## Set the public addresses

Public routes on ports 80 and 443 get A and AAAA records to your server's
public addresses. piqueld applies a change within seconds, without a
restart, and changes only the records it owns. Saving addresses never turns
public traffic on or off.

In the dashboard:

1. Open **Settings** under System, then its **Networking** tab.
2. In **Public addresses**, select **Change**.
3. Type the addresses, separated by spaces or commas. Under the field,
   piqueld suggests the addresses this server reaches the internet from:
   select **Use** to add one.
4. Select **Preview changes**. The table lists each public hostname, its
   records now and after, and what piqueld does to them.
5. Select **Save addresses**. It stays disabled until you preview exactly
   what you typed.

![The Public addresses dialog: 203.0.113.10 typed, a suggestion to use it, and a preview where hello.example.com gets a new A record and hooks.example.com is repointed](../../images/networking/public-addresses.png)

With `piquelctl`, preview first, then save:

```console
piquelctl dns addresses check 203.0.113.10 2001:db8::10
piquelctl dns addresses set 203.0.113.10 2001:db8::10
```

`set` prints the same preview and asks you to confirm; `--yes` skips both.
`piquelctl dns addresses show` prints the addresses, where they come from and
the suggestions.

To pin them instead, set
[`public_addresses`](../reference/configuration-settings.md#ingresspublic_addresses)
in the configuration file, then rebuild the system or restart the daemon:

```nix
services.piqueld.settings.ingress.public_addresses = [ "203.0.113.10" "2001:db8::10" ];
```

Or, in `config.toml`:

```toml
[ingress]
public_addresses = ["203.0.113.10", "2001:db8::10"]
```

While the file sets them, even to `[]`, Settings and `piquelctl` can't change
them. Addresses saved before stay saved and apply again once the file no
longer sets them.

List an IPv6 address only if public IPv6 traffic actually reaches your
server.

### Which address to use

piqueld finds its suggestions in this server's own routing table. It never
asks an outside service what your address is. So it can be wrong:

- A **public** suggestion is an address on this server. A firewall, load
  balancer or floating IP in front of it can still answer on another one.
- A **private** suggestion, such as `192.168.1.10` or `10.0.0.5`, means the
  server is behind NAT. Use your router's or hosting provider's public
  address, which you find in their console.

The preview warns about a private address you type. piqueld still saves it,
for setups where every visitor is on the same network.

### What the preview says

| Change | Meaning |
| --- | --- |
| `create` | piqueld claims the name and creates its records. |
| `update` | piqueld repoints the records it owns. |
| `unchanged` | The records already match. |
| `release` | Without addresses, piqueld stops keeping its records current and leaves them as they are. |
| `manual` | No provider manages the zone, or there are no addresses: you keep the records. |
| `conflict` | Records piqueld doesn't own are there. It never overwrites them; see [records piqueld owns](#records-piqueld-owns). |
| `unpublished` | Public traffic is off, or goes through the tunnel, so the addresses aren't published. |
| `unavailable` | The DNS provider couldn't be read. The daemon logs say why. |

The preview covers public routes, and the [webhook](webhooks.md) and
[MCP](mcp.md) hostnames. Routes of applications you can't read are counted,
not named.

## What piqueld creates

| Route | Records |
| --- | --- |
| Public, on ports 80 and 443 | A and AAAA records to the [public addresses](#set-the-public-addresses). Without any, you create them. |
| Public, through a Cloudflare Tunnel | A proxied CNAME record to `<tunnel-id>.cfargotunnel.com`. |
| Private | A and AAAA records to the [apps node's](private-routes.md) tailnet addresses. |

- The [webhook hostname](webhooks.md) and the [MCP hostname](mcp.md) get a public route's records while
  the gateway serves it, and the
  [dashboard hostname](private-routes.md#serve-the-dashboard-on-your-own-domain)
  a private route's.
- A [wildcard route](wildcards.md) gets its records on its wildcard name,
  `*.<parent>`. Exact routes' records below it are more specific, so they
  override it.
- A and AAAA records have a 5-minute TTL. On Cloudflare, records to your
  server's addresses aren't proxied: piqueld turns proxying back off if you
  turn it on.

piqueld writes a record once the gateway serves the route, and deletes it once
the gateway no longer does. It checks every 10 seconds whether records need to
change, and reads them back every 5 minutes to repair any you changed by hand.
So when the apps node's tailnet addresses change, its records follow within
about 20 seconds, plus the time the provider takes to publish them.

## Records piqueld owns

Before it writes a hostname's records, piqueld creates a TXT record next to
them that marks them as its own: `_piqueld.<hostname>`, holding this
installation's ID. For a wildcard, it is `_piqueld._wildcard.<parent>`.
`piquelctl status` prints the installation's ID after `instance`.

piqueld never overwrites records it doesn't own. If a hostname already has an
A, AAAA or CNAME record without that TXT record, or another installation also
claims it, its route reports `dns_conflict` and lists the records in the way.
Once you've checked that they're stale, and not serving another installation,
remove them, and piqueld writes its own. Otherwise, use another hostname.
piqueld leaves other record types at the hostname, such as MX or TXT records,
alone.

Don't delete the `_piqueld` records: without them, piqueld no longer
recognizes its own records, and the hostname reports `dns_conflict`.

## Check that it works

To check that every public hostname's records match the public addresses,
select **Check records** in **Public addresses**, or run:

```console
piquelctl dns addresses check
```

Every managed hostname should say `unchanged`.


In the dashboard, the application's **Networking** tab shows each route's DNS in
the **DNS** and **DNS records** columns of **Where routes are served**. With
`piquelctl`, the `DNS` and `RECORDS` columns show the same:

```console
piquelctl app route list hello
```

The DNS state is one of:

| State | Meaning |
| --- | --- |
| `managed` | piqueld created the records and keeps them current. |
| `pending` | piqueld will write them, but hasn't yet: the gateway doesn't serve the route yet, the apps node has no tailnet addresses yet, private routes are turned off, or the provider failed and piqueld retries after a minute, then less often, up to every hour. |
| `dns_conflict` | Records piqueld doesn't own are in the way. |
| `manual` | No provider manages the zone, a public route has no public addresses, the provider couldn't list its zones, or two providers list the zone. You create the records. |
| `tailscale` | The route's hostname names a [Tailscale Service](private-routes.md#use-a-tailscale-service-instead-of-a-domain), which Tailscale's MagicDNS answers for. There are no records. |

**DNS records** and `RECORDS` show what the hostname needs, whoever creates
it. A route's URL stays pending while its DNS state is `pending` or
`dns_conflict`.

To see which providers manage records, open **System status** in the
dashboard: each provider's **DNS provider** row says **Manages route DNS
records**, or **Route DNS records are manual**. On the host, `piquelctl
status` says the same:

```text
DNS provider: cloudflare: cloudflare (ready, manages route records): example.com
```

For an unnamed provider in the configuration file, the line starts at its
kind.

Each change appears in the daemon's
[events](../operations/history.md). A failed write
also records a `dns_records_failed` diagnostic.

## Turn it off

Unchecking the box, `piquelctl dns provider set NAME --manage-records false`,
removing `manage_records`, or saving no public addresses
(`piquelctl dns addresses set --none`, or `reset` to forget the saved ones)
leaves the existing records in place. Turning public and private traffic both off deletes the records
piqueld manages, once the gateway has stopped. Turning only one off keeps the
records of its routes.

## Troubleshooting

- **A route reports `dns_conflict`.** Its hostname has records piqueld
  doesn't own, such as one you created by hand or with
  `cloudflared tunnel route dns`. Until the route is `ready`, its message
  lists them. Delete them once you've checked that nothing else uses them;
  see [records piqueld owns](#records-piqueld-owns).
- **A route stays `pending` with `The DNS provider could not update the
  records`.** Check the provider's credentials and permissions on its page,
  and the daemon logs. piqueld retries after a minute, then waits twice as
  long after each failure, up to an hour; a change to the route, or a restart,
  retries at once.
- **A tunnel route stays `pending` in an OVH zone.** OVH can't hold the
  proxied CNAME a tunnel route needs. Move the zone to Cloudflare.
- **After a restart, every route's DNS state is `pending` for a while.**
  piqueld waits for the gateway to apply its configuration before it changes
  any record.
- **After reinstalling piqueld with a new database, every route reports
  `dns_conflict`.** The new installation has a new ID, so it doesn't own the
  records the old one created. Delete them, with their `_piqueld` TXT records,
  and piqueld writes its own.
