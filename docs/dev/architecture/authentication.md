# Authentication

Trace a sign-in from the address the browser opened to the identity
attached to a request. For decisions after sign-in, see
[authorization](authorization.md). For a locked-out installation, see
[recovering access](../../user/accounts/recovery.md).

## Find the sign-in flow

| Symptom | Start here |
| --- | --- |
| A passkey stopped working after an origin change | [Origin and passkeys](#origin-and-passkeys) |
| The setup link opens on the old host | [Setup steps](#setup-steps) |
| A socket request unexpectedly asks for credentials | [The host operator](#the-host-operator) |
| The terminal is waiting for approval | [CLI device login](#cli-device-login) |
| The dashboard asks for sign-in or confirmation again | [Dashboard reauthentication](#dashboard-reauthentication) |
| A client requests agent access | [OAuth](agents.md#oauth) |

## API entry points

Follow the request from `apps/piqueld/src/api/http/auth.rs` through
`apps/piqueld/src/auth` to `crates/piqueld-store/src/auth`. Check where
the ceremony starts, which browser can finish it and what commits in the
same transaction. A successful browser prompt alone doesn't establish a
session.

## Origin and passkeys

Compare the browser's actual origin with `auth.public_url`. The hostname
sets the relying-party ID. The origin also includes the scheme and port.
Keeping the hostname can preserve a passkey across a move, but the
browser must still use the configured origin. A proxy header can't
correct a mismatch. The daemon uses the low-level `webauthn-rs-core`
API directly. Review its verification behavior before changing the
exact version pin.

A successful sign-in records the passkey counter and opens the session
in one transaction. When changing registration, check two browsers
trying to redeem the same link. Only one can consume it with the
account or passkey it creates.

## First-account setup

A local client with socket access can obtain the initial setup link.
That permission is broader than [host operator](#the-host-operator)
access. The first registration grants installation-wide administration
and permanently closes setup in one transaction. An empty account table
later is a recovery case.

Before registration, a restart can reuse the secret in a valid link.
A missing file lets the daemon replace the secret. An unreadable file
stops startup so a permissions problem won't invalidate the link.

### Setup steps

`apps/piqueld/src/api/service/setup_plan.rs` derives the remaining steps
from current configuration and state. A node can connect after the page
reads the plan. Follow the step the daemon actually applied. When it
moves the dashboard, wait for `/health` at the new origin to return the
`setup_id` from the setup response. Following the rotated link earlier
could give the secret to another instance.

## The host operator

Only root or the daemon's user on its Unix socket can act as host
operator directly. Either an Authorization or a Cookie header opts
out, even if the credential is invalid. A stale token must never turn
a failed request into an administrative one. Operator-only recovery
routes return 404 in that case. Even a signed-in host operator has no
account to own an API token or approve a CLI login.

## Credentials and cookies

A bearer credential takes precedence over a cookie. Browsers share
cookies across ports, so `Auth::cookie_name` includes the explicit port.
HTTPS also uses `Secure` and the `__Host-` prefix. For origin failures,
check `BrowserPolicy` on TCP and `Auth::cross_site` on every listener,
including the socket.

Track the last passkey assertion separately from recent use. Setup,
invitation, enrollment and recovery links can start a session without
that proof. API tokens and agents can't confirm a passkey prompt.

### Issuance lineage

A session belongs to the passkey that opened it. Confirming a later
action with a different passkey updates the proof time without
reparenting the session. A CLI login belongs to its approving credential.

Logging out or expiring a credential leaves its descendants usable.
The store keeps the ancestry needed for an explicit
[cascading revocation](authorization.md#revocation-reaches-what-was-issued),
even when an intermediate session has already been pruned.

## CLI device login

Match the browser approval to the terminal's pending request. The
displayed user code identifies the request. Only the terminal has the
device code needed to collect the credential. Behind a proxy, several
terminals can appear to have the same peer address.

When testing delayed polling, check proof freshness at approval and
ensure polling can't recreate a revoked session.

### The CLI's credentials file

Start in `apps/piquelctl/src/auth.rs` for [saved logins](../../user/accounts/cli-and-tokens.md#saved-logins).
The resolved URL or socket path selects the entry. Two profiles can
therefore share a login. Writers lock a sibling file across the whole
read, edit and rename. Locking the replaced file would let a second
writer lock a different inode.

## Dashboard reauthentication

A 401 can bring up sign-in over a mounted form. The same identity can
resume editing. A different identity must get a fresh application with
none of the previous user's drafts or secrets. Failed mutations aren't
replayed.

A 403 with `reauthentication_required` and `step_up` means the daemon
refused the action before changing anything. Follow `confirmed` in
`apps/piqueld-ui/src/browser/auth.rs`. It can retry once after confirmation
in the same session. A consumed registration challenge needs a new ceremony.

## Logging

Use the [audit trail](observability.md#audit-trail) to correlate a refusal
with a request. Keep credentials, cookies and one-time links out of
diagnostics and test reports. For a plain 401 during sign-in, look for
`passkey verification failed` in the daemon's warnings. The response
deliberately omits the verification details.

## Rate limits

When a login works in isolation but fails under load, check the TCP
peer the daemon sees. Several clients behind the same proxy can share
a limit. Socket clients share a bucket too. A 429 without
`Retry-After` can mean the pending ceremonies filled up. Start at `apps/piqueld/src/auth/throttle`.

## Tests

From the checkout root, run `just test --package piqueld --test api_contract authentication`.
Use the `setup` filter for onboarding and `transport` for origin checks.
Exercise browser-specific changes with the [browser tests](dashboard.md#browser-tests).
Include a second tab or identity when testing session changes.
