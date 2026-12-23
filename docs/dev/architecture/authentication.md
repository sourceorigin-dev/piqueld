# Authentication

This page describes how piqueld signs callers in. The user guide covers
[managing accounts](../../user/accounts/accounts.md),
[signing in from the CLI](../../user/accounts/cli-and-tokens.md), and
[recovering access](../../user/accounts/recovery.md); what callers may do
once signed in is described in [authorization](authorization.md).

The generated [OpenAPI contract](../../openapi-v1.json) documents
`/api/v1/auth`: status, current account and its grants, registration and login
ceremonies, logout, the account directory, management commands, passkey
reauthentication (`/auth/reauthenticate/start` and `/finish`), device
start/poll/cancel/inspect/approve/deny/confirm operations, the first-account
`GET /auth/setup-link` (Unix socket only), and the host operator's links:
`POST /auth/recovery` and `POST /auth/sign-in-link` (Unix socket only), and
`POST /auth/login/operator`, which redeems a sign-in link. `GET /auth/me`
reports either a `user` or, for the host operator, an `operator` with its Unix
user ID. `POST /auth/manage` accepts a tagged `action`; actions on other
accounts follow the
[account management](../../user/accounts/permissions.md#who-may-manage-accounts)
rules. Management responses never return existing credential secrets. The device
protocol uses the device-code interaction pattern; the JSON endpoints are
piqueld API contracts, not a general-purpose OAuth authorization server.

Authentication rejections use the same request tracing and paired `x-request-id`
header/error-body ID as other API responses. Authentication storage failures
return `503 storage_unavailable` with a log-correlated `details.diagnostic_id`;
they do not attempt to persist a diagnostic in the failing database. See
[observability](observability.md#history-and-diagnostics).

Authentication metadata shares the existing SQLite database. The reconciler's
periodic full scan deletes expired sessions, tokens, invitations and links
(`Store::prune_auth`), so it does not grow with every sign-in. WebAuthn challenges
and device requests are short-lived, bounded, server-side state; a daemon restart
cancels pending ceremonies without invalidating durable credentials. All
registration/login challenges are browser-bound and single-use. Registration
requires resident credentials and verified users; assertions are checked against
the exact configured origin, RP ID, credential, and immutable user handle.
piqueld verifies passkeys with the low-level `webauthn-rs-core` directly,
without the checks `webauthn-rs` adds on top, so the workspace pins its exact
version: a change to how passkeys are verified arrives only through a
deliberate, reviewed bump. It requires OpenSSL and pkg-config for native
builds; the Nix packages and development shell provide them.

## Origin and passkeys

`auth.public_url` is the single browser origin: WebAuthn, the links piqueld
prints, and the Origin checks below all use it. `AuthConfig::validate_origin`
accepts a bare origin with a DNS hostname, over HTTPS or as
`http://localhost` or a subdomain of it, such as `http://dev.localhost`, which
browsers resolve to loopback and treat as a secure context. IP addresses,
paths, queries and fragments are refused.
No forwarded-header trust configuration exists: behind a reverse proxy, the
configured origin is what WebAuthn and CSRF checks compare against; restrict
access to the proxy's unencrypted upstream. Tailscale
transport encryption alone doesn't make an HTTP origin a secure browser
context, so remote browsers need an HTTPS hostname.

The relying-party ID is the origin's hostname, and origin matching is exact:
no subdomains or other ports. Existing passkeys don't work under an unrelated
hostname, and there is no automated hostname migration. With the
[tailnet node](../../user/reference/configuration.md#tailnet-node), its state
lives in the data directory, so moving or reinstalling the daemon with that
directory keeps the hostname, and with it the passkeys.

- Registration requires a resident (discoverable) key and user verification,
  and requests no attestation or authenticator attachment, so synced passkeys
  and security keys both work. Login lists no allowed credentials, so the
  authenticator offers any passkey for the relying party, and requires user
  verification.
- A ceremony, and the `piqueld_ceremony` cookie binding its finish request to
  the browser that started it, stays redeemable for 5 minutes
  (`CEREMONY_LIFETIME`).
- The user handle is the account's immutable ID (a UUID v7). Login looks the
  passkey up by credential ID and user handle, then verifies the assertion and
  updates its signature counter under the store's writer lock, in the
  transaction that opens the session. `webauthn-rs-core` refuses signature
  counter regressions, which can indicate a cloned authenticator.
- Redeeming a setup, invitation, enrollment or recovery secret consumes it in
  the same transaction that stores the passkey (and creates the account), and
  issues a browser session. A store refusal, such as a concurrent redemption,
  answers 400 `authentication_invalid`. Username uniqueness
  (`COLLATE NOCASE`) is checked when registration starts, before the browser
  creates the passkey, and enforced again there; a conflict answers 409
  `account_conflict` and leaves the invitation usable.
- Ceremony failures that say nothing about the caller's credentials answer
  400 `authentication_invalid`: a challenge that expired, was already used,
  or was started in another browser, a missing ceremony cookie, and a setup,
  invitation or enrollment link that can no longer be redeemed. 401 means the
  passkey or the signed-in session was refused. Host operator sign-in links,
  which sign in without a passkey, answer 401 when unusable.
- A scoped credential can't add a passkey, so `register/start` refuses it
  with 403, as the finish request would.
- An invitation or enrollment link is checked again at redemption against its
  issuer's current grants (see
  [authorization](authorization.md#links-act-with-their-issuers-authority)).
  Opening a link only reads its URL fragment: `Invite::take` in the dashboard
  removes it with `history.replaceState`, and nothing is consumed until the
  finish request.
- Usernames are 1–64 ASCII letters, digits, `.`, `-` or `_`; display names
  and passkey and token names are limited to 200 bytes.

## First-account setup

While no account exists, startup writes the setup link to
`<data_dir>/setup-link`, through a temporary file persisted with mode 0600,
and logs "first-account setup is open; run `piquelctl setup` to get its
link". `GET /auth/setup-link` serves it over the Unix socket to any client
that can connect, socket group members included; TCP listeners answer 404.
After setup it answers 409 `setup_completed`.

A restart before registration preserves the secret of a still-valid link and
rewrites the link for the current `auth.public_url`. If the file is missing at
startup, a new secret replaces the old one. A file that exists but can't be
read stops startup instead, so the link it holds keeps working. The store
accepts a new secret only once its link is written. The first registration creates
the account with `admin` on every application, its passkey, its browser
session, and the permanent closure of setup in one transaction; the file is
removed on the next startup. Setup never reopens, even if the user table is
emptied by hand.

Before setup, only the host operator can use the API beyond its public
endpoints.

### Setup steps

`POST /setup/plan` lists the steps that remain to reach a dashboard address,
a `SetupGoal`: localhost, piqueld's tailnet node, or a custom domain on the
private gateway. `apps/piqueld/src/api/service/setup_plan.rs` derives every
step from the effective state on each request, so nothing stores progress:
a step the configuration file satisfies is `ready`, and one it blocks is
`blocked` with the setting to change as its `CheckAction`. Without a goal,
the plan infers one from where the dashboard is.

`POST /setup/advance` takes the plan's next step when it is `automatic`:
the first blocked step only a person or the configuration file can take,
else the first blocked one, else the first not ready. It takes the step
through the operation onboarding uses for it: connecting the node, turning
private routes on, or `apply_setup_address`, which restarts piqueld. It
never turns public traffic on. A new step adds a `SetupStepId`, its
derivation in `setup_plan`, and, if setup can take it, an arm in
`advance_setup`. `piquelctl setup` and its `status` and `resume` commands
drive these endpoints, and so does the dashboard's onboarding
(`apps/piqueld-ui/src/browser/onboarding`): it shows the plan toward the
goal the owner picks, keeps that goal in `sessionStorage` until the address
moves, and takes the `address` step through `POST /setup/address`, whose
result carries the rotated setup link to redirect to. It adds `?moved` to
that link, so onboarding at the new origin follows the inferred plan instead
of asking for an address again. An address the configuration file sets
always wins over a remembered goal.

## The host operator

A request over the API's Unix socket is from the
[host operator](../../user/accounts/recovery.md#the-host-operator) when
`SO_PEERCRED` (`peer_cred()`) reports root or the daemon's effective user ID,
and the request carries neither an `Authorization` nor a `Cookie` header, even
an unusable one. Nothing else the client sends can claim it. Socket group
members, TCP, the tailnet node and the dashboard gateway socket never qualify.
A stale saved token sent by root therefore answers 401 rather than falling
back to the host operator.

- `POST /auth/sign-in-link` requires that host operator: with any credential
  it answers 404 `endpoint_not_found`, like every caller that isn't the host
  operator. A link lasts 10 minutes (`OPERATOR_LINK_LIFETIME`); issuing one
  doesn't invalidate older ones, and unredeemed links are neither listed nor
  revocable. Redemption replaces the link's hash with the new session's, and
  the session lasts 12 hours (`OPERATOR_SESSION_LIFETIME`) with no idle
  timeout. Issuing logs a warning ("issued a host operator sign-in link") and
  raises `operator_sign_in_issued`; redemption logs "host operator signed in
  to the dashboard" at `info`.
- `POST /auth/recovery` requires the same host operator: with any
  credential, even an unusable one, it answers 404 `endpoint_not_found`.
  `piquelctl` sends none for `setup`, `recover-admin` and
  `sign-in-link`, so a stale saved login can't lock root out of recovery. It
  answers 409 `setup_pending` before the first
  account exists. The recovery link is a single row, replaced by every new
  one, valid for a day, and uses the `#invite=` fragment, so the dashboard
  shows the registration page. Issuing logs a warning and raises
  `admin_recovery_issued`; redemption raises `admin_granted`, with no actor,
  and logs the registration at `info`. The link is printed once and never
  logged.
- Only hashes of link and session secrets are stored.
- Actions that create something owned by or issued from an account
  (invitations, enrollment links, tokens, CLI login approvals) answer 400
  `authentication_invalid`: "the host operator is not an account; sign in with
  an account to do this".

## Credentials and cookies

Every credential secret is `pqd_` followed by 43 characters of unpadded
URL-safe base64 from 32 random bytes; a bare 43-character secret without the
prefix is also accepted. Anything else is refused without a database
lookup. Only SHA-256 hashes are stored. A credential's last-used time is
refreshed at most once a minute (`TOUCH_INTERVAL`), which keeps ordinary
requests read-only; a browser session also ends after a day unused. No
credential is renewed: expiry is fixed when it is issued. Logging out revokes
the credential of the current request, never what it issued (see
[issuance lineage](#issuance-lineage)); the host operator on the Unix socket
has none.

A credential also stores `authenticated_at`, when a passkey last proved its
holder present (`Proof` in `piqueld-store`). Only a passkey sign-in sets it,
to the time the assertion arrived. Neither use nor creation counts: a
session opened by redeeming a setup, invitation, enrollment or recovery link
has none until its passkey signs in, and API tokens and agents never have
one (`CredentialKind::confirms_with_passkey`).
`Proof::require_fresh` accepts a proof at most two minutes old
(`Reauthenticate::WINDOW_SECS`) and refuses a missing or future one with 403
`reauthentication_required`. Its `step_up` detail is false for API tokens
and agents, which no passkey can confirm. `Authority::require_fresh` checks it inside a
write's transaction; `Actor::require_fresh` exempts the host operator, and
`Identity::require_fresh` refuses early. Adding a passkey to one's own
account checks it at registration start, before any passkey is created, and
again when storing it; secret key recovery checks it with `system:operate`.
Creating tokens, agents, invitations and enrollment links checks it, and so does
granting `admin`, `accounts:manage`, `system:operate` or `settings:manage` (see
[authorization](authorization.md#limited-credentials)).

A browser session confirms through `POST /auth/reauthenticate/start` and
`/finish`: a passkey ceremony bound to the ceremony cookie and to the session
that started it, offering only its account's passkeys.
`Store::confirm_with_passkey` verifies the assertion under the writer lock, as
sign-in does, and sets `authenticated_at` on that session alone. It issues no
session and changes neither expiry nor grants. CLI logins and the host
operator can't use it, and API tokens and agents are refused.

Browser sessions use HTTP-only, `SameSite=Strict` cookies. For HTTPS origins
they are also `Secure` and use the `__Host-` prefix, so applications on sibling
subdomains cannot set or shadow them. Browsers share cookies between the ports
of a host, so an origin with an explicit port adds it to the cookie names
(`__Host-piqueld_session_8443`, `piqueld_session_7845`), keeping daemons
served on different ports signed in separately. A bearer credential takes
precedence over the cookie.

`cross_site` in `api/http/auth.rs` refuses, with 403 `origin_mismatch`, on
every listener including the Unix socket:

- a mutation or WebSocket upgrade with any Origin other than the configured
  one;
- a cookie-authenticated mutation without an Origin;
- a registration or login request without the configured Origin, unless it
  sends none and carries a bearer credential that authenticates. These routes
  declare `SignInRule::Ceremony`, recorded as `x-piqueld-ceremony`.

On TCP, including the tailnet node and the dashboard gateway, the browser
policy in `api/http/browser.rs` runs first. It refuses, with 403
`browser_access_denied`, requests with an untrusted Host, and unsafe-method
requests whose `Sec-Fetch-Site` is anything but `same-origin` or `none`,
`same-site` included. All API listeners require authentication regardless
of socket group membership or Tailscale connectivity; only the host operator
on the Unix socket needs none. Public endpoints are the status, setup-link,
recovery, sign-in-link, ceremony, operator login, and device start and poll
routes, plus TCP `/health`, the dashboard's static assets, and the separate
webhook socket. The daemon serves no metrics; it pushes them instead, see
[telemetry export](../../user/operations/telemetry.md).

## Issuance lineage

The store records what issued each credential, invitation and passkey in
`auth_lineage` (`crates/piqueld-store/src/auth/lineage/mod.rs`), in the
transaction that stores it:

| Created | Issued by |
| --- | --- |
| API token or agent | the credential that created it |
| CLI login | the credential that approved it |
| Invitation or enrollment link | the credential that created it |
| Passkey added while signed in | the credential that added it |
| Passkey registered through a link | the invitation or enrollment link |
| Passkey from the setup secret or an admin recovery link | nothing: a root |
| Browser session | the passkey it signed in with, or registered |

Host operator links and sessions are not in the tree. A credential, invitation
or passkey stored without a lineage node has no issuer.

A step-up only renews a credential's proof time; it never changes its issuer.
A session opened with passkey A and confirmed with passkey B stays A's
descendant, as a CLI login confirmed from another browser session stays its
approver's, so removing B with cascade doesn't reach what that session issued.

A node outlives its row while anything live descends from it. A session that
logged out, expired or was pruned, and a redeemed invitation, still connect
what they issued to their own issuer. `prune_auth` forgets the nodes nothing
live descends from. Authentication never reads the tree, so a credential stays
valid when its issuer ends.

Explicit revocation cascades by default: `Store::revoke_on` collects the
named rows and every node below them with one recursive query, then deletes
their live credentials, invitations and passkeys in the same transaction.
`Cascade::No` deletes only the named rows. Revoking a credential names it;
revoking all of an account's names every credential node it owns and every
credential it still stores; removing a passkey names the passkey; deleting an
account names every node it owns, its stored credentials and passkeys, and
the invitations it issued or that target it,
collected before the foreign keys delete them. Credential and passkey nodes
record their owning account (`user_id`) at issuance, so the account's
credentials that logged out or were pruned still lead to what they issued,
and the result doesn't depend on when pruning last ran.
Revoking a pending invitation deletes only it, since nothing descends from a
link until it is redeemed, and a redeemed link can't be named. Logout, expiry
and pruning never cascade. Removing a passkey this way runs the
[lockout check](authorization.md#lockout-protection), so a cascade that would
leave no administrator rolls back whole. Accounts are never deleted by a
cascade.

## Device login

`piquelctl` and the mobile app sign in through the same device login. The
start body's `client`, `cli` when absent, names the client: a `DeviceClient`
in `piqueld-core`. A daemon older than this field ignores it, and its start
response has no `client`, so a mobile client can tell it would be approved as
`piquelctl`.

`device_start` creates a pending request for 10 minutes, keyed by the hash of
a secret 43-character device code that only the client knows; the 8-character
user code (`XXXX-XXXX`, without `I`, `O`, `0` or `1`) alone cannot retrieve
the credential. The request records the peer address, which the dashboard
shows as "network address …", or "the daemon's local Unix socket". Behind an
external reverse proxy, every request shows the proxy's address, so the
comparison cannot tell callers apart.

- The start body is limited to 16 KiB (`DEVICE_START_LIMIT_BYTES`) because
  pending logins live in memory; larger bodies answer 413
  `request_body_too_large`. The other sign-in endpoints accept 64 KiB.
- The CLI polls every 5 seconds; faster polls get `slow_down`, and each one
  adds 5 seconds. It stops after `min(expires_in, 15 minutes)`.
- Approval needs an account, through a credential with its full access, that
  holds any requested grants; both are checked again when the poll issues
  the 30-day session, of kind `cli` and named after the client by
  `DeviceClient::session_name`: `piquelctl` or `piqueld-mobile`. A mobile
  session follows every rule of a CLI login, its proof, grants, expiry and
  revocation included; only its name, which the session list shows, tells
  them apart. If the approver's session ends
  before the next poll, no credential is issued. Approval doesn't create an
  account.
- Approval also needs a recent passkey sign-in, one that stays recent for
  30 seconds more (`APPROVAL_MARGIN_SECS`), so the dashboard asks to confirm
  rather than the poll failing moments later. It records the approver's
  `authenticated_at`. The poll checks that recorded time, not the approver's
  current one, so confirming again later for something else doesn't extend
  an approval. The issued session inherits it. An approval whose proof is
  too old by the time the poll issues it is refused with 403 and dropped; the
  CLI signs in again.
- A CLI login refused with `reauthentication_required` confirms itself
  through the same machinery. `POST /auth/device/confirm`, authenticated as
  that CLI login, starts a request whose `Confirmation` names the login, its
  account and a typed `SensitiveAction`. API tokens are refused, and browser
  sessions use `/auth/reauthenticate`. Inspection and approval treat the
  request as unknown to any other account, and the page shows the login and
  action instead of access. Approval records the approver's proof as for a
  login. The poll marks the request as issuing, as for a login, and calls
  `Store::confirm_login`, which, if that proof is still recent, sets the CLI
  row's `authenticated_at` to it, only while the row is live and unless the
  row holds a later one already, from a confirmation that finished first. It
  answers
  `complete` without a token and removes the request; so does a refusal or
  a login that ended, while any other failure leaves it to the next poll.
  The start response echoes the login and action in `confirms`, which
  `piquelctl` prints so the approver can match them. `piquelctl`'s
  `auth::confirmed` wraps each sensitive request: on that 403 with
  `step_up`, it waits for approval as `login` does, outside `--timeout`,
  then retries once. `--noninteractive` returns the refusal instead.
- One poll at a time issues the session, without holding the pending logins
  while it writes; a concurrent poll gets `authorization_pending`. The first
  poll after approval prepares the session's secret and ID and stores them.
  If that poll fails or is cancelled, the next one answers the same session
  when it is stored and live. Otherwise it can't tell a session never stored
  from one revoked since, so it refuses the login with 401 rather than
  resurrect a revoked credential.
- `POST /auth/device/deny`, by any credential with its account's full
  access, or the host operator, records a `Decision::Denied` on a request it
  can see. It needs no recent passkey, since it grants nothing. The next poll
  answers `denied` and removes the request, so later polls get 401.
  A decided request can't be approved or denied again. `piquelctl` from
  before denial stops with "unexpected device login response", as for any
  status it doesn't know; current versions print "login denied in the
  browser".
- `POST /auth/device/cancel` is public: the device code proves the caller
  started the request, which it removes. Approval then finds nothing, and an
  approval no poll has collected issues nothing. Once a poll has started to
  issue the session, or to confirm the login, cancelling fails with 400.
  `piquelctl` cancels on Ctrl-C, for up to 5 seconds or until a second one.
- After approving or denying a `mobile` request, the dashboard opens the
  fixed `DeviceClient::MOBILE_RETURN_URI`, `piqueld-mobile://auth/return`,
  and shows it as a **Return to the app** link in case the browser didn't
  follow it. It is only a wakeup: it carries no token, device code, user code
  or outcome, and no request can name another address, so a page that opens
  it learns nothing and can redirect nowhere else. The app then polls the
  daemon it started with, with its device code, as `piquelctl` does.
- The passkey ceremony stays in the browser, on the dashboard's origin.
  Passkeys are bound to the relying party ID of `auth.public_url`, and only
  that origin may use them. A native app may use them only for domains its
  build lists as associated domains, which can't name every self-hosted
  daemon. The browser also keeps the approver's session, so the app never
  holds it.
- Starts, confirmations, decisions and cancellations are audited with the
  client in their action, such as `POST /api/v1/auth/device/start mobile`
  or `POST /api/v1/auth/device/approve approve mobile "ABCD-EF23"`. The poll
  that issues the session records it with its name, such as
  `cli "<id>" "piqueld-mobile"`.
- `piquelctl` checks that the daemon honoured requested limits: it compares
  the grants the start response echoes with the ones it asked for, and stops
  with "the daemon ignored the requested access; it predates limited logins"
  before showing the code. `token create` first decodes `GET /auth/me`, whose
  `scoped` field older daemons lack, and stops with "the daemon predates
  limited tokens, so none was created".

## The CLI's credentials file

`piquelctl` keeps logins in `credentials.json` (see
[saved logins](../../user/accounts/cli-and-tokens.md#saved-logins)), as
`{"endpoints":{KEY:{"selected":ID,"accounts":{ID:{"username":…,"token":…}}}}}`.
The key is the resolved URL without a trailing `/`, or `unix:<socket path>`,
compared as a string. Each update (login, logout) holds an exclusive lock on
the sibling `credentials.json.lock` across its read, change and write, which
serializes concurrent CLI processes, so don't delete it while one runs. Reads
take no lock, since writes go to a temporary file (mode 0600) that is synced
and renamed over the target. Reads refuse a file with any group or other
permission bit. Logging in again as the same account replaces the saved token
without revoking the old one. After `logout` removes the selected login, the
first remaining account, in ID order, becomes the default.

The client refuses remote HTTP authentication unless opted in with
`--allow-insecure-http` or, for library callers,
`Client::with_insecure_http()`: an `http` URL whose host isn't `localhost` or
a subdomain of it, `127.0.0.0/8` or `::1`, for a request that carries a bearer
token or targets `/api/v1/auth/…`. `Client::tcp` resolves `localhost` and its
subdomains to `::1` and `127.0.0.1` itself, whatever the system resolver says,
so those names always stay on the machine. The Unix socket uses an internal
`http://localhost` base URL and needs no opt-in. `setup`, `sign-in-link`
and `recover-admin` refuse any URL endpoint, including one from `PIQUELD_URL`
or a profile.

## Logging

Successful registrations ("registered passkey"), passkey logins ("signed in
with passkey"), device approvals, denials and cancellations ("approved device login",
"denied device login", "cancelled device login", with the client and the
requesting peer address or `unix-socket`), and account-management actions
("account management action applied") are logged at `info` level with the
acting account. Rejected WebAuthn verifications, including signature-counter
regressions, are logged as warnings ("passkey verification failed") and
answer a plain 401; an unknown passkey or a mismatched user handle is refused
without a warning.

## Dashboard reauthentication

The browser client raises an event on any 401 outside the login and
registration ceremonies. `Gate` then shows "Your session has expired" over the
mounted dashboard, so unsaved editor changes stay; the host operator is told
to open a new sign-in link in another tab, then **Continue**. Signing in again
as the same identity resumes in place; another identity remounts the app,
dropping the previous one's data, drafts and one-time secrets. Failed
mutations are never replayed. Signing out treats a 401 as success, so it works
when the server has already invalidated the session.

A 403 `reauthentication_required` with `step_up` set is different: the daemon
refuses it before changing anything. `confirmed` in `browser/auth.rs` wraps
account management, device approval and own-passkey registration. It asks
`StepUp`, which `Gate` provides, to show **Confirm with your passkey**: a
native modal dialog above the form, which keeps its input. Once the session is
confirmed it retries the refused request once. Actions refused together share
the one prompt, and **Cancel** fails them all. A confirmation belongs to the
session that asked for it: when that session expires or another identity
signs in, `Gate` cancels every pending one, and `confirmed` never retries once
the signed-in identity has changed. Registration wraps its whole
start, ceremony and finish: a stale session is refused at the start, before
any passkey is created. If the confirmation lapses while the authenticator is
busy, the refused finish has consumed its challenge, so the retry runs a new
start, ceremony and finish, never resending the consumed response.

## Rate limits

Public registration, login, and device-start requests, passkey confirmation
starts, device confirmations (`/auth/device/confirm`), and redemptions of host
operator sign-in links, are limited to 30 starts per TCP peer per minute, across
all listeners. An unknown, used or expired sign-in link is turned away by a
read, without waiting for the store's writer. Requests refused for their Host,
Fetch Metadata, or Origin do not count. IPv6 peers are grouped by /64 prefix,
IPv4-mapped addresses count as IPv4, and Unix socket callers share one peer
bucket. Excess requests receive HTTP 429 `authentication_busy` and
`Retry-After: 60`; ongoing ceremonies and authenticated API work are unaffected.
Each limited route declares it where it is registered (`SignInRule::Throttled`
in `api/http/auth.rs`), which the OpenAPI document records as
`x-piqueld-throttled`. There is no daemon-wide limit, so one caller cannot block
sign-in for everyone else. Client-supplied forwarded IP headers are deliberately
ignored: callers behind the same external reverse proxy share its allowance. The
daemon's own tailnet node and
[dashboard hostname](../../user/networking/private-routes.md#serve-the-dashboard-on-your-own-domain)
gateway pass each client's tailnet address. Limits reset on daemon restart,
along with pending ceremonies and device requests.

Never expose piqueld to the internet, including through a reverse proxy. These
limits protect a trusted network from accidents, not a public endpoint from
abuse. Pending ceremonies and device requests have fixed in-memory capacities,
1024 each (`MAX_PENDING`); when one is full, starts answer the same 429,
without `Retry-After`.

## Tests

Browser authentication and CLI device-login coverage lives in the
[Playwright browser suite](https://github.com/sourceorigin-dev/piqueld/blob/main/tests/playwright/README.md), including session revocation and
preservation of unsaved editor drafts during reauthentication.
