# Push relay

The push relay, `piqueld-relay` (`apps/piqueld-relay`), lets installations
alert their users' phones without holding push provider credentials, and
without the relay ever reaching a daemon. The user guide's
[push relay page](../../user/operations/push-relay.md) covers consent, what
the relay keeps and how to turn it off; this page is the contract.

## Contract

`piqueld_core::push` holds the wire types both sides share, and
`piqueld_core::push::paths` the endpoints. Every value is a closed enum or
an opaque token, so no request can carry a daemon URL, credential, manifest,
branch name, log line or secret: an alert is only an `AlertCategory`, and
the relay refuses unknown fields.

| Endpoint | Caller | Does |
| --- | --- | --- |
| `POST /v1/installations` | anyone, no body | Enrolls an installation, answering its `Credential` once |
| `POST /v1/installation/secret` | installation | Replaces its secret, answering the new one |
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

The relay admits 60 requests a minute per installation and 30 enrollments a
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
- The relay stores no alerts or delivery records. Request counts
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

## Providers

`Provider` delivers a `DeviceAlert`, the profile key and category, to one
token. The relay holds the providers' credentials; until it has one, its
`Unconfigured` provider answers 503 `provider_unavailable`.

## Run it locally

```console
cargo run --locked --package piqueld-relay -- --database /tmp/relay.db
```

It serves HTTP on `127.0.0.1:8470` for a reverse proxy that terminates
HTTPS. Point a development instance at it with
`[push] relay_url = "http://127.0.0.1:8470"` and turn `push.enabled` on.
