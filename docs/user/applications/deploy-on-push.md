# Deploying on push

Keep an application's manifest in its Git repository, next to its code.
piqueld then reads the manifest from there each time it deploys, and can
deploy every push to a branch.

For a first deployment, [commit the manifest](#keep-the-manifest-in-the-repository)
and [deploy it once](#connect-the-application-to-the-repository).
Already deploying from Git? [Turn on polling](#deploy-every-push) or
[use GitHub push delivery](#deploy-on-push-with-a-github-webhook).

## Before you start

- Run the `piquelctl` examples on a machine where you've
  [signed in](../getting-started/first-account.md#sign-piquelctl-in).
  For a remote server, keep `PIQUELD_URL` set in this shell or use a
  [connection profile](../reference/cli.md#connection-profiles).
- The host can read the repository. For a private one, install the
  [GitHub App](github.md) on it, or give the daemon's user an SSH key; see
  [building from a private repository](git-builds.md#build-from-a-private-repository).
- Creating the application needs `apps:create`. Connecting it needs
  `apps:write` on it. Deploying it, and turning on deploying on push, need
  `apps:deploy` too; see [permissions](../accounts/permissions.md#grants).
- To deploy on push with a GitHub webhook, GitHub must reach the daemon. It
  needs [HTTP ingress with a webhook hostname](../networking/webhooks.md)
  whose DNS is public, and the [GitHub App](github.md), installed on the
  repository, with its
  [push delivery](github.md#turn-push-delivery-on-or-off) on.

## Keep the manifest in the repository

This example deploys a static website. Its repository holds an `index.html`
page and, at its root, a `Dockerfile` that serves it on port 80:

```dockerfile
FROM nginx:alpine
COPY index.html /usr/share/nginx/html/
```

Commit the application's manifest next to them, for example as
`infra/piqueld.toml`, and push it to `main`:

```toml
api_version = "piqueld.dev/v1alpha1"
kind = "Application"

[metadata]
name = "blog"

[[spec.services]]
name = "web"

[spec.services.source]
type = "git"
repository = "self"

[spec.services.source.build]
type = "docker"
dockerfile = "Dockerfile"

[spec.services.healthcheck]
type = "http"
port = 80
path = "/"
```

With `repository = "self"`, `web` builds the repository's own `Dockerfile`, at
the commit the manifest was read from. See
[building from the manifest's own repository](git-builds.md#build-from-the-manifests-own-repository).

## Connect the application to the repository

Create the application, empty, then connect it to the manifest and deploy it.
Until that first deployment, the application has no services, and its
`production` environment is not deployed: the deployment is what reads the
manifest. To connect an application you already run, skip creating it.

> **Warning:** when you connect an application you already run, its
> environments without a branch of their own start following the branch you
> give, so their next deployment deploys that branch instead of the saved
> manifest. Environments with a branch, such as one set with
> `piquelctl env branch`, keep it. Previews and promoted environments are
> unchanged.

### In the dashboard

1. Open **Applications**, select **New application**, fill in **Application
   name** with `blog`, and select **Create application**. The application
   opens, without services.

2. On its **Settings** tab, under **Repository manifest**, select
   **Connect repository**.
   Fill in **Repository** with your repository's URL, **Branch** with `main`,
   and **Manifest path** with `infra/piqueld.toml`, then select **Save
   changes**.

   ![The Repository manifest dialog for blog. Repository is https://github.com/example/blog.git, Branch is main, Manifest path is infra/piqueld.toml, and Deploy on push is Off](../../images/applications/repository-connect.png)

3. Select **Deploy to production**, at the top of the page.

### On iPhone

Open the application’s **Manifest** and select **Connect repository**.
Enter the Git URL, branch and manifest path. Leave **Commit** empty to
follow the branch, or pin a full commit hash. Keep **Deploy on push** off
for the first deployment. Tap **Review changes**, check the repository and
save. Open the environment to deploy it.

To change the URL or path later, open **Manifest repository**. **Disconnect
repository** keeps the saved configuration and stops loading it from Git.

### With piquelctl

```console
piquelctl app create blog
piquelctl app repository connect blog https://github.com/example/blog.git infra/piqueld.toml --branch main
piquelctl app deploy blog
```

Use your repository's URL instead of `https://github.com/example/blog.git`.
`--branch` is `main` by default.

### In the manifest

Apply a manifest that holds only its header, its `metadata` and
`[spec.manifest]`, then deploy it:

```toml
api_version = "piqueld.dev/v1alpha1"
kind = "Application"

[metadata]
name = "blog"

[spec.manifest]
path = "infra/piqueld.toml"

[spec.manifest.repository]
url = "https://github.com/example/blog.git"
branch = "main"
```

```console
piquelctl app apply --file bootstrap.toml
piquelctl app deploy blog
```

See [repository-backed manifests](../reference/manifest.md#repository-backed-manifests).

### What the first deployment does

The deployment reads `infra/piqueld.toml` from the latest commit of `main`,
builds `web` from that commit, and runs it:

```console
$ piquelctl app show blog
blog (app-01a16d9202157fe18b0580467224f247)

Configuration revision: 3
Sync: off
Environment: production (env-01a16d9202157fe18b0580467224f248): ready, deploys from main

Service: web
  Replicas: 1
  Source: git self (manifest repository)
```

The application is now *repository-backed*: every deployment reads the file
again. The `metadata.name` in `infra/piqueld.toml` must stay `blog`.

The repository and the path belong to the application, and the branch to
each environment. To deploy another branch to a staging environment, see
[environments](environments.md#add-an-environment).

To stop reading the manifest from Git, select **Edit repository** on the
**Settings** tab. Clear **Load configuration from Git on deploy** and
select **Save changes**, or run
`piquelctl app repository disconnect blog`. The application keeps its current
manifest. Its services with `repository = "self"` build from the repository's
URL and branch instead.

## Edit a repository-backed application

You can still edit the application. For example, to run two replicas of
`web`, select **Show** beside **Source & scaling** on the service's **Image &
process** tab. Set **Replicas** to `2` and select **Save changes**, or run:

```console
piquelctl app service replicas blog web 2
```

A notice at the top of the application's **Services**, **Networking**,
**Configuration** and **Settings** tabs then lists how the application differs
from the repository. So does `piquelctl app show`:

```text
Edited since read from the repository (reset with `app repository reset`):
  ~ services.web.replicas   1 → 2
```

Deployments of `main` deploy your edits, until a push changes
`infra/piqueld.toml`. That deployment deploys the file, which replaces your
edits. Previews, and environments that follow other branches, always deploy
the file of their own branch.

To discard your edits and save the repository's manifest again, select
**Reset to repository** on that notice, or run:

```console
piquelctl app repository reset blog
```

Add `--deploy` to also deploy it.

## Deploy another branch or commit once

To try another branch or commit in an environment without changing the
branch it follows, deploy it once. In the dashboard, select **Deploy
revision** on the environment's page. Choose **The head of a branch** and
fill in **Branch name**, or **A commit** and its full **Commit hash**, then
select **Deploy**. With `piquelctl`:

```console
piquelctl env deploy blog production --branch feat/login
piquelctl env deploy blog production --commit <full-commit-hash>
```

The deployment reads the manifest and builds from that branch or commit.
Nothing is saved: the environment's next deployment, or the next push to its
branch when it deploys on push, returns to its own branch.

## Deploy every push

Start with polling if the server can reach Git but GitHub can't reach the
server. This example opts `blog`'s only environment, `production`, into
automatic deployments. Use a test application. A push can replace the
running version without another confirmation.

Deploying on push is off by default. Turn it on for the application, then
opt in each environment that should follow its branch. Every
[preview](previews.md) follows its branch as soon as it is on.

piqueld learns about pushes by polling: it checks the repository on an
interval, between 60 and 86,400 seconds, and every 300 seconds by default.
Polling works with any Git server. With GitHub, the GitHub App's
[webhook](#deploy-on-push-with-a-github-webhook) can report each push
instead.

### In the dashboard

1. On the application's **Settings** tab, select **Edit repository**. Set
   **Deploy on push** to **Poll**, fill in **Poll interval (seconds)**
   with `120`, and select **Save changes**.

2. Open the environment, such as **production** on the application's
   **Overview** tab. On its **Settings** tab, select **Deploy on push** on its
   **Source** card.

   ![The Settings tab of blog's production environment. Its Source card builds the manifest on branch main, and Deploy on push says Not opted in, above a Deploy on push button](../../images/applications/environment-sync.png)

3. Push a small change to `index.html` on the branch that environment
   follows. After the next poll, check **Last synced** on **Source**
   against the commit you pushed. Check **Deployments** for the result.
   If nothing starts, check the [sync status](#troubleshooting) before
   pushing again.

To stop automatic deployments for this environment, return to **Source**
and select **Stop deploying on push**. If the manifest controls the source,
[change it there](environments.md#declare-environments-in-the-manifest).
Setting **Deploy on push** to **Off** on the application stops automatic
deployments for all its environments and previews.

### On iPhone

1. Open **Manifest** → **Manifest repository**. Under **Deploy on push**,
   select **Poll** and enter the interval in seconds, or select **GitHub App
   webhook** after [setting up push delivery](github.md#turn-push-delivery-on-or-off).
2. Tap **Review changes** and save. Previews and opted-in environments can
   start deploying immediately. Select **Off** and save to stop them.
3. To opt in a branch, open **Environments** → **Application settings**,
   select the environment and tap **Enable sync**. **Disable sync** opts it
   back out.

### With piquelctl

1. Turn polling on, every two minutes:

   ```console
   piquelctl app repository sync blog poll --interval 120
   ```

2. Opt the environment in:

   ```console
   $ piquelctl env sync blog production on
   Environment production (env-01a16d9202157fe18b0580467224f248), deploys from branch main, opted into sync.
   ```

`app repository connect` takes the same `--sync` and `--interval` options, to
connect the application and turn it on at once.

### In the manifest

An environment the manifest
[declares](environments.md#declare-environments-in-the-manifest) opts in with
`sync = true` in its block.

To turn deploying on push on for the application as you connect it, set
`sync` in the `[spec.manifest]` of the
[bootstrap manifest](#in-the-manifest):

```toml
[spec.manifest]
path = "infra/piqueld.toml"
sync = { mode = "poll", interval_seconds = 120 }

[spec.manifest.repository]
url = "https://github.com/example/blog.git"
branch = "main"
```

> **Warning:** `piquelctl app apply` replaces the whole saved manifest. On an
> application already connected to the repository, deployments of the
> connection's branch then run the bootstrap manifest, with no services, until a push changes the
> repository's file or you run `piquelctl app repository reset`. To turn
> deploying on push on for an existing application, use
> [`app repository sync`](../reference/cli-commands.md#piquelctl-app-repository-sync)
> instead, as [with piquelctl](#with-piquelctl-1) shows.

piqueld ignores `[spec.manifest]` in the file it fetches from the repository.

### How it deploys

Once on, each environment that opted in deploys its branch's latest commit
whenever the branch moves past the commit it last deployed. An environment
pinned to a commit doesn't follow pushes. It starts following after its first
deployment. A push during a
deployment waits for it to finish, then the latest commit deploys, so commits
pushed in between, or between two polls, don't deploy on their own. A
deployment that fails is not retried until the next push. A
[stopped](environments.md#stop-an-environment) environment doesn't follow
pushes: once started, it deploys the latest commit it missed. When the daemon
starts, it checks the repository once, in case it missed pushes while it was
stopped.

## Deploy on push with a GitHub webhook

With a webhook, the [GitHub App](github.md) tells piqueld about each push to
the repositories it is installed on, so pushes deploy within seconds. piqueld
then lists the repository's branches itself: a delivery can't choose what
deploys. There is nothing to set up in the repository's own settings.

The application's repository must be its HTTPS URL, such as
`https://github.com/example/blog.git`: piqueld matches a push to the
applications that read the repository by that URL.

### In the dashboard

1. Check that the GitHub App is connected, and reports pushes, on the
   **GitHub** card of the **Settings** page, as in
   [connecting GitHub](github.md#check-that-it-works). Install it on the
   repository with **Choose repositories** if it isn't yet.

2. On the application's **Settings** tab, select **Edit repository**. Set
   **Deploy on push** to **GitHub App webhook**, and select **Save changes**.
   The card shows the connected GitHub App with links to **Choose
   repositories** and **Settings**.

   ![The Settings tab of blog: Deploy on push is set to GitHub App webhook, and the Repository manifest card shows the active GitHub App piqueld-a1b2c3d4 with links to Choose repositories and Settings](../../images/applications/repository-webhook.png)

3. Opt the environment in on its **Settings** tab, if you haven't yet, as in
   [deploying every push](#in-the-dashboard-1).

### With piquelctl

1. Check that the GitHub App reports pushes:

   ```console
   $ piquelctl github check
   Repository access: example: selected repositories
   Webhook: https://hooks.example.com/hooks/github, which is piqueld's
   Latest delivery: push at 2026-12-10T09:42:13Z: 204 OK
   ```

   Install it on the repository at the `Install` address
   `piquelctl github show` prints, if it isn't yet. If the webhook is off,
   [turn push delivery on](github.md#turn-push-delivery-on-or-off).

2. Switch the application to webhooks:

   ```console
   piquelctl app repository sync blog webhook
   ```

3. Opt the environment in, if you haven't yet:

   ```console
   piquelctl env sync blog production on
   ```

## Check that it works

Push a commit to `main`, then open the environment. Its **Source** card says
**Following** under **Deploy on push**, and **Last synced** is the commit its
last deployment found on `main`. **Last sync check**, on the application's
**Settings** tab, says when piqueld last listed the repository's branches, or
why it couldn't.

With `piquelctl`:

```console
$ piquelctl env show blog production
production of blog (env-01a16d9202157fe18b0580467224f248)

Intent: ready
Runtime: ready (observed just now)
Source: main
Sync: following, last synced 44928efc5d3229a7b6a918182df49a32afc18a3e
Release: rel-01a16d9438b27093811074404283fef8
Visibility: public; each route keeps its own visibility
Configuration revision: 6
Resolved revision: 6
```

`following` means pushes deploy it, and `last synced` is the commit its last
deployment found on `main`. `piquelctl app show blog` also prints
`Last sync check: succeeded`, or the error of the last check.

Each deployment that follows a push records a `branch_synced` event, such as
`branch main moved to 44928ef…`, requested by `sync:poll` or `sync:webhook`.
They are on the application's **Events** tab, and in `piquelctl event`.

With a webhook, the GitHub App's **Recent Deliveries**, under **Advanced** in
its settings on GitHub, shows each delivery and piqueld's response: `204`
when it was accepted.

## Troubleshooting

- **A push deploys nothing.** The environment's **Source** card says why
  under **Deploy on push**, and so does the `Sync` line of
  `piquelctl env show`: `off` when the application doesn't deploy on push,
  `off (not opted in)` when the environment isn't opted in,
  `off (pinned)` when it deploys a pinned commit, `off (stopped)` when it is
  [stopped](environments.md#stop-an-environment), and
  `off (waiting for a deployment)` until its first deployment, or the first
  one after its branch or the repository's URL changed. A deployment that
  failed waits for the next push: deploy by hand to retry it.
- **`Last sync check` reports an error.** piqueld couldn't list the
  repository's branches. Git's error is in the daemon's log
  (`journalctl -u piqueld`). piqueld tries again after a minute, then waits
  longer each time, up to an hour. For a private repository, see
  [building from a private repository](git-builds.md#build-from-a-private-repository).
- **The deployment fails with `manifest_fetch_failed`.** piqueld couldn't
  read the repository. Git's error is in the daemon's log
  (`journalctl -u piqueld`). For a private repository, see
  [building from a private repository](git-builds.md#build-from-a-private-repository).
- **With a webhook, a push deploys nothing, yet the GitHub App's delivery
  got `204`.** The application's repository isn't the repository's
  `https://github.com/` URL, such as an SSH URL. Change it with
  `piquelctl app repository url`, or in **Repository** on the **Settings**
  tab.
- **The GitHub App's deliveries get `401`.** See
  [receiving webhooks](../networking/webhooks.md#troubleshooting).
- **The deployment fails with `manifest_not_found`.** There is no file at the
  manifest's path on that commit. Correct **Manifest path** on the
  **Settings** tab, or run
  `piquelctl app repository path blog infra/piqueld.toml`.
- **A deployment warns about `manifest_connection_ignored`.** The file's own
  `[spec.manifest]` names another repository or path. piqueld ignores it and
  keeps the application's connection. Change the connection on the
  **Settings** tab, or with `piquelctl app repository url` or
  `piquelctl app repository path`.
- **Your edits are gone.** A push changed the manifest file, and its
  deployment replaced them. Make the change in the repository instead.
- **`piquelctl app rename` fails with `repository_managed`.** The name must
  match the repository's manifest. Disconnect the application, rename it,
  and change `metadata.name` in the repository. Then connect it again, with
  the deploy-on-push mode it had:

  ```console
  piquelctl app repository connect <new-name> https://github.com/example/blog.git infra/piqueld.toml --sync poll
  ```

  Finally, reset each environment's branch with `piquelctl env branch`, and
  deploy each one.
