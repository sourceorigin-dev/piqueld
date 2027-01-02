# Registering with the push relay

The push relay lets piqueld alert your users' phones, even while the phone
is locked and can't reach the daemon. piqueld never contacts it unless you,
the operator, turn the registration on. This page covers that consent, what
the relay receives and keeps, and how to turn it off.

Registering only makes alerts possible. Each user still chooses, on their
phone, [whether it receives any](#what-phones-are-alerted-of).

## Before you start

- Turning the registration on or off needs `settings:manage`; reading its
  state needs `system:read`. See [permissions](../accounts/permissions.md).
- Run the `piquelctl` commands on the host, or on any machine where
  `piquelctl` is [signed in](../getting-started/first-account.md#sign-piquelctl-in).
- The daemon needs outbound HTTPS to the relay, `https://push.piqueld.dev`
  unless [`[push] relay_url`](../reference/configuration-settings.md#pushrelay_url)
  names another. The relay never connects to the daemon, and needs no route,
  port or tailnet access to it.

## What the relay receives

Registering sends an empty request. The relay answers with a random
installation ID and secret, and piqueld encrypts the secret with its
[secret key](../reference/configuration.md#secret-storage). The relay learns nothing else about the
installation: no URL, hostname, version, account or application. It sees the
address the request comes from, as any server does, and doesn't store it.

Once a user lets a phone receive alerts, piqueld adds a subscription for that
phone, with:

- a random key piqueld made up for that sign-in, so the phone opens the right
  profile;
- the push provider, such as Apple's, and the token that provider addresses
  the phone by.

An alert names only its category, such as a failed deployment or a
recovery. The phone fetches any detail from the daemon itself.

Once registered, piqueld sends the relay's own secret with each request, to
show which installation asks. No request carries a daemon URL, a manifest, a
branch name, a log line, or any other credential or secret: the relay's
contract has no field that could hold one.

## Turn the registration on

On the dashboard, open **Settings** under System. On the **General** tab,
under **Push relay**, turn on **Register with the push relay**.

Or with `piquelctl`:

```console
piquelctl settings set push.enabled true
```

piqueld registers at once. To pin the choice in the daemon's configuration
file instead, set it under `[settings.push]`, then restart the daemon:

```toml
[settings.push]
enabled = true
```

On NixOS, set `services.piqueld.daemonSettings.push.enabled = true;`.

## Check that it works

Open **Daemon status** on the dashboard and find **Installation checks**, or
run `piquelctl doctor`. The **Push relay** check reads:

- **ready** once registered, with when;
- **pending** while piqueld registers or removes a registration;
- **degraded** while the relay can't be reached, with the error. piqueld
  retries every five minutes;
- **unconfigured** or **disabled** while the registration is off.

## Monitor daemon heartbeats

Register first, then turn on monitoring separately. It starts off. Every
minute piqueld sends the relay a sequence number, the number of misses to
wait for and the subscription IDs allowed to receive daemon alerts. The
relay uses its own clock. After three missed check-ins by default, it alerts
each eligible phone once. The first new check-in triggers one recovery.

Only phones that allowed alerts and had `system:read` at the last check-in
qualify. If a session ends or loses access during an outage, the relay can
still alert it until the subscription is removed or piqueld checks in again.

### In the dashboard

1. Under **Settings**, open **General** and find **Push relay**.
2. Turn on **Send daemon heartbeats**.
3. Choose **Test heartbeat** to check in immediately. This restarts the
   timer. To change it, edit **Misses before alerting** (2 through 60).
4. Before maintenance, turn on **Pause heartbeats**. Turn it off to resume.
   To stop monitoring and keep event alerts, turn off **Send daemon heartbeats**.

### With piquelctl

```console
piquelctl settings set push.heartbeat true
piquelctl settings test-heartbeat
piquelctl settings set push.heartbeat_misses 5
piquelctl doctor
```

Pause before maintenance, check that the relay confirmed the change, then
resume afterwards.

```console
piquelctl settings set push.heartbeat_paused true
piquelctl doctor
piquelctl settings set push.heartbeat_paused false
```

To stop only heartbeats, run `piquelctl settings set push.heartbeat false`.

### With the HTTP API

Use `PUT /api/v1/system/settings/{key}` with the same keys and a body such as
`{"value":true}`. Use `POST /api/v1/system/heartbeat/test` for an immediate
check-in. Both need `settings:manage`. With `system:read`, look for
`heartbeat` under `features` in `GET /api/v1/system/checks`.

### Pin monitoring on the host

To prevent live changes to a setting, pin it on the host and restart piqueld.

```toml
[settings.push]
enabled = true
heartbeat = true
heartbeat_misses = 3
```

On NixOS use the same keys under `services.piqueld.daemonSettings.push`.
Leave `heartbeat_paused` unset to allow pausing from the dashboard or CLI.

### Check the current state

Find **Daemon heartbeat** under **Installation checks** on **Daemon status**
or in `piquelctl doctor`. On iPhone, open **Server**, **Health**, then
**Run checks**. Check the relay address, last confirmed check-in and threshold.
Testing confirms the relay received a heartbeat. Use a phone's test alert
separately to check provider delivery.

Wait for **disabled** before stopping the daemon for maintenance. If the
check is **degraded**, the relay may still alert. Check outbound connectivity
and that the relay supports heartbeats. piqueld retries every minute.
Turning registration off removes monitoring with the installation. Check
**Push relay** for confirmation of removal.

### Interpret an alert

A stopped daemon and a lost outbound connection can both interrupt check-ins.
Check the host and its connection to the relay. The relay must itself be
running to alert you. If both share a host, losing that host can silence both.

A phone disconnected from the tailnet may still receive alerts while it
can't read the dashboard. A running daemon can keep checking in while a
readiness check fails, for example when it can't reach Docker. Recovery
means the relay heard from piqueld again. Check readiness and the phone's
tailnet connection separately.

## What phones are alerted of

A phone that allowed alerts gets one when a build or deployment fails, a
service stops running as deployed, or piqueld itself fails, and one when each
recovers. These are the failures and recoveries
[notifications](notifications.md) report, from when the phone allowed alerts.
Something that failed before then still alerts when it recovers.

Before each event alert, piqueld checks what the phone's account may read at that
moment. Failures of an application need `events:read` on it, and those of
piqueld need `system:read`. Previews never alert phones. If the relay can't be
reached, piqueld tries again every minute, and drops an alert an hour after
what it reports.

An alert ends up on the phone's lock screen as a fixed sentence, such as
"Deployment failed". It never says which application or installation.

## See and stop a phone's alerts

A session whose phone gets alerts says **Alerts its phone** under **Sessions
and API tokens** on the account's page, and `alerts its phone` in
`piquelctl token list`. Its user turns them off in the app.
[Revoking the session](../accounts/accounts.md#revoke-sessions-and-tokens)
stops them too, as does signing out or the session expiring.

piqueld stops at once. When the user turns alerts off, it also asks the relay
to forget the phone then. Otherwise it does so when it next checks in, within
the hour.

## Turn the registration off

On the dashboard, open **Settings** under System. On the **General** tab,
turn off **Register with the push relay**. Or with `piquelctl`:

```console
piquelctl settings set push.enabled false
```

If the configuration file or NixOS turns it on, set it to `false` there and
restart the daemon. piqueld then:

1. Retires the registration at once, in the same change as the setting, and
   keeps its encrypted secret only to ask for its deletion.
2. Asks the relay to delete the installation and every phone's subscription.
   If the relay can't be reached, piqueld retries for 30 days. The relay
   checks hourly for idle installations. It removes the installation and
   its subscriptions at the first successful check after 30 days of inactivity.

Turning the registration on again registers a new installation. The old
subscriptions don't come back: each user allows alerts on their phone again.

Naming another relay in `[push] relay_url` does the same at the old relay,
and registers a new installation with the new one.

## What the relay keeps, and for how long

| Data | Kept until |
| --- | --- |
| Installation ID, and a SHA-256 digest of its secret | the relay processes a deletion request or completes its first successful hourly check after 30 idle days |
| Each subscription's profile key, provider and provider token | its removal, its installation's deletion, or the provider reports the token unregistered |
| Heartbeat deadline, eligible subscriptions and delivery state | Updated on check-in, cleared on disarm or removal. The sequence number stays until the installation is removed to reject late requests |
| Alert contents | Never stored |

The relay's logs name an installation or subscription only when it is added,
given a new token or removed. For an alert they give its category and outcome,
and nothing that says whose it was. They never hold a token or profile key,
and are kept for at most 30 days.

While registered, piqueld checks in every hour, which keeps the installation
from expiring, and replaces its secret every day. The relay limits each
installation to 720 requests a minute.

## Limits

- [Recovering a lost secret key](../reference/configuration.md#recovering-from-a-lost-key) discards the
  registration with the other stored secrets. piqueld registers anew while
  `push.enabled` is on. The relay removes the old installation at the first
  successful hourly check after 30 idle days.
- Recovering the key, turning the registration off, or naming another relay
  ends every phone's alerts. Each user turns them on again in the app.
- If the daemon loses the registration secret, it cannot disarm the old
  registration. The relay can still report missed check-ins until it expires.
- The relay checks deadlines every five seconds. It tries a failed heartbeat
  alert up to three times, a minute apart. A provider accepting an alert
  cannot guarantee that it appeared on a locked phone.
