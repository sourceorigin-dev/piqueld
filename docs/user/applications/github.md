# Connecting GitHub

Give piqueld access to selected GitHub repositories, including private
ones. Use the same HTTPS URL for a service's [Dockerfile](git-builds.md)
or an application's [manifest](deploy-on-push.md). You can do both with
one GitHub App.

A daemon connects one GitHub App, on your GitHub account or on an
organization. The app asks GitHub for read-only access to the contents of the
repositories you install it on. Before GitHub creates it, choose what it does:

- **Repository access only**: piqueld reads the repositories. To follow
  pushes, an application that [deploys on push](deploy-on-push.md#deploy-every-push)
  must poll. piqueld needs no public address for this.
- **Repository access and push delivery**: GitHub also reports each push to
  piqueld's [webhook hostname](../networking/webhooks.md), so applications
  deploy it within seconds. This needs a webhook hostname that GitHub can
  reach.

You can turn push delivery on or off later, on the same app: see
[turn push delivery on or off](#turn-push-delivery-on-or-off).

## Manage GitHub from iPhone

Open **Administration → Connections → Sources**. **Check installations**
lists the accounts, their repository access, the delivery URL on GitHub
and the latest attempt. Compare it with the address under **Push delivery**.

With `settings:manage`, expand **Push delivery** to enable, update or
disable the webhook. Enabling or updating it sets a new secret. Open
**GitHub App settings** to finish activation or stop delivery on GitHub.
Use **Choose repositories** to install the app on more repositories.
**Disconnect GitHub App** removes the saved connection and leaves the
app on GitHub. A connection in the configuration file stays active.

If no app is connected, choose **Personal** or **Organization** under
**Connect GitHub App**. For an organization, enter its GitHub name.
Choose repository access alone or include push delivery. Check the
webhook address if you enable delivery. Tap **Continue to GitHub** and
confirm the owner and permissions on GitHub. Keep the app open while
GitHub returns to the phone. Once connected, tap **Choose repositories**
to install the app.

## Before you start

- Connecting and disconnecting the app, and turning its push delivery on or
  off, need the `settings:manage`
  [permission](../accounts/permissions.md#grants). Seeing it needs
  `system:read`.
- Open the dashboard at the daemon's
  [public URL](../reference/configuration-settings.md#authpublic_url). GitHub
  sends your browser back there once it has created the app.
- To create the app in an organization, you must be one of its owners or
  GitHub App managers.
- For push delivery, the daemon needs a
  [webhook hostname](../networking/webhooks.md) whose DNS record is public,
  served by the gateway or your own reverse proxy. Set it first; if you
  connect the app without one, turn push delivery on later.

## Connect the GitHub App

GitHub creates the app in your browser, from the dashboard or from
`piquelctl`.

### In the dashboard

1. Open **Settings** under System, then its **Connections** tab. The
   **GitHub** card opens setup when you select **Connect GitHub**.

   ![The Connect GitHub dialog: account type, What it does with Repository access and Repository access and push delivery, and Create GitHub App](../../images/applications/github-create.png)

2. Leave **Account type** on **Personal account** to create the app on your
   own GitHub account, or choose **Organization** and enter its
   **Organization name**, such as `example`.

3. Under **What it does**, choose **Repository access**, or **Repository
   access and push delivery**. The second needs a webhook hostname: until
   piqueld has one, you can't choose it, and the dialog says so.

4. Select **Create GitHub App**. GitHub shows the app it is about to create,
   named `piqueld-` followed by eight random characters. Select
   **Create GitHub App** there.

5. GitHub sends you back to the **Connections** tab, which says that the
   app is connected. Select **Choose repositories**.

   ![The GitHub card once the app is connected: Choose repositories and App settings buttons, the app piqueld-a1b2c3d4 owned by @example, repository access installed on example, push delivery receiving, the latest delivery delivered, and Turn off push delivery and Disconnect buttons](../../images/applications/github-connected.png)

6. On GitHub, choose **All repositories**, or **Only select repositories**
   and the repositories piqueld may read, then select **Install**. GitHub
   sends you back to the **Connections** tab again.

### With piquelctl

Run `piquelctl` on a machine with a browser: GitHub sends the browser back
to `piquelctl` on that machine's `127.0.0.1`. Over SSH, or on a machine
without a browser, [finish in the dashboard](#finish-in-the-dashboard-from-another-machine)
instead.

1. Start connecting. Add `--organization example` to create the app in the
   organization `example`, and `--mode` to choose what it does:
   `repositories` for repository access only, or `push` for push delivery
   too. Without `--mode`, the app reports pushes when the daemon has a
   webhook hostname. `--mode push` fails with
   `github_webhook_hostname_missing` while it has none:

   ```console
   $ piquelctl github connect --mode push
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
   **Install**. GitHub then opens the **Connections** tab of the
   dashboard's **Settings** page.

### Finish in the dashboard from another machine

When `piquelctl` runs over SSH, the browser that GitHub sends back can't
reach `127.0.0.1` on the host. Add `--dashboard`: `piquelctl` prints a link
to the dashboard's **Settings** page, which you open in a browser on any
machine, and waits there until the app is connected.

```console
$ piquelctl github connect --dashboard --mode push
Continue in a browser on any machine: https://piqueld.example.com/dashboard/settings?tab=connections&github=connect&mode=push
Select Create GitHub App there, then again on GitHub. piquelctl waits until the app is connected; if you stop it, `piquelctl github show` says whether it was.
Connected GitHub App piqueld-3f9c2a1b of example.
```

The link opens the **Connect GitHub** dialog with the organization and
**What it does** you chose. Select **Create GitHub App**, and continue as
[in the dashboard](#in-the-dashboard). If you stop
`piquelctl` with Ctrl-C, the dashboard still connects the app; run
`piquelctl github show` to see it.

## Check that it works

piqueld reports three things separately: which repositories the app reads,
whether its webhook points at piqueld, and whether deliveries arrive.

The badge on the **GitHub** card sums them up, as the
[installation checks](../reference/cli.md#installation-checks) do:
**Connected**, **Waiting for a push** until a delivery arrives, **Needs
attention** when something below failed, or **Unconfirmed** while GitHub
can't be asked. The card then shows the app and its owner, and a row for
each:

- **Repository access**: the accounts GitHub says the app is installed on,
  and whether it reads all of their repositories or selected ones.
- **Push delivery**: how far it got from piqueld's side, as below, and what
  to do next. It also says when GitHub delivers to another URL than
  piqueld's, or sends an installation no push events.
- **Latest delivery**: GitHub's latest attempt since the webhook changed, how it
  was answered, and when piqueld last accepted one.
  After you correct the webhook URL on GitHub yourself, it leaves out attempts
  from before piqueld sees the new URL, even one that failed: check again, then
  push once more.

With `piquelctl`, `github show` says how far push delivery got from
piqueld's side, and the next step:

```console
$ piquelctl github show
GitHub App: piqueld-3f9c2a1b, ID 1234567
Owner: example (organization)
Connected: 2026-12-10 09:30:00Z
Install: https://github.com/apps/piqueld-3f9c2a1b/installations/new
Settings: https://github.com/organizations/example/settings/apps/piqueld-3f9c2a1b
Pushes: Receiving: piqueld accepted a signed delivery.
Last delivery: 2026-12-10 09:42:13Z
Webhook URL: https://hooks.example.com/hooks/github
Webhook delivery: The gateway serves it on ports 80 and 443: its DNS record must point at this server.
```

**Pushes** is one of:

- **Off**: the app gives repository access only.
- **Not received**: piqueld has no webhook hostname.
- **Waiting**: piqueld is ready, but no delivery arrived since it started or
  the webhook changed. Push to a repository the app is installed on.
- **Receiving**: piqueld accepted a delivery signed with the app's secret,
  at **Last delivery**.

`github check` asks GitHub, as the app, where it is installed, where its
webhook delivers, and how its latest delivery went:

```console
$ piquelctl github check
Repository access: example: selected repositories
Webhook: https://hooks.example.com/hooks/github, which is piqueld's
Latest delivery: push at 2026-12-10T09:42:13Z: 204 OK
```

A latest delivery that failed says why:

- `401`: GitHub reached piqueld, which refused the delivery's signature. Push
  delivery is off in piqueld, GitHub holds another secret, or another app
  sent it. For a configured app, match the webhook secret on GitHub to
  `github.app.webhook_secret_file` and restart piqueld after changing the file.
  For a saved app, select **Update webhook**, or
  **Turn on push delivery** while it is off, on the GitHub card, or run
  `piquelctl github webhook enable`; see
  [receiving webhooks](../networking/webhooks.md#troubleshooting).
- `408`, `413` or `503`: piqueld answered, but couldn't take the delivery;
  the [responses](../networking/webhooks.md#what-piqueld-accepts) say why.
- Another status, such as `404` or `502 Invalid HTTP Response: 502`:
  something other than piqueld's receiver answered, like a proxy in front of
  it or a server at an old address. Compare the webhook URL
  `piquelctl github check` shows with piqueld's, and see
  [behind your own reverse proxy](../networking/webhooks.md#behind-your-own-reverse-proxy).
- `0` or `failed to connect`, with no answer: GitHub couldn't reach the
  webhook hostname. Check its DNS record and what serves it with
  `piquelctl addresses status`, as in
  [receiving webhooks](../networking/webhooks.md#check-that-it-works).

Connecting records a `github_app_changed` event in the
[audit trail](../operations/audit.md#get-alerted).

## Build from a private repository

Use the repository's HTTPS URL, such as `https://github.com/example/notes`,
wherever piqueld asks for one: a service's repository, or the repository
piqueld reads an application's manifest from. See
[building from a private repository](git-builds.md#read-private-github-repositories-with-the-github-app).

## Deploy on push

When the app's push delivery is on, GitHub reports each push to the
repositories it is installed on. Applications whose **Deploy on push**
is **GitHub App webhook** then deploy it within seconds. See
[deploying on push with a GitHub webhook](deploy-on-push.md#deploy-on-push-with-a-github-webhook).

### Check the first push

On the application's **Settings** tab, check that **Deploy on push** says
**GitHub App webhook**. Then open the environment's **Settings** → **Source**.
Check the branch and look for **Following**. Polling also shows **Following**.
A new environment needs a first deployment before it follows pushes. If the
manifest controls the source, check its environment declaration.

Push a change to that branch. On **Deployments**, find the newest deployment
and compare the short commit under its title with the commit you pushed.
**Revision** is the configuration revision.

Check that the same row says **succeeded** and **Last successful**.
A failed deployment can still show your commit and **Current target**.
If it failed, [check the deployment timeline](../operations/history.md#find-out-why-something-failed).
If no deployment appeared, check
[how the application learns about pushes](deploy-on-push.md#troubleshooting).
A successful checkout only tells you piqueld can read the repository.

## Change the repositories it reads

Select **Choose repositories** on the **GitHub** card, or open the `Install`
address `piquelctl github show` prints (`piquelctl github check` for a configured app).
On GitHub, select the installation,
change the repositories, and select **Save**.

## Turn push delivery on or off

For [an app set in the configuration file](#set-an-existing-app-in-the-configuration-file),
change the webhook on GitHub and set or remove `webhook_secret_file`. Restart
piqueld after changing the file. The steps below apply to saved apps.

Turning push delivery on points the app's webhook on GitHub at piqueld's
webhook URL, with a new secret, through GitHub's API. The app, its
installations and the repositories they read stay as they are, so nothing
needs to be installed again. Do the same after the webhook hostname
changes.

1. Set a [webhook hostname](../networking/webhooks.md#set-it-up), if piqueld
   has none.
2. Turn push delivery on. In the dashboard, select **Turn on push delivery**
   on the **GitHub** card; after a hostname change, select **Update
   webhook**. With `piquelctl`:

   ```console
   $ piquelctl github webhook enable
   Pointed GitHub App piqueld-3f9c2a1b's webhook at piqueld's webhook URL, with a new secret.
   Unless the webhook is already Active and subscribed to Push, turn both on in the app's settings, which GitHub's API can't: select Active under Webhook and Push under Subscribe to events, then Save changes.
   Settings: https://github.com/organizations/example/settings/apps/piqueld-3f9c2a1b
   Then run `piquelctl github check` to see GitHub's deliveries.
   ```

   Through the API, send `PUT /api/v1/github/app/webhook`.

3. When the output asks you to turn the webhook on, do it on GitHub: its
   API can't. It asks after the first time, after push delivery was off,
   and until every installation receives push events and GitHub's latest
   delivery is a push piqueld accepted. Open the **Settings** address it
   prints. Under **Webhook**, select **Active**. Under **Subscribe to
   events**, select **Push**. Then select **Save changes**.
   A webhook that is already active and subscribed to **Push** needs
   nothing more.

4. Push to a repository the app is installed on, then run
   `piquelctl github check`. **Latest delivery** says `push` with `204`.

To turn push delivery off, select **Turn off push delivery** on the
**GitHub** card and confirm, or run:

```console
piquelctl github webhook disable
```

It asks you to confirm first; in a script, add `--yes`. Through the API, send
`DELETE /api/v1/github/app/webhook`. piqueld forgets the webhook's secret and
refuses the app's deliveries, and applications that deploy on push with the
webhook stop following pushes. The app keeps reading repositories. Then
clear **Active** under **Webhook** in the app's settings on GitHub, so it
stops sending them.

## Set an existing app in the configuration file

Set an existing app in the daemon's configuration file. On NixOS, set
[`services.piqueld.settings.github.app`](../reference/nixos.md#daemon-and-cli)
and rebuild after changing the settings. GitHub keeps the app's installations
and their repository access. Give the app read access to repository contents. piqueld
requests read-only contents and metadata access for the repository it
checks out. Its private key and webhook secret come from
[credential files](../reference/configuration.md#credential-files):

```toml
[github.app]
id = 123456                                   # under About on its settings page
slug = "piqueld-example"                      # as in github.com/apps/<slug>
owner = "example"
organization = true                           # false for a personal account
private_key_file = "github-app-key"           # a .pem key from its settings page
webhook_secret_file = "github-webhook-secret" # optional: receive its pushes
```

With `webhook_secret_file`, piqueld accepts the pushes the app reports, so
point the app's webhook at piqueld's [webhook URL](../networking/webhooks.md)
in its settings on GitHub, with the same secret. Select **Active**, use
`application/json` and subscribe to **Push** events. Without the secret file,
piqueld refuses deliveries and only reads repositories.

Restart piqueld to apply the file. The **GitHub** card reads **Set in the
configuration file**. The card and `piquelctl github check` compare the
app ID, slug, owner and account type with GitHub before showing installation
and settings links. If they differ, correct `[github.app]` and restart
piqueld. To stop using the app, remove that section and restart piqueld.

If the card says **over a saved app**, removing the section restores that
app. **Delete saved app** or `piquelctl github disconnect` permanently
deletes the saved credentials. The configured app stays active. Keep its
installation on GitHub even if both sets of credentials belong to the same app.

## Disconnect the GitHub App

Disconnecting deletes the app's credentials from piqueld. The app stays on
GitHub until you delete it there.

- In the dashboard, select **Disconnect** on the **GitHub** card, and confirm.
- With `piquelctl`, run:

  ```console
  piquelctl github disconnect
  ```

  It asks you to confirm first; in a script, add `--yes`.

If you no longer use the app anywhere, open its settings on GitHub at the address the dashboard or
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
- **Connecting fails with `github_unavailable` or `github_refused`.** piqueld
  couldn't reach GitHub, or GitHub refused the code, which works once.
  Delete the app GitHub created, then connect again.
- **`piquelctl github connect` waits, and the browser can't open
  `127.0.0.1`.** The browser runs on another machine than `piquelctl`.
  Press Ctrl-C, then run it again with `--dashboard`, or run `piquelctl`
  where you browse. GitHub created no app until you selected
  **Create GitHub App** there.
- **GitHub sends you to an address that doesn't open.** It is the daemon's
  [public URL](../reference/configuration-settings.md#authpublic_url). Set it
  to the address you open the dashboard at, and connect again.
- **`github show` or the card says push delivery is `Off`.** The app gives
  repository access only. [Turn push delivery on](#turn-push-delivery-on-or-off):
  you keep the app and its installations.
- **`github check` says `Push events: not sent to example`.** The app isn't
  subscribed to push events. In its settings on GitHub, select **Push** under
  **Subscribe to events** and **Active** under **Webhook**, then save.
- **`github check` says the webhook delivers elsewhere.** The webhook hostname
  changed after the app was pointed at it. For a configured app, update the URL
  on GitHub. For a saved app, run `piquelctl github webhook enable` again.
- **`github webhook enable` fails with `github_webhook_hostname_missing`.**
  piqueld has no webhook hostname. [Set one](../networking/webhooks.md#set-it-up)
  first.
- **A build says `could not read Username for 'https://github.com'`.** No
  app is connected, or it isn't installed on the repository.
  [Connect the app](#connect-the-github-app) if none is, then add the
  repository under
  [the repositories it reads](#change-the-repositories-it-reads).
- **The app disappeared after a secret key recovery.** Its private key was
  encrypted with the lost key, so
  [recovery](../reference/configuration.md#recovering-from-a-lost-key)
  disconnects it. Delete it on GitHub, and connect a new one.
