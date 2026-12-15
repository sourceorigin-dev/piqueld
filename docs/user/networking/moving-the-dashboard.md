# Moving the dashboard

Move the dashboard to another address after accounts exist, such as from
`http://localhost:7845` to piqueld's tailnet node, or to a domain of your own
on your tailnet. piqueld checks the new address first, moves there, and moves
back on its own unless you confirm the move from the new address.

A passkey only works at the address it was created on. A move therefore
gives you a link that adds a passkey to your account at the new address, and
the prior address stays restorable for a week.

## Before you start

- You need the [`settings:manage`](../accounts/permissions.md) permission,
  and to [confirm with your passkey](../accounts/accounts.md#confirm-with-your-passkey).
  The host operator can't start a move, because it has no account to add a
  passkey to, but it can roll one back.
- The configuration file must not set the dashboard's address:
  `auth.public_url`, `ingress.private.dashboard_hostname`, or `[tailscale]`
  without a stored address. A move would have no effect there. Change the
  file instead, as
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

1. Open **Settings**, then **Integrations**. The **Dashboard address** card
   shows where the dashboard is now.

2. Select **Move**, and choose **This computer**, **Tailscale** or **Your own
   domain**. For your own domain, enter the hostname.

   ![The Move the dashboard dialog: This computer, Tailscale and Your own domain, the hostname piqueld.example.com, and the Check and Move and restart buttons](../../images/networking/dashboard-move.png)

3. Select **Check**. The dialog shows where the dashboard moves, the
   accounts that need a new passkey, and what else follows the dashboard's
   address, such as agents or a connected GitHub App. A check that fails
   says why, such as an address nothing serves yet.

4. Select **Move and restart**, and confirm with your passkey. The card
   shows an enrollment link for the new address, and when piqueld moves back
   unless you confirm. Copy the link before piqueld restarts.

5. Open the enrollment link at the new address, save the new passkey, and
   sign in with it.

6. In **Settings**, the **Dashboard address** card says the dashboard moved
   here. Select **Confirm move**, and confirm with the new passkey, within the
   hour.

7. Give everyone else a new passkey. The card lists each account, and
   whether it has a passkey here. An account manager selects **Create
   enrollment link** next to an account, and sends the link to its owner.
   API tokens and agents keep working.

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
```

Use `--localhost` or `--tailscale` for the other addresses. The check
fails when the address isn't ready, when a route or another of piqueld's
hostnames uses it, or while another move is pending.

1. Start the move, from a `piquelctl` signed in with your account:

   ```console
   piquelctl addresses move-dashboard --domain piqueld.example.com
   ```

   `piquelctl` shows the check, asks you to confirm, and asks for your
   passkey. It then prints an **Enrollment link** and the time piqueld moves
   back unless you confirm. piqueld restarts at the new address.

2. Open the enrollment link at the new address, and save the new passkey.
   The link works once, for a day.

3. Sign in at the new address with the new passkey.

4. Confirm the move within the hour:

   ```console
   piquelctl addresses confirm-move
   ```

   Confirming needs a passkey sign-in at the new address since piqueld
   restarted there. When `piquelctl` asks you to confirm with your passkey,
   it opens the new address.

5. Give everyone else a new passkey. An account manager creates an
   enrollment link for each account at the new address:

   ```console
   piquelctl account enroll bob
   ```

### With the HTTP API

`POST /api/v1/system/addresses/dashboard/check` checks a move,
`PUT /api/v1/system/addresses/dashboard` starts it with a body such as
`{"address":{"kind":"custom","hostname":"piqueld.example.com"}}`, and
`POST /api/v1/system/addresses/dashboard/confirm` confirms it. The other
kinds are `localhost` and `tailnet`.

## See where a move stands

The **Dashboard address** card in **Settings** shows a move in progress,
when it becomes final or stops being restorable, and each account's
passkeys at the new address. With `piquelctl`:

```console
$ piquelctl addresses dashboard
Dashboard:  https://piqueld.example.com
From:       http://localhost:7845
To:         https://piqueld.example.com
Started by: alice
State:      confirmed: http://localhost:7845 is restorable until 2026-12-22 10:00:00 UTC
Account:    alice has a passkey at the new address
Account:    bob no passkey at the new address yet: create an enrollment link for it
```

`GET /api/v1/system/addresses/dashboard` returns the same. Each move, its
confirmation and its roll-back are in the [audit trail](../operations/audit.md),
and raise an `addresses_changed` security event.

## Roll a move back

Roll back to the prior address, whether the move is pending or was confirmed
in the last week. In **Settings**, select **Roll back** on the **Dashboard
address** card. With `piquelctl`:

```console
piquelctl addresses roll-back-move
```

piqueld first checks that the prior address still works, as a move there
would. It then restarts at the prior address, where the passkeys from before
the move work again. Passkeys added at the new address stop working, and the
enrollment link from the move is revoked. MCP and webhook hostnames stay as
they are. `DELETE /api/v1/system/addresses/dashboard` does the same.

If no one can sign in anywhere, roll back as the
[host operator](../accounts/recovery.md#the-host-operator), on the host:

```console
sudo piquelctl addresses roll-back-move
```

piqueld also moves back on its own when:

- nobody confirms the move within an hour of starting it, or
- the new address isn't served when piqueld starts, such as after the apps
  node lost its login.

While a move is live, applications can't route the prior address's
hostname, so it stays restorable.

## Troubleshooting

- **`setup_pending`**: no account exists yet. Choose the address in
  [onboarding](../getting-started/first-account.md) instead.
- **`integration_pinned`**: the configuration file sets the dashboard's
  address. Change it there.
- **`dashboard_move_unavailable`**: another move is pending, the dashboard
  is already at that address, or no move waits for confirmation at the
  address you're using. Run `piquelctl addresses dashboard`.
- **`setup_address_not_ready`**: nothing serves the address yet. When
  moving, that's the new address; when rolling back, the prior one. Start
  the tailnet node, turn private routes on, or sign the apps node in, and try
  again. piqueld refuses to roll back to an address nothing serves, so it
  never restarts where no one can reach it.
- **Confirming asks for your passkey again**: you signed in before piqueld
  restarted at the new address. Sign in there again with the passkey from
  the enrollment link.
- **The enrollment link expired**: ask an account manager at the new address
  for another one with `piquelctl account enroll`, or roll the move back.
