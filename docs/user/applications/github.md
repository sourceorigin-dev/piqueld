# Connecting GitHub

Connect piqueld to GitHub once, through a GitHub App that piqueld creates for
you, and choose the repositories it may read. You don't need to set up SSH
keys or add webhooks to each repository.

A daemon connects one GitHub App, on your GitHub account or on an
organization. The app asks GitHub for read-only access to the contents of the
repositories you install it on, and to receive their pushes.

## Before you start

- Connecting and disconnecting the app need the `settings:manage`
  [permission](../accounts/permissions.md#grants). Seeing it needs
  `system:read`.
- Open the dashboard at the daemon's
  [public URL](../reference/configuration-settings.md#authpublic_url). GitHub
  sends your browser back there once it has created the app.
- To create the app in an organization, you must be one of its owners or
  GitHub App managers.
- For GitHub to report pushes, the daemon needs a
  [webhook hostname](../networking/webhooks.md) before you connect the app.
  An app created without one never reports pushes.

## Connect the GitHub App

GitHub creates the app in your browser, so you connect it from the dashboard.
`piquelctl` can't connect it.

1. Open **Settings** under System. Under the daemon settings, the **GitHub**
   card says that no app is connected.

2. To create the app in an organization, fill in **Organization (optional)**
   with its name, such as `example`. Leave it empty to create the app on your
   own GitHub account.

3. Select **Create GitHub App**. GitHub shows the app it is about to create,
   named `piqueld-` followed by eight random characters. Select
   **Create GitHub App** there.

4. GitHub sends you back to **Settings**, which says that the app is
   connected. Select **Choose repositories**.

5. On GitHub, choose **All repositories**, or **Only select repositories**
   and the repositories piqueld may read, then select **Install**. GitHub
   sends you back to **Settings** again.

## Check that it works

The **GitHub** card shows the app, its owner, whether GitHub reports pushes,
and when it was connected. With `piquelctl`:

```console
$ piquelctl github show
GitHub App: piqueld-3f9c2a1b (piqueld-3f9c2a1b), ID 1234567
Owner: example (organization)
Pushes: reported to the webhook hostname
Connected: 2026-12-10 09:30:00Z
Install: https://github.com/apps/piqueld-3f9c2a1b/installations/new
Settings: https://github.com/organizations/example/settings/apps/piqueld-3f9c2a1b
```

Connecting records a `github_app_changed` event in the
[audit trail](../operations/audit.md#get-alerted).

## Change the repositories it reads

Select **Choose repositories** on the **GitHub** card, or open the `Install`
address `piquelctl github show` prints. On GitHub, select the installation,
change the repositories, and select **Save**.

## Disconnect the GitHub App

Disconnecting deletes the app's credentials from piqueld. The app stays on
GitHub until you delete it there.

- In the dashboard, select **Disconnect** on the **GitHub** card, and confirm.
- With `piquelctl`, run:

  ```console
  piquelctl github disconnect
  ```

  It asks you to confirm first; in a script, add `--yes`.

Then open the app's settings on GitHub, with **App settings on GitHub** or
the `Settings` address `piquelctl github show` printed. Under **Advanced**,
select **Delete GitHub App**.

## Troubleshooting

- **Connecting fails with `github_flow_unknown`.** More than an hour passed
  since you selected **Create GitHub App**, or the daemon restarted in
  between. GitHub created the app anyway: delete it on GitHub, in your
  account's or organization's **Developer settings**, then connect again.
- **Connecting fails with `github_app_connected`.** An app is already
  connected. Disconnect it first.
- **Connecting fails with `github_unavailable`.** piqueld couldn't reach
  GitHub, or GitHub refused the code, which works once. The error says which.
  Delete the app GitHub created, then connect again.
- **GitHub sends you to an address that doesn't open.** It is the daemon's
  [public URL](../reference/configuration-settings.md#authpublic_url). Set it
  to the address you open the dashboard at, and connect again.
- **The card says GitHub doesn't report pushes.** The daemon had no webhook
  hostname when the app was created. Set one, disconnect the app, delete it on
  GitHub, and connect a new one.
- **The app disappeared after a secret key recovery.** Its private key was
  encrypted with the lost key, so
  [recovery](../reference/configuration.md#recovering-from-a-lost-key)
  disconnects it. Delete it on GitHub, and connect a new one.
