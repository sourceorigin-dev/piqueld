# Push relay

The push relay, `piqueld-relay` (`apps/piqueld-relay`), lets installations
alert their users' phones without holding push provider credentials, and
without the relay ever reaching a daemon. The user guide's
[push relay page](../../user/operations/push-relay.md) covers consent, what
the relay keeps and how to turn it off; this page is the contract.

## Contract

`piqueld_core::push` holds the wire types both sides share, and
`piqueld_core::push::paths` the endpoints. Values are closed enums,
opaque tokens or numbers, so no request can carry a daemon URL, credential, manifest,
branch name, log line or secret: an alert is only an `AlertCategory`, and
the relay refuses unknown fields.

| Endpoint | Caller | Does |
| --- | --- | --- |
| `POST /v1/installations` | anyone, no body | Enrolls an installation, answering its `Credential` once |
| `POST /v1/installation/secret` | installation | Replaces its secret, answering the new one |
| `PUT /v1/installation/heartbeat` | installation | Checks in or disarms monitoring, answering 204 |
| `DELETE /v1/installation` | installation | Removes it and its subscriptions |
| `GET /v1/subscriptions` | installation | Lists its subscriptions, without tokens |
| `POST /v1/subscriptions` | installation | Adds one for a profile, or replaces that profile's token |
| `PUT /v1/subscriptions/{subscription}/token` | installation | Replaces a subscription's provider token |
| `DELETE /v1/subscriptions/{subscription}` | installation | Removes a subscription |
| `POST /v1/subscriptions/{subscription}/alerts` | installation | Hands an `Alert` to the provider |
| `GET /health` | anyone | Answers 204 |

An installation authenticates with `Authorization: Bearer <id>.<secret>`.
The relay stores only each secret's SHA-256 digest. After a rotation the
previous secret works until the new one is first used, so a daemon that
loses the answer keeps its access. A subscription another installation owns
is answered as missing, 404, like one that doesn't exist. These endpoints'
refusals carry a `RelayError` whose `code` is a `RelayErrorCode`.

The relay admits 720 requests a minute per installation and 30 enrollments a
minute in all (`INSTALLATION_REQUESTS`, `ENROLLMENTS`), answering 429 with
`Retry-After` beyond them, and holds at most 50 subscriptions per
installation (`MAX_SUBSCRIPTIONS`).

The relay sees every request come from its reverse proxy, so it can't tell
anonymous callers apart: one could use up the enrollment limit for everyone.
The proxy must limit enrollments, and requests answered 401, by client
address.

## Retention

- The relay removes an installation and its subscriptions on request or
  at the first successful hourly `Relay::prune` after 30 idle days
  (`IDLE_RETENTION`). Authenticated requests other than deletion reset
  the idle timer.
- A subscription is removed when its installation asks, with its
  installation, or when the provider reports its token unregistered.
- The relay stores no alert contents. Request counts
  cover one minute, live in memory, and are dropped every hour.
- Logs, on standard output, name an installation or subscription only when it
  is added, given a new token or removed, and give an alert's category and
  outcome without either.
  They never hold a token or profile key. Whoever runs the relay must delete
  them, and any reverse proxy's, within 30 days.

## The daemon's side

The daemon module `push` keeps the registration as the setting
`push.enabled` asks. Off, it contacts the relay only to remove retired
registrations. On, it enrolls, checks the registration hourly, rotates the
secret daily, using the new one at once so the relay retires the previous,
and enrolls anew after a 401. Each registration records its relay's URL, so a
changed `[push] relay_url` retires it and never shows its credential to the
new relay. The store keeps the current registration in `push_installation`
and retired ones in `push_retired_installations`, their secrets encrypted as
`SecretOwner::PushInstallation`.

`Store::set_setting` retires the registration in the same transaction that
turns `push.enabled` off, and `Store::save_push_enrollment` retires one that
completes after it, so turning the setting on again always enrolls a new
installation: no subscription made before can be reached again. Anything
the daemon later records per subscription must belong to the current
`push_installation` row, so retiring it leaves nothing behind.

## Heartbeats

With `push.enabled` and `push.heartbeat` on and `push.heartbeat_paused` off,
the daemon checks in once a minute. Each request carries a strictly increasing
`sequence`, `misses` (2 to 60, default 3) and `subscriptions`, the phones with
`system:read` now. A null threshold disarms monitoring. A stale sequence
gets 400 and changes no deadline. The daemon reserves the sequence in
`push_installation` before sending so a lost response still requires a disarm.

The relay records the deadline from receipt time in `heartbeats`. A disarm
clears it and the eligible `heartbeat_phones`, keeping the sequence until
installation removal. Every five seconds the relay checks for overdue
subscriptions and for a newer sequence after an accepted outage alert.
Each transition gets up to three provider attempts a minute apart. A
crash after provider acceptance but before recording it can repeat an alert.
Deleting a subscription drops its monitoring state too.

## Phone alerts

A phone app asks for alerts with `PUT /api/v1/auth/phone-alerts`, as its own
session. `Push::allow_phone` makes up a `ProfileKey`, subscribes it at the
relay with the phone's token, and stores the subscription in `phone_alerts`,
without the token. The answer carries the key, which the app keeps to know
which profile an alert is about. Sent back in a later request, the key makes
it only replace the phone's token: once alerts were turned off, by the user or
with the registration, that request changes nothing and says so.

A `phone_alerts` row belongs to its session and to the current
`push_installation` row, and is deleted with either. So signing out, revoking
or deleting the account, turning `push.enabled` off and recovering the secret
key each stop a phone's alerts in the transaction that does it. The relay may
keep a subscription longer: the hourly check removes those no session has, and
the rows of those the relay no longer lists.

`Push::alert_phones` looks for work every five seconds, apart from webhook
deliveries. Just before each alert, `Store::due_phone_alert` finds the phone's
next `incidents` row after its cursor, `after_incident`. It is limited to an
hour's age, to what happened since the phone was allowed, and to what the
session's grants allow then, through the same `Visibility` as the event
history. The cursor moves once the relay accepts the alert, so a failed one is
sent again, and a crash in between can send one twice. A phone whose provider
fails waits a minute without holding up the others. If the relay itself fails,
they all wait.

One lock covers every use of the registration, so none carries a secret that
is being rotated.

### Test phone alerts without Apple

```console
just test --package piqueld --test fake_docker push_relay
```

This starts real daemons and relays on loopback ports, with recorded
phones in place of Apple, and needs no Docker, account or network. It takes
about two minutes, one of them the daemon's wait before it retries the relay.
On a busy disk, have it keep its databases in memory with `TMPDIR=/dev/shm`.
It checks that:

- a real failure and its recovery each alert every profile of a phone once, by
  that profile's key;
- an account that can't read the daemon's state, a session that signed out or
  turned alerts off, and a phone without the app get nothing;
- while the relay is down, the daemon still answers, the alert arrives once the
  relay is back, and a test alert that failed meanwhile alerts nobody;
- turning `push.enabled` off leaves nothing at the relay;
- a daemon at its defaults never contacts its relay, through the same failure.

The heartbeat drill stops a daemon and advances the relay check to just
before the third miss, then to the deadline. It reopens the relay on the
same database, restarts the daemon and verifies one alert and one recovery.
It changes the threshold, pauses, resumes, disarms, checks event alerts,
removes both subscriptions and unregisters. Direct API use still works after
restart with no further relay requests. This proves simulated provider
acceptance. Locked-device receipt needs a separate run with Apple.

`src/push/tests.rs` covers the cases that need time or a broken store, such as
rotation. `apps/piqueld-relay/src/apns/` checks what Apple is sent.

## Providers

`Provider` delivers a `DeviceAlert`, the profile key and category, to one
token. The relay holds the providers' credentials; without any, its
`Unconfigured` provider answers 503 `provider_unavailable`.

`Apns` delivers through Apple's HTTP/2 API, to its production servers for
`apns` tokens and its sandbox for `apns_sandbox`. Apple gets a fixed title and
sentence for the category, for the phone to show, and the profile key and
category under `body`, which the app reads when the alert is tapped. It
authenticates with an ES256 token it signs anew every 40 minutes, and has
Apple give up on a phone that stays off for an hour.

Apple's answers 410, for an app that was removed, and `BadDeviceToken` remove
the subscription. Every other refusal is answered 503 and keeps it, so a
wrong key or topic never unsubscribes anyone.

## Run it locally

```console
cargo run --locked --package piqueld-relay -- --database /tmp/relay.db
```

It serves HTTP on `127.0.0.1:8470` for a reverse proxy that terminates
HTTPS. `nix build .#relay` packages it for a server. Point a development
instance at it with `[push] relay_url = "http://127.0.0.1:8470"` and turn
`push.enabled` on.

To deliver to iPhones, it needs the push key of the Apple developer team that
signs the app, from **Certificates, Identifiers & Profiles**, then **Keys**:

| Option | Is |
| --- | --- |
| `--apns-key` | The key's `.p8` file |
| `--apns-key-id` | The key's ID |
| `--apns-team` | The team's ID |
| `--apns-topic` | The app's bundle ID, `dev.piqueld.mobile` unless given |
