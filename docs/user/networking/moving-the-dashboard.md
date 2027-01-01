# Moving the dashboard

Move the dashboard to another address after accounts exist, such as from
`http://localhost:7845` to piqueld's tailnet node, or to a domain of your own
on your tailnet. piqueld checks the new address first, then restarts there.

A passkey only works at the address it was created on. A move therefore
gives you a link that adds a passkey to your account at the new address, and
every other account needs one too.

The move stays pending until an administrator proves a passkey at the new
address. Until then, you can [roll it back](#roll-back-a-move) from the
host, even when nothing answers at the new address.

## Plan the handover

1. Keep a way to reach the host while you move. If the new address doesn't
   open, [roll back the pending move](#roll-back-a-move) from there.
2. Arrange for an administrator to sign in at the new address. Once an
   administrator proves a passkey there, returning to the old address
   requires [another move](#move-back).
3. Tell everyone who uses the dashboard which address to open and how
   they'll register a new passkey. [Check the address](#check-that-it-works)
   before retiring the old connection.

## Before you start

- You need the [`settings:manage`](../accounts/permissions.md) permission,
  and to [confirm with your passkey](../accounts/accounts.md#confirm-with-your-passkey).
  The host operator can't move the dashboard, because it has no account to
  add a passkey to.
- The configuration file must not set the dashboard's address:
  `auth.public_url`, `ingress.private.dashboard_hostname`, or
  `[tailscale] enabled = true`. Change the file instead, as
  [Serve the dashboard on your own domain](private-routes.md#serve-the-dashboard-on-your-own-domain)
  shows.
- Don't set `[tailscale] enabled = false` until the dashboard has left the
  tailnet node's address: piqueld refuses to start while the file turns off
  the node that serves the dashboard.
- The new address must work now:
  - **Localhost** needs `server.listen_mode = "localhost"`.
  - **Tailscale** needs [piqueld's tailnet node](tailscale.md) running with
    HTTPS.
  - **Your own domain** needs [private routes](private-routes.md) on, a
    signed-in apps node, and a [DNS provider](dns-records.md) for the
    hostname's zone.

None of these addresses is public: piqueld never moves the dashboard to the
internet.

## Move the dashboard

### In the dashboard

1. Open **Settings**, then **Networking**. The **Addresses** card shows
   the dashboard's address.

2. Select **Move** next to it, and choose **No domain**, **Tailscale** or
   **Your own domain**. **No domain** serves the dashboard only on the
   server, at its localhost address. For your own domain, enter the hostname.

   ![The Move the dashboard dialog: No domain, Tailscale and Your own domain, the hostname piqueld.example.com, and the Check and Move and restart buttons](../../images/networking/dashboard-move.png)

3. Check the move. For **No domain** and **Tailscale**, the dialog checks
   as soon as you choose. For your own domain, select **Check**. The dialog
   shows the address the dashboard moves to, the accounts that need a new
   passkey, and what else follows the dashboard's address, such as agents
   or a connected GitHub App. A check that fails says why, such as an
   address nothing serves yet.

4. Select **Move and restart**, and confirm with your passkey. The dialog
   shows an enrollment link for the new address. Copy it now: piqueld
   restarts at the new address, and this page stops answering.

5. Open the enrollment link, and register the new passkey. The dashboard
   opens at the new address.

6. If your account holds `admin` on every application, select **Confirm with
   passkey** in the notice **Finish moving the dashboard**, and use the new
   passkey. This finishes the move. Signing in with the new passkey does too.
   Other accounts don't see the notice: an administrator has to sign in there.
   If none has a passkey there, [roll the move back](#roll-back-a-move), or
   create an administrator on the host with a
   [recovery link](../accounts/recovery.md#no-administrator-can-sign-in),
   and confirm with that account.

7. Give everyone else a new passkey: on the **Accounts** page, an account
   manager selects **Create enrollment link** on each account's passkeys,
   and sends the link to its owner. API tokens and agents keep working.

### On iPhone

From **Administration → Connections → Network**, select **Move dashboard**.
Choose the destination and tap **Check destination**. Review the affected
accounts and integrations, then tap **Move and restart**. If prompted,
confirm your login with your passkey and review the move again.

Reveal the enrollment link and copy it before tapping **Done**. Register
a new passkey there. For **Localhost**, open the link on the server.
For a reachable HTTPS destination, add a profile for the new address on
the phone. The existing profile keeps the old address. Have an administrator
sign in with a passkey at the new address to finish the move. If that
fails, [roll back on the host](#roll-back-a-move).

### With piquelctl

See what a move involves, without changing anything:

```console
$ piquelctl addresses move-dashboard --domain piqueld.example.com --check
From:     http://localhost:7845
To:       https://piqueld.example.com
Account:  alice needs a passkey at the new address
Account:  bob needs a passkey at the new address
Also:     Browser sessions and piquelctl profiles use the old address: sign in again at the new one. API tokens and agents keep working.
Also:     Agents reach the MCP endpoint at the dashboard's address: reconnect them at the new one.
piqueld restarts at the new address.
```

Use `--localhost` or `--tailscale` for the other addresses. The check
fails when the address isn't ready, or when a route or another of piqueld's
hostnames uses it.

1. Move the dashboard, from a `piquelctl` signed in with your account:

   ```console
   piquelctl addresses move-dashboard --domain piqueld.example.com
   ```

   `piquelctl` shows the check, asks you to confirm, and asks for your
   passkey. It then prints an **Enrollment link**, and piqueld restarts at
   the new address.

2. Open the enrollment link, and save the new passkey. The link works once,
   for a day.

3. If your account is an administrator's, select **Confirm with passkey** in
   the dashboard, and use the new passkey. This finishes the move. Otherwise,
   an administrator has to sign in there, as in step 6
   [above](#in-the-dashboard).

4. Point `piquelctl` at the new address, and sign it in there with the new
   passkey, as [Signing in from the CLI](../accounts/cli-and-tokens.md#sign-piquelctl-in)
   shows:

   ```console
   export PIQUELD_URL=https://piqueld.example.com
   piquelctl login
   ```

5. Give everyone else a new passkey. An account manager creates an
   enrollment link for each account:

   ```console
   piquelctl account enroll bob
   ```

### With the HTTP API

`POST /api/v1/system/addresses/dashboard/check` checks a move, and
`PUT /api/v1/system/addresses/dashboard` makes it, with a body such as
`{"address":{"kind":"custom","hostname":"piqueld.example.com"}}`. The other
kinds are `localhost` and `tailnet`. While a move is pending,
`GET /api/v1/system/addresses` reports it as `dashboard_move`, with the
addresses it goes `from` and `to`.

`POST /api/v1/system/addresses/dashboard/rollback` rolls it back. Only the
host operator can call it, over piqueld's Unix socket and without a
credential. Anyone else gets a 404. It answers 409 when no move is pending,
or when piqueld [refuses the rollback](#when-a-rollback-is-refused).

## Check that it works

The **Addresses** card, and `piquelctl addresses status`, show the new
address. `piquelctl addresses status` also shows a **Pending move** until an
administrator finishes it:

```console
$ sudo piquelctl addresses status
Dashboard:            https://piqueld.example.com
Pending move:         from http://localhost:7845 to https://piqueld.example.com, until an administrator signs in or confirms with a passkey there. To undo it, run `sudo piquelctl addresses rollback` on the host.
```

Each move is in the [audit trail](../operations/audit.md), and raises an
`addresses_changed` security event. So does each rollback. The sign-in that
finishes a move says so in its audit record.

While a move is pending, piqueld keeps what the previous address needs: you
can't start another move, turn private routes off, or remove the tailnet node
or DNS provider that served the dashboard.

## Roll back a move

If the new address doesn't work, restore the previous one on the host, as
root or the daemon's own user:

```console
$ sudo piquelctl addresses rollback
From:  https://piqueld.example.com
To:    http://localhost:7845
Rolled back. piqueld restarts at the previous address.
```

The old passkeys work there again, and the move's enrollment link stops
working. The MCP and webhook hostnames stay as they are. The command reaches
piqueld through its Unix socket, so it works while the dashboard is
unreachable, but piqueld must be running. If it stops at startup, such as on
a port already in use, fix that and start it first. Only the host operator can
roll a move back: the dashboard and other accounts can't.

If the configuration file sets the dashboard's address, the dashboard stays
there, and piqueld doesn't restart. The rollback only restores the saved
address, which applies once you remove the setting. Before you remove it, make
sure something can serve the saved address. Otherwise, piqueld refuses to
start, or starts with the dashboard where nobody can reach it, such as at
localhost while `server.listen_mode` is `off`. As the move's enrollment link stops working, use
[`sudo piquelctl recover-admin`](../accounts/recovery.md#no-administrator-can-sign-in)
if no administrator has a passkey at the file's address.

piqueld rolls a pending move back by itself when it can't serve the new
address:

- Starting piqueld's services fails while the move is pending, such as when
  private routes are off. This holds even after the new address worked: an
  administrator signing in there is what makes it permanent. A start that
  fails earlier, such as on a port already in use, leaves the move pending.
  A failed start also leaves it pending when piqueld wouldn't start at the
  previous address either.
- The configuration file sets another address for the dashboard. The file's
  address applies, and the previous one is saved again, so it returns once you
  remove the setting.

The `addresses_changed` security event says why.

### When a rollback is refused

piqueld refuses a rollback when the configuration file no longer allows the
previous address, and the message says what to fix. For example, if the
address needs the tailnet node and the file
[turns it off](../reference/configuration.md#turning-the-node-off), remove
`enabled = false` from `[tailscale]`, restart piqueld, then roll back.

If the file sets the dashboard's address, piqueld still rolls back when a
request from the host to `/health` at that address gets piqueld's answer,
`{"status":"ok"}`. An HTTPS address needs a certificate the host trusts; only
an `http://localhost` address has none. The answer doesn't prove that it comes
from this installation, or that the dashboard works there. An address the host
itself can't reach counts as not answering, even if your browser reaches it:
for example, a tailnet address when the host isn't on the tailnet.

## Move back

Once an administrator has signed in at the new address, the move is finished
and can't be rolled back. Move the dashboard again instead, to the address it
had. The old passkeys work there again, so nobody needs a new one.

If you lost the enrollment link or the passkey it added, print an
administrator recovery link on the host, as
[No administrator can sign in](../accounts/recovery.md#no-administrator-can-sign-in)
shows. It opens at the new address:

```console
sudo piquelctl recover-admin
```

If a finished move's address stops answering, set the old address in the
configuration file, and restart piqueld. The configuration file wins over the
saved address:

- For localhost or the tailnet node, set `auth.public_url` to the old
  address, such as `auth.public_url = "http://localhost:7845"`.
- For your own domain, set `ingress.private.dashboard_hostname` to the old
  hostname, with private routes on, as
  [Serve the dashboard on your own domain](private-routes.md#serve-the-dashboard-on-your-own-domain)
  shows.

While the file sets the address, the dashboard can't move: remove the setting
once the saved address works again, or keep it.

## Troubleshooting

- **`setup_pending`**: no account exists yet. Choose the address in
  [onboarding](../getting-started/first-account.md) instead.
- **`integration_pinned`**: the configuration file sets the dashboard's
  address. Change it there.
- **`dashboard_move_unavailable`**: the dashboard is already at that
  address, or another move is pending. Finish that one, or
  [roll it back](#roll-back-a-move). `piquelctl addresses rollback` answers it
  when no move is pending, or when piqueld
  [refuses the rollback](#when-a-rollback-is-refused). The message says what
  to change.
- **`setting_unavailable`** when you change private routes, the tailnet node
  or a DNS provider: a pending move could still return to an address that
  needs it. Finish the move first.
- **`addresses rollback` answers `endpoint_not_found` (404)**: you aren't root
  or the daemon's own user. Run it on the host with `sudo`.
- **`setup_address_not_ready`**: nothing serves the new address yet. Start
  the tailnet node, turn private routes on, or sign the apps node in, and try
  again.
- **piqueld doesn't start after a finished move to your own domain**: private
  routes are off, so nothing can serve the address. Set the old address in the
  configuration file, as [Move back](#move-back) shows, then turn private
  routes on.
