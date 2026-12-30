# OVH

Connect the OVHcloud account that holds your DNS zone. Decide what
piqueld should manage before you [create the API keys](#create-the-api-keys)
and [save the provider](#set-it-up).

- For certificates on private or wildcard routes, leave route record
  management off if you already maintain the addresses yourself. piqueld
  still writes the challenge records for [DNS-01](wildcards.md#dns-01-certificates).
- For automatic address changes too, enable [record management](dns-records.md)
  and check which hostnames piqueld [owns](dns-records.md#records-piqueld-owns).

[Check the zone list](#check-that-it-works) before adding a route. Allow
time for [OVH's nameservers](#how-piqueld-uses-ovh) to reflect a change.

## Before you start

- Your domain's DNS zone is hosted at OVHcloud.
- You can create API keys for the OVHcloud account that holds the zone.

## Create the API keys

piqueld signs its requests with three values: an application key, an
application secret, and a consumer key. You create all three at once on
OVHcloud's token creation page; OVHcloud's
[first steps with the API](https://docs.ovhcloud.com/en/guides/manage-and-operate/api/first-steps)
explains how.

When the page asks for the rights, add these:

| Method | Path | piqueld uses it to |
| --- | --- | --- |
| `GET` | `/domain/zone` | list your zones |
| `POST` | `/domain/zone/*` | create records, and apply the zone's changes |
| `DELETE` | `/domain/zone/*` | delete records |

If piqueld [manages your routes' DNS records](dns-records.md), add these too:

| Method | Path | piqueld uses it to |
| --- | --- | --- |
| `GET` | `/domain/zone/*` | read records |
| `PUT` | `/domain/zone/*` | update records |

piqueld uses the keys for as long as the daemon runs. Choose a validity that
doesn't expire, or replace the keys before they do.

## Set it up

Store the keys in piqueld, from the dashboard or `piquelctl`. piqueld
encrypts them, and uses them at once, without a restart. Changing DNS
providers needs the `settings:manage`
[permission](../accounts/permissions.md#grants).

1. In the dashboard, open **Settings** under System, then its
   **Connections** tab. In **DNS providers**,
   select **Add provider**.
2. Enter a **Name**, such as `ovh`.
3. To let piqueld manage your routes' DNS records, check **Create, update and
   delete routes' DNS records in its zones**. Check it before creating the
   keys, so they get the rights it needs.
4. Choose **OVH** as the **Provider**, and choose your account's region.
5. Select **Create keys at OVH** to open the region's token creation page
   with the rights above filled in, if you haven't created the keys yet.
   Paste the **Application key**, **Application secret** and **Consumer
   key**.
6. Select **Save provider**. piqueld lists the keys' zones first, and refuses
   keys OVH rejects, saying why.

With `piquelctl`, pass the region and answer each prompt; nothing you type
is shown:

```console
$ piquelctl dns provider set ovh --ovh ovh-eu --manage-records true
Application key (hidden):
Application secret (hidden):
Consumer key (hidden):
DNS provider: ovh: ovh (ovh-eu), manages route records (changed at 2026-12-10 09:00:00Z)
```

`--application-key-file`, `--application-secret-file` and
`--consumer-key-file` read the keys from files instead. Over the API, the
same request is [`PUT /api/v1/system/dns/providers/{name}`](../reference/api.md).

### In the configuration file

You can also define the provider in the configuration file. It appears as
**Read-only** in **Settings → Connections → DNS providers**. To change or
remove it, edit the file and restart piqueld. You can still add and manage
other accounts in the dashboard or with `piquelctl`. An optional `name`
replaces a stored account of that name; see
[named providers](../reference/configuration.md#name-a-provider).

1. Save each value in its own file that only root can read, such as agenix or
   sops-nix secrets.

2. Add the provider to your configuration. `endpoint` is the region of your
   OVHcloud account:

   ```nix
   services.piqueld.settings.dns.providers = [
     {
       kind = "ovh";
       endpoint = "ovh-eu";
       application_key_file = "/run/secrets/ovh-application-key";
       application_secret_file = "/run/secrets/ovh-application-secret";
       consumer_key_file = "/run/secrets/ovh-consumer-key";
       # Only to let piqueld manage routes' DNS records.
       manage_records = true;
     }
   ];
   ```

   | `endpoint` | Account region | API |
   | --- | --- | --- |
   | `ovh-eu` | Europe | `https://eu.api.ovh.com/1.0` |
   | `ovh-ca` | Canada | `https://ca.api.ovh.com/1.0` |
   | `ovh-us` | United States | `https://api.us.ovhcloud.com/1.0` |

   In `/etc/piqueld/config.toml`, pass each file to the service with
   `LoadCredential=`, as for the
   [tailnet auth key](../getting-started/install.md#pass-files-to-the-daemon),
   and refer to it by name:

   ```toml
   [[dns.providers]]
   kind = "ovh"
   endpoint = "ovh-eu"
   application_key_file = "ovh-application-key"
   application_secret_file = "ovh-application-secret"
   consumer_key_file = "ovh-consumer-key"
   manage_records = true
   ```

   [`[[dns.providers]]`](../reference/configuration-settings.md#dnsproviders-table)
   lists every provider setting.

3. Restart the daemon, which reads the files only when it starts. On NixOS,
   rebuild the system. Elsewhere, reload the unit you edited first:

   ```console
   sudo systemctl daemon-reload
   sudo systemctl restart piqueld
   ```

## Check that it works

Ask piqueld to list your zones now. In the dashboard, select **Check DNS
providers** in **System status**: the **DNS provider** row shows the result.
On the host, with `piquelctl`:

```console
$ sudo piquelctl dns refresh
DNS provider: ovh (healthy, manages route records): example.com
```

It lists every zone the keys can see. piqueld also lists them when it starts,
and every hour, so a zone you add later is found within the hour. Checking
needs the `system:operate` [permission](../accounts/permissions.md#grants),
and seeing the result `system:read`.

## How piqueld uses OVH

- OVHcloud applies record changes only when the zone is refreshed. piqueld
  refreshes the zone after each change.
- Changes can take several minutes to reach OVHcloud's nameservers. Before it
  asks for a certificate, piqueld waits up to 10 minutes for its
  `_acme-challenge` record to appear on each of them.
- OVHcloud can't proxy records like Cloudflare does, so a
  [Cloudflare Tunnel](cloudflare.md#serve-public-routes-through-a-cloudflare-tunnel)
  can't serve routes in an OVH zone.

## Troubleshooting

- **`dns refresh` reports `unhealthy` with `Zone discovery failed`.** For
  `HTTP 403`, check that the keys are correct, haven't expired and allow
  [`GET /domain/zone`](#create-the-api-keys). The status message omits the
  response body. For details from OVHcloud, look for
  `DNS zone discovery failed` in the daemon log.

  piqueld keeps using the zones it found before. It tries again after a
  minute, then less and less often, up to every 15 minutes.
- **You replaced a key file, and nothing changed.** piqueld only reads the
  files when it starts. Restart the daemon.
- **A certificate fails with `was not visible on every authoritative
  nameserver`.** The zone's change didn't propagate within 10 minutes. piqueld
  tries again later; see [renewal](wildcards.md#renewal-and-failures).
- **A tunnel route's DNS records stay `pending`.** Tunnel routes need a
  proxied CNAME record, which only a Cloudflare zone can hold. Move the zone to
  Cloudflare, or serve the route on ports 80 and 443.
