# Signing in from the CLI and automation

Choose who will run the command before signing in.

| Who runs it | What to use | When you're done |
| --- | --- | --- |
| You, from your machine | [Sign in with your browser](#sign-piquelctl-in) | [Sign out of that account](#saved-logins) |
| A script or CI job | [Create a token](#create-an-api-token) limited to its applications | [Revoke the token](#revoke-a-token) |
| An AI assistant | [Create an agent](agents.md) with its own expiry | Review its activity and revoke its access on **Agents** |

If you only use the dashboard, you can skip CLI sign-in. You can also
create and revoke a script's token there.

## Before you start

- You have [an account](../getting-started/first-account.md) with a passkey.
- The commands on this page run on your machine. They reach the daemon at the
  dashboard's address, which you give `piquelctl` once per shell:

  ```console
  export PIQUELD_URL=https://piqueld.<tailnet>.ts.net
  ```

  To keep the address for good, save it as a
  [connection profile](../reference/cli.md#connection-profiles).

## Sign piquelctl in

```console
$ piquelctl login
Open https://piqueld.<tailnet>.ts.net/dashboard/auth#device=KQ7M-3XHT
Check the page shows code: KQ7M-3XHT
The daemon sees this login coming from: 100.101.102.103
Waiting for passkey login…
alice (01a16b4b-ef93-7971-b6f6-e8359d3c4d52)
```

Open the link, sign in with your passkey, and approve the login. If you
signed in more than 2 minutes ago, the dashboard asks you to
[confirm with your passkey](accounts.md#confirm-with-your-passkey) first. The
new login counts as signed in when your passkey last confirmed you in that
browser. The link
already carries the code, so you never have to type or copy the code:
[creating your account](../getting-started/first-account.md#sign-piquelctl-in)
walks through it. `piquelctl` then prints the account it signed in as. This
works over SSH too, since the browser can run on another machine than the
terminal.

Anyone who can reach the daemon can start a login, and approving it gives
their terminal your account's access. Only approve a code from a terminal you
started yourself, whose address matches **Requested from**. **Client** is what
the request says it is, so `piquelctl` there proves nothing by itself, but
anything else isn't your terminal. Behind your own reverse proxy, every login
shows the proxy's address: check that the code is the one your terminal
printed. Approving a login never creates an account: new
people need an [invitation](accounts.md#invite-someone) first.

If you didn't start the login, or the page doesn't match your terminal,
select **Deny**. `piquelctl` then stops with "login denied in the browser".
Pressing Ctrl-C in the terminal cancels the login instead: the page can no
longer approve it. If `piquelctl` says the daemon didn't confirm the
cancellation, the page may still approve the login until its code expires:
select **Deny** there. If you had already approved it, it may have been issued:
revoke it under [**Sessions and API tokens**](accounts.md#revoke-sessions-and-tokens).

On the daemon's host, root and the daemon's user need no login: they act as
the [host operator](recovery.md#the-host-operator).

Check who you're signed in as:

```console
$ piquelctl whoami
alice (01a16b4b-ef93-7971-b6f6-e8359d3c4d52)
  admin on every application
```

The login lasts 30 days. Then run `piquelctl login` again.

### Confirm a sensitive action

Creating tokens, [agents](agents.md) and links, widening an agent's access,
giving `admin`, `accounts:manage`, `system:operate` or `settings:manage`, and
recovering the secret key need a
[passkey sign-in within the last 2 minutes](accounts.md#confirm-with-your-passkey).
A login counts as signed in when your passkey last confirmed you in the
browser that approved it. Later, `piquelctl` asks you to confirm the same
login in a browser, then carries on:

```console
$ piquelctl token create ci --preset deploy
Open https://piqueld.<tailnet>.ts.net/dashboard/auth#device=HT4M-QX7K
Check the page shows code: HT4M-QX7K
The daemon sees this confirmation coming from: 100.101.102.103
The page names this login: 01a16b52-5f0e-7c3d-9b21-6c2f4e8a7d10
Waiting for you to confirm this login with your passkey, to create an API token…
```

Open the link. The page shows **Login to confirm**, which matches the login
`piquelctl` printed, and what `piquelctl` is **About to** do. Select
**Confirm CLI login**, and use your passkey if the dashboard asks. The login
then counts as signed in when your passkey last confirmed you in that
browser. `piquelctl` keeps its login and sends the request again, once.
Nothing changed before you confirmed, so pressing Ctrl-C leaves everything as
it was.

With `--noninteractive`, `piquelctl` doesn't wait: the command fails with
`reauthentication_required`. A token in `PIQUELD_TOKEN` can never confirm, so
these commands fail with it whatever its access.

### Ask for less access

A login can do less than your account, which suits a shared or less trusted
machine:

```console
piquelctl login --preset read-only
```

`--preset`, `--permission` and `--app` choose the access, as in
[give an account access](permissions.md#give-an-account-access). Here, `--app`
only takes application IDs, such as `app-01a16b4c59db7202b51fefb283dee86b`,
which `piquelctl app list` prints: names can't be looked up before you're
signed in.

The approval page shows the access asked for under **Access**, and you can
only approve access you hold. `whoami` then shows `limited credential` next to
your account. Like a token, a limited login
[can't create credentials](#what-tokens-cant-do).

### Approve the mobile app

The piqueld mobile app for iPhone isn't released yet, but development builds
sign in. The iPhone must reach the dashboard's HTTPS address, for example
through Tailscale. The dashboard doesn't need to be public.

1. In the app, tap **Sign in**, or **Add profile** if you already have one.
   Enter the address you open the dashboard at, such as `https://piqueld.example.ts.net:8443`, and
   tap **Sign in**. The dashboard opens over the app.
2. Sign in with your passkey.
3. Select **Approve mobile app**, and use your passkey again if the dashboard
   asks. To refuse it, select **Deny**.
4. The page opens the app again. If it doesn't, select **Return to the app**,
   or switch to the app yourself. The app then opens **Home**. If you see
   **No applications to show**, you're signed in but need
   [`apps:read` permission](permissions.md) to see applications.

Only approve a request you started in the app yourself. Anyone can send you
a link to an approval page, and approving it signs in their app, not yours.
The app collects its login from the daemon. The return link only brings the app back to the
foreground. You use your passkey on the dashboard in the browser.

If the address check fails, use the dashboard's exact HTTPS hostname and
port. The app won't follow API redirects. If Tailscale disconnects while
you wait, reconnect it. The app keeps checking for 10 minutes. To stop,
close the dashboard. Tap **Sign in** to start again.

The app's login shows as a **Cli** login named `piqueld-mobile` under
[**Sessions and API tokens**](accounts.md#revoke-sessions-and-tokens) and in
`piquelctl token list`. It lasts 30 days, and you revoke it like any other.

### Check an installation on iPhone

The app opens on **Home**, which reads the whole installation:

1. Read the card at the top. It says how many applications need attention and
   how many replicas are healthy. Each row is an application and each mark one
   of its environments. Tap a row to open the application.
2. Read **Needs attention** for each problem, its reason and when piqueld saw
   it. Tap one to [inspect the failed deployment](../operations/history.md#inspect-a-deployment-on-iphone)
   or its environment.
3. Tap a deployment under **In progress** to follow its steps.
4. Check **Daemon**. **Ready to deploy** means the database, Docker and Swarm
   answer and the daemon reports no pending or failing ingress checks.
   Tap **Daemon** to see each check. With `system:read`, you can also open
   **Health** on the **Server** tab.

**Pending** appears while the gateway or private node starts, piqueld applies
a tunnel change, or the node waits for approval. If a check fails or ingress
is **Degraded** or **Blocked**, **Home** shows **Needs attention** and lists
the problem alongside any pending checks. **Health** names the affected
component.

If the daemon omits ingress readiness, the app shows **Healthy** or
**Unhealthy** for enabled ingress. Some older daemons report a healthy
or ready gateway while a tunnel change is still in progress. On those
versions, **Ready to deploy** can appear before the change finishes.

The other tabs are **Apps** for every application, **Activity** for what
happened, and **Server** for the daemon, its connections and its accounts.

To keep an environment on **Home**, open it and choose **Pin to Home** from
the menu at the top right. Pins stay on this iPhone. If a pinned environment goes
away, tap **Remove unavailable pin**.

Pull down on any screen to read it again. Screens also refresh by themselves while
you look at them, faster during a deployment, and stop when you leave the
app. The phone contacts only the selected dashboard.
[Alerts](#get-alerts-on-iphone) are off until you turn them on.

**Couldn’t refresh** means the last read failed, and says how old the data on
screen is. For a private dashboard, reconnect Tailscale and tap **Try
again**. If the session expired or was revoked, tap **Sign in again**.

### Get alerts on iPhone

An iPhone can be alerted when a build, a deployment, a service or piqueld
itself fails, and when it recovers, even while it can't reach the dashboard. An
administrator first [registers the installation with the push
relay](../operations/push-relay.md).

1. Tap the person icon at the top left of **Home** and choose **Alerts**.
   **Unavailable** means the installation isn't registered, or its piqueld is
   too old for alerts.
2. Turn on **Alerts on this iPhone**, and allow notifications when iOS asks.
3. Tap **Send a test alert**. It arrives within a few seconds.

Tap an alert to open **Home** for its profile. Unlock the app if prompted.
If you have unsaved edits, choose **Keep editing** to stay or **Discard**
to follow the alert. If you signed out or removed that profile, the app
opens **Profiles**.

The alert names the kind of failure. **Home** shows the rest once the iPhone
reaches the dashboard. You get alerts only about
[what your account may read](../operations/push-relay.md#what-phones-are-alerted-of).

Each profile has its own switch. Turning it off stops the alerts for that
profile, and so does signing out once the daemon
[confirms it](#sign-out-on-iphone). After you sign in again, turn them on again.

**Home** shows **Alerts on this iPhone** when they need your attention. Tap it:

- **Blocked**: tap **Open Settings**, and allow notifications there.
- **May not arrive**: the screen says why.
- **Stopped**: they ended without you turning them off, as when an administrator
  turned the registration off. Turn them on again. If the screen shows
  **Unavailable**, an administrator has to turn the registration on first.

### Keep edits on iPhone

You can switch tabs or leave the app briefly while editing a manifest,
daemon setting or account's access. When you go back with unsaved changes,
tap **Keep editing** to stay or **Discard** to leave. The app keeps edits
in memory only. Signing out or closing the app completely loses them.

If the dashboard asks for a passkey, confirming or cancelling brings you
back to the form. Review your edits and save again when you're ready.
The app never retries a write on its own.

If the daemon rejects a value, correct it in the form. If the manifest or
setting changed while you were editing, note the changes you want to keep.
Go back, tap **Discard** and reopen the form to review the saved version
before making the changes again.

### Switch accounts on iPhone

Each profile pairs one dashboard address with one account. The iPhone
keeps its login in the keychain. Signing in to the same pair again replaces
its login and asks the daemon to revoke the old one.

Tap the person icon at the top left of **Home** to switch to another
profile, add one or open **All profiles**. The same menu renames the profile
on this iPhone. The profile you opened last opens first next time.

### Try a deployment offline on iPhone

1. On **Profiles**, tap **Sample installation**. You can try it without a
   dashboard, account or network connection. Use only made-up values.
2. On **Home**, under **Needs attention**, tap **search / production**.
   Revision 5 failed while waiting for healthy replicas.
3. Tap **Service logs**. The indexer can't write to `/data`.
4. Tap **Edit volume mount**. Turn off **Read-only**, tap **Save mount**
   and confirm with **Save**.
5. The logs still show the failure. Tap **Deploy revision 6**, then **Deploy**.
   Check for **Succeeded** and open **Activity** to see both revisions.
6. On **Home**, tap the counterclockwise arrow (**Reset sample**) and
   **Reset** to start over. Tap the X (**Exit sample**) to return to **Profiles**.

The sample hides saved profiles and sends no requests. You can edit the
sample manifest, pin environments and simulate deployments. A confirmation
with only **Done** previews a change without applying it. Resetting or
leaving the sample discards your changes.

### Lock the app on iPhone

The app hides its contents in the app switcher. To also require Face ID,
Touch ID or the device passcode when you return, turn on **App lock**.
It starts off.

1. On **Home**, tap the person icon and choose **All profiles**.
2. Turn on **App lock** and authenticate on this device.
3. Under **Lock after**, keep **Immediately** or choose **1 minute**,
   **5 minutes** or **15 minutes** away from the app.

Open another app and return after the time you chose. Tap **Unlock** or
**Use passcode**. Cancelling leaves the app locked. If your biometric
enrollment changes, use the device passcode before using biometrics again.
If you removed the passcode, set one in iOS Settings first.

A fresh launch always locks the app when **App lock** is on. Links wait
for you to unlock. The setting covers every profile, even after you sign
out or remove one. Turn it off on the same screen. Unlocking doesn't sign
you in or confirm a change that needs your dashboard passkey.

### Sign out on iPhone

1. Tap the person icon at the top left of **Home**.
2. Choose **Sign out** to keep the profile's name and address, or **Remove
   profile** to forget it too.
3. Check the account and address, then confirm. The app forgets that login
   and asks the daemon to revoke only that session.

If you see **Sign-out unconfirmed**, the login may still work on the
daemon, and its alerts may still arrive. When you can reach the dashboard, [revoke the
`piqueld-mobile` session](accounts.md#revoke-sessions-and-tokens) for that
account.

After you sign out, open the profile and tap **Sign in again**. Approve
with the account shown on the phone. To use another account, add a profile.

### Sign in over plain HTTP

`piquelctl` refuses to send credentials to a remote daemon over plain HTTP. If
something else already encrypts the connection, such as Tailscale, allow it
with `--allow-insecure-http`, on every command:

```console
piquelctl --allow-insecure-http --url http://<tailnet-host>:7845 login
```

This doesn't encrypt anything itself. HTTPS, `localhost` and the daemon's Unix
socket need no flag. Passkeys still only work at the dashboard's HTTPS
address.

## Saved logins

`login` saves its credential in `$XDG_CONFIG_HOME/piqueld/credentials.json`,
by default `~/.config/piqueld/credentials.json`, which only you can read. Set
`PIQUELD_CREDENTIALS_FILE` to use another file. Connection profiles never
hold credentials.

Logins are saved per daemon address and account. The daemon's Unix socket and
its network address count as different addresses, and so do two spellings of
one address, such as `localhost` and `127.0.0.1`. Your most recent login is
the default for its address. To use another saved account, add `--account`
with its username or ID:

```console
$ piquelctl --account carol whoami
carol (01a16b4c-8584-7390-a0cb-b6b2c348ec20)
  apps:read on blog
  logs:read on blog
  events:read on blog
```

`--account` takes the account's ID, or the username saved with the login,
ignoring case. When you rename an account with
[`piquelctl account update`](accounts.md#edit-a-profile), its saved login on
that daemon is renamed too. After a rename on the dashboard, select the login
by ID, or log in again.

`piquelctl logout` revokes the login and removes it from the file. With
`--account`, it signs that account out. The tokens and logins it created stay
valid.

`piquelctl` also creates `credentials.json.lock` next to the file. Don't
delete it while `login` or `logout` is running. Another `piquelctl` waits up
to 30 seconds for it, then fails.

## Create an API token

A token lets a script act as your account without a passkey. It acts with its
own grants, limited on every request by your account's current access:
lowering your access lowers your tokens' access too.

1. On the **Accounts** page, open your own account, then its **Access** tab,
   and select **New token** under **Sessions and API tokens**.
2. Choose the token's access: clear **Application permissions apply to every
   application, including future ones** and select applications to limit it,
   then choose a **Preset** or permissions. **Effective access** shows what
   the token will be able to do.
3. Enter a **New token name**, such as `ci`.
4. Under **Expires in days (blank: never)**, keep `90` or enter another number
   of days.
5. Select **Create token**, and
   [confirm with your passkey](accounts.md#confirm-with-your-passkey) if the
   dashboard asks.
6. At the top of the page, select **Copy** next to the new token, then
   **Done**. The token isn't shown again.

![The New API token dialog: the deploy preset limited to blog, so the effective access is apps:read and apps:deploy on blog, named ci and expiring in 30 days](../../images/accounts/new-api-token.png)

With `piquelctl`:

```console
$ piquelctl token create ci --preset deploy --app blog --days 30
pqd_0UJj…
```

It prints the token, which starts with `pqd_` so that secret scanners can find
leaked ones. piqueld only keeps a hash of it.

- `--preset`, `--permission` and `--app` choose its access, from the access
  you hold.
- `--days` sets its lifetime, 90 days by default. `--no-expiry` makes it
  last until you revoke it.

[`piquelctl token create`](../reference/cli-commands.md#piquelctl-token-create)
lists all its options.

The daemon's [`auth.max_token_days`](../reference/daemon-settings.md#authmax_token_days)
setting can limit how long new tokens last; change it on the
[Settings](../operations/settings.md) page or with `piquelctl settings set`. With a limit, tokens without
expiry are refused, and so are tokens that outlive it.

### What tokens can't do

Tokens, and [limited logins](#ask-for-less-access), can't create credentials:
no tokens, passkeys, invitations, enrollment links or CLI login approvals.
They can't give anyone access, and they can't change their own account. They
can revoke themselves. So a leaked token never outlives or exceeds its own
limits.

Tokens also can't take actions that need a
[recent passkey sign-in](accounts.md#confirm-with-your-passkey), such as
recovering the secret key, whatever their access. They answer
`reauthentication_required`.

Without `accounts:manage`, a token only sees itself.
`piquelctl account list` shows its account with the token's own access, and
`piquelctl token list` shows the token alone. Your passkeys and your other
sessions and tokens stay hidden from it.

A token with `accounts:manage` can still edit other accounts' profiles and
passkeys, revoke their sessions and tokens, and delete them, within its
access. It can't change their grants.

## Use a token in automation

Give the token to the script in `PIQUELD_TOKEN`, from your CI's secret store.
The script then needs only the daemon's address:

```console
export PIQUELD_URL=https://piqueld.<tailnet>.ts.net
piquelctl app deploy blog --yes
```

To run it from your own shell, read the token in first, which keeps it out of
the shell's history:

```console
read -rs PIQUELD_TOKEN
```

The command waits without showing what you type. Paste the token, press Enter,
then export it:

```console
export PIQUELD_TOKEN
```

`PIQUELD_TOKEN` takes precedence over saved logins. Don't put tokens in
connection profiles or in your Nix configuration. HTTP API clients send it as
`Authorization: Bearer pqd_…`.

With `PIQUELD_TOKEN` set, `piquelctl logout` revokes that token and leaves
saved logins alone.

## Bind a token to tailnet devices

You can bind a token to a tailnet user or tag while piqueld can tell who a
tailnet connection comes from. That needs a dashboard node that serves, whether
[connected in Settings or with `piquelctl`](../networking/tailscale.md) or set
by [`[tailscale]`](../reference/configuration.md#tailnet-node), or a
[dashboard hostname](../networking/private-routes.md#serve-the-dashboard-on-your-own-domain).
**Tailnet-bound tokens** in `piquelctl tailnet status` says whether piqueld
has one. A leaked CI token is then useless outside your tailnet's CI runners.

On the dashboard, fill in **Tailnet user or tag (optional, e.g. tag:ci)** when
you create the token. Its row then shows **Only from tailnet tag:ci**.

With `piquelctl`, add `--tailnet`:

```console
piquelctl token create ci --preset deploy --app blog --tailnet tag:ci
piquelctl token create laptop --preset read-only --tailnet alice@example.com
```

piqueld then accepts the token only through its tailnet node, or that
hostname, from a device signed in as that user or carrying that tag. It checks
on every request, and again when a command started with `app exec` begins, so
removing a tag or signing a device out takes effect at once. Anywhere else,
including the Unix socket and other devices, the token is refused with 401
`tailnet_binding_mismatch`, and the refusal is recorded in the
[audit trail](../operations/audit.md).

Tagged devices belong to no user, so a user binding never matches them: bind
their tokens to a tag. Logins can't be bound.

Disconnecting the dashboard node keeps bound tokens. Unless a dashboard
hostname is set, they stop working until a node serves again, and piqueld
refuses new bindings meanwhile.

## Revoke a token

On the dashboard, select **Revoke** next to the token, under
[**Sessions and API tokens**](accounts.md#revoke-sessions-and-tokens) on your
account's **Access** tab.

With `piquelctl`, list your sessions and tokens, then revoke one by its ID:

```console
$ piquelctl token list
…
01a16b4c-3504-7053-b78f-e68736555bdf cli piquelctl (expires at 2026-11-23 00:25:18Z)
  the account's full access
…
01a16b4e-6995-79b2-bfb1-0f72630a4d96 token ci (expires at 2026-11-23 00:27:43Z)
  apps:read on blog
  apps:deploy on blog
$ piquelctl token revoke 01a16b4e-6995-79b2-bfb1-0f72630a4d96
Info: revoked 01a16b4e-6995-79b2-bfb1-0f72630a4d96 and what it issued
```

Your logins are listed as `piquelctl` or `piqueld-mobile`, and browser
sessions as `Browser`. Revoking one also revokes the tokens, logins, links and
passkeys created through it; see
[what revoking also revokes](accounts.md#what-revoking-also-revokes).
`piquelctl` then prints `revoked <id> and what it issued`. A daemon without
cascading revocation ignores that part for `token revoke`,
`token revoke --all`, `account passkey remove` and `account delete` alike:
it revokes only what you name, while `piquelctl` still reports what it asked
for.

Deleting an application removes every grant on it. A token or limited login
left with no grant at all can do nothing, and expires a minute later. That
minute lets `piquelctl app delete`, run with such a token, see the
deletion finish.

## How long credentials last

| Credential | Lasts |
| --- | --- |
| Browser session | 7 days, or until it goes 24 hours unused |
| `piquelctl` or mobile app login | 30 days |
| API token | 90 days by default; any number of days, or no expiry, within `auth.max_token_days` |
| [Agent](agents.md) | 30 days by default; any number of days within `auth.max_agent_days` |
| Host operator browser session | 12 hours |

piqueld never renews a credential. When one expires, sign in again or create
a new token.

## Troubleshooting

- **"remote HTTP authentication requires HTTPS or an explicit insecure HTTP
  opt-in".** Use the dashboard's HTTPS address, or
  [`--allow-insecure-http`](#sign-in-over-plain-http).
- **"--app "blog" must be an application ID when signing in".** Pass the ID
  from `piquelctl app list` instead.
- **Approving a login is refused with `permission_exceeded`.** The login asks
  for access your account doesn't hold. Start it again with less access.
- **"login expired; run piquelctl login again".** The code is valid for 10
  minutes. Run `piquelctl login` again.
- **"login denied in the browser".** Someone selected **Deny** on the
  approval page. Run `piquelctl login` again if it was a mistake.
- **"unexpected device login response".** A `piquelctl` older than the
  daemon reads a denied login this way. Run `piquelctl login` again, or
  upgrade `piquelctl`.
- **The approval page says "device code has already been denied".** The
  code was denied. Start the sign-in again for a new code.
- **A command fails with `reauthentication_required`.** It needs a
  [recent passkey sign-in](#confirm-a-sensitive-action). Run it again without
  `--noninteractive` and confirm in a browser, or, with an API token, use a
  signed-in login instead.
- **Starting a limited login fails with `request_body_too_large`.** The access
  it asks for is over 16 KiB, which fits a preset on a few dozen
  applications. Ask for every application instead of listing them.
- **"token lifetime exceeds this installation's auth.max_token_days".** Pass a
  `--days` within the limit. The limit also applies to the default 90 days.
- **Creating a bound token answers "tailnet bindings need the daemon's
  tailnet node (tailscale.enabled) or a dashboard hostname
  (ingress.private.dashboard_hostname)".** Turn on piqueld's
  [tailnet node](../reference/configuration.md#tailnet-node) or set a
  [dashboard hostname](../networking/private-routes.md#serve-the-dashboard-on-your-own-domain).
- **A bound token is refused with `tailnet_binding_mismatch`.** Use it
  through piqueld's tailnet address, from a device with that user or tag.
  `tailnet_unavailable` (503) means `tailscaled` didn't answer in time: retry.
- **"credentials file … must be readable only by its owner (chmod 600)".**
  Run `chmod 600` on the credentials file.
- **"credentials file … must not be a symbolic link", "must be a regular
  file" or "must be owned by you".** `piquelctl` only reads a credentials
  file that is a regular file you own, and `login` refuses to save into one
  it can't read. Point `PIQUELD_CREDENTIALS_FILE` at the real file, or at a
  new path, or remove the file, then log in again.
- **"the daemon predates limited tokens" or "it predates limited logins".**
  The daemon is too old to limit access, so `piquelctl` refuses rather than
  getting full access. [Upgrade it](../operations/backups.md#upgrade).
