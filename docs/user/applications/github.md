# Connecting GitHub

Connect piqueld to GitHub once, through a GitHub App that piqueld creates for
you, and choose the repositories it may read. piqueld then builds from and
deploys those repositories, private ones included, through their HTTPS URLs.
You don't need to set up SSH keys or add webhooks to each repository.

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

GitHub creates the app in your browser, from the dashboard or from
`piquelctl`.

### In the dashboard

1. Open **Settings** under System, then its **Integrations** tab. The
   **GitHub** card offers to create an app.

   ![The GitHub card on the Settings page: a Not connected badge, Personal account and Organization toggle, and a Create GitHub App button](../../images/applications/github-create.png)

2. Leave **Account type** on **Personal account** to create the app on your
   own GitHub account, or choose **Organization** and enter its
   **Organization name**, such as `example`.

3. Select **Create GitHub App**. GitHub shows the app it is about to create,
   named `piqueld-` followed by eight random characters. Select
   **Create GitHub App** there.

4. GitHub sends you back to the **Integrations** tab, which says that the
   app is connected. Select **Choose repositories**.

   ![The GitHub card once the app is connected: a Connected badge, Choose repositories and App settings buttons, the app piqueld-a1b2c3d4 owned by @example, active push webhooks, and a Disconnect button](../../images/applications/github-connected.png)

5. On GitHub, choose **All repositories**, or **Only select repositories**
   and the repositories piqueld may read, then select **Install**. GitHub
   sends you back to the **Integrations** tab again.

### With piquelctl

Run `piquelctl` on a machine with a browser: GitHub sends the browser back
to `piquelctl` on that machine's `127.0.0.1`.

1. Start connecting. Add `--organization example` to create the app in the
   organization `example`:

   ```console
   $ piquelctl github connect
   Continue in a browser on this machine: http://127.0.0.1:43123/
   GitHub shows the app it is about to create; select Create GitHub App there.
   ```

   piquelctl opens the address in your browser; with `--no-open`, open it
   yourself. The page continues to GitHub.

2. On GitHub, select **Create GitHub App**. GitHub sends the browser back to
   `piquelctl`, which connects the app:

   ```console
   Connected GitHub App piqueld-3f9c2a1b of example.
   Install: https://github.com/apps/piqueld-3f9c2a1b/installations/new
   Install it on the repositories piqueld may read at that address.
   ```

3. Open the `Install` address. Choose **All repositories**, or **Only select
   repositories** and the repositories piqueld may read, then select
   **Install**. GitHub then opens the **Integrations** tab of the
   dashboard's **Settings** page.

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

## Build from a private repository

Use the repository's HTTPS URL, such as `https://github.com/example/notes`,
wherever piqueld asks for one: a service's repository, or the repository
piqueld reads an application's manifest from. See
[building from a private repository](git-builds.md#read-private-github-repositories-with-the-github-app).

## Deploy on push

When the daemon has a webhook hostname, GitHub reports each push to the
repositories the app is installed on. Applications whose **Deploy on push**
is **GitHub App webhook** then deploy it within seconds. See
[deploying on push with a GitHub webhook](deploy-on-push.md#deploy-on-push-with-a-github-webhook).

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

Then open the app's settings on GitHub, at the address the dashboard or
`piquelctl github disconnect` prints. Under **Advanced**, select
**Delete GitHub App**.

## Troubleshooting

- **Create GitHub App fails with `secret_storage_unavailable`.** piqueld
  stores the app's credentials with its secret master key, `secrets.key`,
  which is missing or doesn't match the database. **Daemon status** says
  why. Restore the key from a [backup](../operations/backups.md), then try
  again.

- **Connecting fails with `github_flow_unknown`.** More than an hour passed
  since you selected **Create GitHub App**, or the daemon restarted in
  between. GitHub created the app anyway: delete it on GitHub, in your
  account's or organization's **Developer settings**, then connect again.
- **Connecting fails with `github_app_connected`.** An app is already
  connected. Disconnect it first.
- **Connecting fails with `github_unavailable`.** piqueld couldn't reach
  GitHub, or GitHub refused the code, which works once. The error says which.
  Delete the app GitHub created, then connect again.
- **`piquelctl github connect` waits, and the browser can't open
  `127.0.0.1`.** The browser runs on another machine than `piquelctl`.
  Press Ctrl-C, then connect on the dashboard's **Settings** page, or run
  `piquelctl` where you browse. GitHub created no app until you selected
  **Create GitHub App** there.
- **GitHub sends you to an address that doesn't open.** It is the daemon's
  [public URL](../reference/configuration-settings.md#authpublic_url). Set it
  to the address you open the dashboard at, and connect again.
- **The card says GitHub doesn't report pushes.** The daemon had no webhook
  hostname when the app was created. Set one, disconnect the app, delete it on
  GitHub, and connect a new one.
- **A build says `could not read Username for 'https://github.com'`.** No
  app is connected, or it isn't installed on the repository.
  [Connect the app](#connect-the-github-app) if none is, then add the
  repository under
  [the repositories it reads](#change-the-repositories-it-reads).
- **The app disappeared after a secret key recovery.** Its private key was
  encrypted with the lost key, so
  [recovery](../reference/configuration.md#recovering-from-a-lost-key)
  disconnects it. Delete it on GitHub, and connect a new one.
