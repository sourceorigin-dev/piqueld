# Authentication

Trace a sign-in from the address the browser opened to the identity
attached to a request. For decisions after sign-in, see
[authorization](authorization.md). For a locked-out installation, see
[recovering access](../../user/accounts/recovery.md).

## Find the sign-in flow

| Symptom | Start here |
| --- | --- |
| A passkey stopped working after a move | [Origin and passkeys](#origin-and-passkeys) |
| The setup link opens on the old host | [Setup steps](#setup-steps) |
| A socket request unexpectedly asks for credentials | [The host operator](#the-host-operator) |
| The terminal is waiting for approval | [CLI device login](#cli-device-login) |
| A form asks for a passkey again | [Dashboard reauthentication](#dashboard-reauthentication) |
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
correct a mismatch.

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
moves the dashboard, wait for the intended instance at the new origin
before following the rotated setup link.

## The host operator

Only root or the daemon's user on its Unix socket can act as host
operator directly. Either an Authorization or a Cookie header opts
out, even if the credential is invalid. A stale token must never turn
a failed request into an administrative one.

## Credentials and cookies

Track the time of the last passkey proof separately from credential
expiry and recent use. Registering a passkey through an invitation can
open a session without supplying the fresh assertion a sensitive
operation requires.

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
diagnostics and test reports.

## Rate limits

When a login works in isolation but fails under load, check the TCP
peer the daemon sees. Several clients behind the same proxy can share
a limit. Start at `apps/piqueld/src/auth/throttle`.

## Tests

From the checkout root, run `just test --package piqueld --test api_contract authentication`.
Exercise browser-specific changes with the [browser tests](dashboard.md#browser-tests).
Include a second tab or identity when testing session changes.
