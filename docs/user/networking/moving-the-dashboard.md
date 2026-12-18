# Moving the dashboard

Move the dashboard to another address after accounts exist, such as from
`http://localhost:7845` to piqueld's tailnet node, or to a domain of your own
on your tailnet. piqueld checks the new address first, then restarts there.

A passkey only works at the address it was created on. A move therefore
gives you a link that adds a passkey to your account at the new address, and
every other account needs one too.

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

1. Open **Settings**, then **Integrations**. The **Addresses** card shows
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

5. Open the enrollment link, save the new passkey, and sign in with it.

6. Give everyone else a new passkey: on the **Accounts** page, an account
   manager selects **Create enrollment link** on each account's passkeys,
   and sends the link to its owner. API tokens and agents keep working.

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

3. Sign in at the new address with the new passkey.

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
kinds are `localhost` and `tailnet`.

## Check that it works

The **Addresses** card, and `piquelctl addresses status`, show the new
address. Each move is in the [audit trail](../operations/audit.md), and
raises an `addresses_changed` security event.

## Move back

To move back, move the dashboard again, to the address it had. The old
passkeys work there again, so nobody needs a new one.

If nobody can sign in at the new address, the host operator gets you back in,
on the host:

- **The new address answers**, but you lost the enrollment link or the
  passkey it added: print an administrator recovery link, as
  [No administrator can sign in](../accounts/recovery.md#no-administrator-can-sign-in)
  shows.

  ```console
  sudo piquelctl recover-admin
  ```

- **Nothing answers at the new address**: set the old address in the
  configuration file, and restart piqueld. The configuration file wins over
  the stored address, so the dashboard returns to the old address, where the
  old passkeys work.
  - For localhost or the tailnet node, set `auth.public_url` to the old
    address, such as `auth.public_url = "http://localhost:7845"`.
  - For your own domain, set `ingress.private.dashboard_hostname` to the old
    hostname, with private routes on, as
    [Serve the dashboard on your own domain](private-routes.md#serve-the-dashboard-on-your-own-domain)
    shows.

  While the file sets the address, the dashboard can't move: remove the
  setting once the new address works, or keep it.

## Troubleshooting

- **`setup_pending`**: no account exists yet. Choose the address in
  [onboarding](../getting-started/first-account.md) instead.
- **`integration_pinned`**: the configuration file sets the dashboard's
  address. Change it there.
- **`dashboard_move_unavailable`**: the dashboard is already at that
  address.
- **`setup_address_not_ready`**: nothing serves the new address yet. Start
  the tailnet node, turn private routes on, or sign the apps node in, and try
  again.
- **piqueld doesn't start after a move to your own domain**: private routes
  are off, so nothing can serve the address. Set the old address in the
  configuration file, as [Move back](#move-back) shows, then turn private
  routes on.
