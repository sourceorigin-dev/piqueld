# Wildcard routes and DNS-01 certificates

A wildcard route serves every name one level below a domain, such as
`alice.tenants.example.com` and `bob.tenants.example.com`. One route then
gives each of your users or tenants their own subdomain, without a manifest
change for each.

This page also explains DNS-01 certificates, which piqueld gets through your
DNS provider for wildcard and [private](private-routes.md) routes.

## Check which names match

For a route named `*.tenants.example.com`, try these names before deciding
whether you need another route.

| Requested name | Where it goes |
| --- | --- |
| `alice.tenants.example.com` | To the wildcard's service unless an [exact route](#exact-routes-win) takes precedence |
| `tenants.example.com` | Needs its own route for the parent name |
| `api.alice.tenants.example.com` | Needs a route that covers the extra level |

If you're only here to set up certificates, skip to
[DNS-01](#dns-01-certificates).

## Before you start

- The gateway is enabled; see
  [Serving an application over HTTPS](routes.md#enable-the-gateway).
- A DNS provider covers the domain: [Cloudflare](cloudflare.md) or
  [OVH](ovh.md). piqueld needs it to get the wildcard's certificate. Through a
  [Cloudflare Tunnel](cloudflare.md#serve-public-routes-through-a-cloudflare-tunnel),
  a public wildcard route needs no DNS provider.
- For the CLI examples, run `piquelctl` on the host or on a machine where
  you've signed in.

## Add a wildcard route

1. Add a route whose hostname starts with `*.`:

   - In the dashboard, add it under **Routes** on the application's
     **Networking** tab like any other route, with `*.tenants.example.com` as
     its **Hostname** and **Visibility** set to **Public**.
   - With `piquelctl`, quote the hostname so that your shell doesn't expand
     the `*`:

     ```console
     piquelctl app route add notes '*.tenants.example.com' web 3000 --visibility public
     ```

   - In the manifest:

     ```toml
     [[spec.routes]]
     hostname = "*.tenants.example.com"
     service = "web"
     port = 3000
     visibility = "public"
     ```

2. Create the DNS records for `*.tenants.example.com`: the same records an
   exact route of its visibility needs, such as an A record to your server for
   a public route. If piqueld [manages your DNS records](dns-records.md), it
   creates them.

3. Deploy the application.

The route matches `alice.tenants.example.com`, but neither
`tenants.example.com` nor `a.b.tenants.example.com`. Your service receives the
name the client asked for in the `Host` and `X-Forwarded-Host` headers, and
tells tenants apart with it.

## Check that it works

In the dashboard, the application's **Networking** tab lists the route in
**Where routes are served**. With `piquelctl`:

```console
piquelctl app route list notes
```

Once the route's state is `ready`, piqueld has reached a name below it over
trusted HTTPS: the first one-character name that no exact route has, such as
`a.tenants.example.com`. Its DNS records and certificate work, like an exact
route's.

## Exact routes win

- **An exact hostname always wins over a wildcard covering it.** Add
  `admin.tenants.example.com` as its own route, and the wildcard no longer
  serves it. This holds whichever application owns it, and whether it is
  public or private, so a wildcard never captures a hostname that exists
  already. The [webhook](webhooks.md) and
  [dashboard](private-routes.md#serve-the-dashboard-on-your-own-domain)
  hostnames, and the website's (`auth.public_url`), win too.
- **Names below a wildcard belong to its application.** Only that application
  can add an exact route below it. An exact name that another application
  routed before the wildcard existed stays that application's.
- **A wildcard can't lie inside a hostname piqueld uses itself.** With
  `hooks.example.com` as the webhook hostname, `*.hooks.example.com` is
  refused. `*.example.com` is accepted, and doesn't serve `hooks.example.com`.

## Wildcards in previews

A preview's hostnames can start with `*.` too, for example
`*.${{ env.slug }}.dev.example.com`. Each preview then has a subdomain per
tenant, with a certificate of its own. See
[previews](../applications/previews.md).

## DNS-01 certificates

The gateway gets most certificates the usual way: the certificate authority
connects to it on port 80 or 443 to check that it serves the hostname. That
can't work for:

- private routes and the [dashboard hostname](private-routes.md#serve-the-dashboard-on-your-own-domain),
  which the certificate authority can't reach;
- public wildcard routes, since only DNS can prove control of every name
  below a domain.

For those, piqueld gets the certificate itself, from Let's Encrypt unless you
[choose another authority](#choose-the-certificate-authority), through your
DNS provider:

1. It creates an `_acme-challenge` TXT record in the zone.
2. It waits until every nameserver of the zone serves the record, for up to
   10 minutes.
3. The certificate authority checks the record and issues the certificate.
4. piqueld deletes the record, even when issuing fails. If it can't, or the
   daemon stops first, it deletes the record on its next attempt, also after a
   restart. In one rare case it can't find the record again; see
   [Troubleshooting](#troubleshooting).

Your DNS credentials never leave the daemon: the gateway gets the
certificates, not the credentials. With a
[Cloudflare Tunnel](cloudflare.md#serve-public-routes-through-a-cloudflare-tunnel), Cloudflare serves public
wildcards' HTTPS, so they don't need DNS-01.

### Which certificate covers a hostname

A private hostname, or the dashboard's, shares the wildcard certificate of its
parent domain, when that parent is the provider's zone or inside it. Otherwise
it gets a certificate of its own. A wildcard route uses its own wildcard
certificate. An exact public hostname gets its own certificate from the
gateway. With the zone `piquel.fr`:

| Private hostname or wildcard route | Certificate |
| --- | --- |
| `admin.piquel.fr`, `staging.piquel.fr` | `*.piquel.fr` |
| `admin.staging.piquel.fr`, `*.staging.piquel.fr` | `*.staging.piquel.fr` |
| `piquel.fr` | `piquel.fr`, since its parent `fr` is outside the zone |

All the private previews below `dev.piquel.fr` therefore share one
certificate, `*.dev.piquel.fr`. Exact public routes below a public wildcard
keep their own certificates from the gateway. Exact private routes below it
share the wildcard's.

A hostname belongs to the provider with the longest zone containing it. A zone
that two providers both list is a conflict, and neither uses it.

### Choose the certificate authority

piqueld uses Let's Encrypt by default. It registers an account the first time
it needs a certificate, and accepts the authority's terms of service. You can
give the account an email address, for the authority's expiry and policy
notices, or use another ACME certificate authority.

You need `settings:manage`. In the dashboard:

1. Open **Settings**, then **Networking**.
2. On the **Certificate authority** card, select **Change**.
3. Enter the **Directory URL**, the HTTPS URL of the authority's ACME
   directory, and the **Email**, or leave **Email** empty for none.
4. Select **Save**.

On iPhone, open **Administration → Connections → DNS**. Expand **DNS-01
certificates** to see the directory and contact email. Clear the directory
for Let's Encrypt or the email for no contact, then tap **Save account**.
**Reset saved account** clears saved settings, including those overridden
by the host. The configuration file still takes precedence.

![The certificate authority dialog, with the Let's Encrypt directory and an email](../../images/networking/certificate-authority.png)

Or, with `piquelctl`:

```console
piquelctl dns acme set --email admin@example.com
piquelctl dns acme set --directory https://acme-staging-v02.api.letsencrypt.org/directory
```

Each option you leave out keeps its value, and `--no-email` removes the
email. `piquelctl dns acme show` prints the directory, the email, where each
comes from, and how many certificates fail. Through the API, the same
settings are at [`/api/v1/system/acme`](../reference/api.md).

Saving opens the account with the authority before anything changes:

- **With a directory piqueld already has an account at**, it updates that
  account's email.
- **With a new directory**, it registers a new account there, with the email.
- **If the authority refuses, or can't be reached**, piqueld saves nothing,
  keeps the account in use, and shows the authority's error, such as
  `acme_check_failed: the certificate authority could not open the ACME
  account: …`.

Certificates already issued stay in use. piqueld renews each with the new
account when it is due, and retries failed ones at once. Switching back to
an earlier directory reuses the account registered there.

**Reset** on the card, or `piquelctl dns acme reset`, forgets the saved
settings, including any the configuration file overrides. Fields the file
sets keep their value, and the others return to their defaults: Let's
Encrypt, without an email.

piqueld registers without external account binding, so the authority must
not require it: ZeroSSL, for example, can't be the directory. The authority
must also issue certificates for ECDSA P-384 keys, the only kind piqueld
orders.

#### Set it in the configuration file

[`directory`](../reference/configuration-settings.md#ingressacmedirectory) and
[`email`](../reference/configuration-settings.md#ingressacmeemail) in the
configuration file pin each field: Settings and the API can't change a field
the file sets, and show it as set by the configuration file. `email = ""`
pins no email. A field the file leaves out takes the saved value, or its
default. A value saved before the file set the field stays saved, shown as
**Saved, unused** on the card and in `piquelctl dns acme show`, and applies
again once the file stops setting it: **Reset** forgets it.

```nix
services.piqueld.settings.ingress.acme.email = "admin@example.com";
```

Or, in `config.toml`:

```toml
[ingress.acme]
email = "admin@example.com"
```

piqueld reads the file when it starts, without contacting the authority. It
opens the account, and gives it the email, when it next orders or renews a
certificate. A mistake in the file therefore shows as a failing certificate
rather than a refused change: check the **Certificate authority** card, or
`piquelctl dns acme show`, after a restart.

### Renewal and failures

piqueld checks its certificates every minute. It renews one when less than a
third of its lifetime remains: about 30 days before a 90-day certificate
expires. Each renewal comes with a new ECDSA P-384 key.

- A failed attempt is retried after 5 minutes, then twice as long after each
  new failure, up to every 6 hours.
- A certificate that no route needs any more isn't renewed, and is deleted
  once it expires.
- piqueld renews these certificates only while the daemon runs. Its
  certificates live in the data directory, under `ingress/`, so
  [back it up](../operations/backups.md#back-up) whole.

On the host, `piquelctl status` lists each certificate, the hostnames using it,
and its expiry, in UTC:

```text
Certificate: *.piquel.fr for admin.piquel.fr, staging.piquel.fr (expires at 2026-01-01 00:00:00Z)
```

A failing one adds a `Certificate problem:` line with the error. In the
dashboard, **System status** counts them on one row, such as **2 certificates**; opening
it lists each, marked **Issued**, **Pending**, **Failed**, or **Renewal
failing** when the latest attempt to renew a stored certificate failed, with
its routes, expiry and last error.

Each issue, renewal and deletion appears in the daemon's
[events](../operations/history.md). A destination
that receives [`daemon_failures` notifications](../operations/notifications.md)
is notified when a certificate that keeps failing to renew is less than 14
days from expiry. If it also receives `recovery` notifications, it is notified
again once the certificate recovers.

## Troubleshooting

- **A route is `failed` with `No DNS-01 certificate: no configured DNS
  provider zone contains <hostname>`.** No provider lists the hostname's zone.
  Check the provider's zones with `piquelctl dns refresh`, or **Check DNS
  providers** in the dashboard's **System status**; see
  [Cloudflare](cloudflare.md) or [OVH](ovh.md).
- **A route or certificate reports `zone <zone> is claimed by more than one
  DNS provider`.** `piquelctl dns refresh` prints the same problem as
  `DNS problem: Zones also claimed by another provider are not used: <zones>`.
  Two providers can see the same zone. Make sure only one does: narrow one
  token's zone resources, or remove the duplicate provider. Delete a stored
  one from **DNS providers** in the dashboard's **Settings**, or with
  `piquelctl dns provider delete NAME`, which applies at once. Remove one
  the configuration file lists from it, then restart the daemon. Don't
  delete the zone from your DNS host: that can break the domain's DNS.
- **A certificate fails with `was not visible on every authoritative
  nameserver`.** The TXT record didn't reach every nameserver within 10
  minutes. piqueld tries again later.
- **A private route below a public wildcard answers 404 on the internet.**
  That's expected: the public listener completes the connection with the
  wildcard's certificate, but the wildcard doesn't serve names that have their
  own route.
- **Your hostname is refused with `hostname_conflict`.** Another application
  has a wildcard above it, or piqueld uses the hostname itself.
- **An old `_acme-challenge` TXT record stays in the zone.** The daemon
  stopped while creating it, before the provider returned the record's ID.
  piqueld then looks the record up by its value, which needs permission to
  list records. Without it, such as at OVH without
  [`manage_records`](../reference/configuration-settings.md#dnsprovidersmanage_records), piqueld
  logs a warning and leaves the record. Delete it at your DNS provider: too
  many values at that name make the certificate authority reject validation.
