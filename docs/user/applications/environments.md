# Environments and promotion

An application can run several environments, such as `staging` and
`production`. Each has its own deployments, secrets, volumes and routes. This
page adds environments, gives each its own settings, and promotes what staging
runs to production without building it again.

To practice on the first application without a Git repository or a domain,
[add staging](#add-an-environment) and [promote it once](#try-a-promotion-with-hello).
If production already takes releases from staging,
[go straight to promotion](#promote-staging-to-production). To try a change
without replacing staging, [create a preview](previews.md).

## Manage environments on iPhone

From **Applications**, open the application and tap **Application settings**.
Tap **Add environment** to follow the default manifest, choose a branch
and optional commit, or take promotions from another environment. Saving
doesn't deploy it. Tap an existing environment to rename it, change its
source, manage sync and telemetry access or delete it. Return a promoted
environment to **Default** before selecting a branch. Change declared
sources in the manifest.

Under **Deployment settings**, choose **Private** to restrict all routes
to the tailnet or **Per route** to use each route’s visibility. Choose
**Automatic** rollback to restore the previous successful deployment on a
failed rollout, **Manual** to wait for an operator or **Default** to follow
the environment type. Save each change separately. Deploy to apply it.
For promoted environments, promote a new release containing the change.

**Renaming an environment deletes and recreates it.** Its secrets and
history are lost, its volumes detach and you must deploy it again.

Check all names before deleting the application. This removes its
environments and previews. Environment volumes detach, but preview
volumes and their data are permanently removed.

## Before you start

- You have an application, such as `hello` from
  [deploying your first application](../getting-started/first-app.md). If you
  deleted it at the end of that page, create it again.
- For the terminal examples only, use a machine where you've
  [signed in to piquelctl](../getting-started/first-account.md#sign-piquelctl-in).
  For a remote server, keep `PIQUELD_URL` set in this shell or use a
  [connection profile](../reference/cli.md#connection-profiles).
- For an environment to follow its own branch, or to deploy on push, the
  application reads its manifest from Git. See
  [deploying on push](deploy-on-push.md).
- Adding environments needs `apps:write` on the application, deploying,
  promoting, stopping or starting them `apps:deploy`, and deleting them
  `apps:delete`. Creating the
  application in [Set up staging and production](#set-up-staging-and-production)
  needs `apps:create`; see [permissions](../accounts/permissions.md#grants).
- In that section, staging is private: it needs piqueld to serve
  [private routes](../networking/private-routes.md), and you
  test it from a device on your tailnet.

## Add an environment

To add a `staging` environment to `hello` in the dashboard, open the
application's **Overview** tab and select **New environment**, under
**Environments**. Fill in **Environment name**, then select **Create
environment**. The environment's page opens: select **Deploy** to deploy it.
On the application's **Overview** tab, each environment's row also has its own
**Deploy** button, and selecting the row opens its page.

With `piquelctl`:

```console
$ piquelctl env create hello staging
Environment staging (env-01a16d902a9e7fa2a37914ff1fd0a3d6), deploys from the saved manifest.
$ piquelctl env deploy hello staging
```

In the manifest, [declare it](#declare-environments-in-the-manifest).

Both environments now run the application's manifest:

```console
$ piquelctl env list hello
NAME        STATE  SOURCE  RESOLVED  ID
production  ready  saved   2         env-01a16d8f99567681ada904f809903067
staging     ready  saved   2         env-01a16d902a9e7fa2a37914ff1fd0a3d6
```

`env` commands take the application, then the environment. Commands that act
on an application's only environment, such as `piquelctl app deploy hello`,
now fail and list the environments to choose from.

When the application reads its manifest from Git, each environment follows
its own branch. In the dashboard, **New environment** then also asks for its
**Branch**. `env create` takes `--branch`, by default the branch the
connection names, and with it `--commit` pins one commit. `env branch`
changes the branch later, as does **Branch** on the **Source** card of the
environment's **Settings** tab. The environment's next deployment reads the new
branch:

```console
piquelctl env create blog qa --branch develop
piquelctl env branch blog qa release
```

## Declare environments in the manifest

A manifest can list the application's environments, each in its own block:

```toml
[spec.environments.staging]

[spec.environments.production]
```

The manifest then decides which environments exist. Saving it, or deploying
it from the repository, creates the environments it declares that don't
exist yet, without deploying them. `piquelctl app plan` lists them before you
save a manifest file.

A declared environment can't be created or deleted with `piquelctl env` or
the dashboard: change the manifest instead. [Renaming](#rename-an-environment)
one there moves its block to the new name.

Removing a block deletes its environment when you save the manifest, after
you confirm, as long as the manifest keeps at least one block. Deleting it
removes its services, secrets, including generated ones, and deployment
history. Its volumes are
[detached](volumes-and-files.md#what-happens-to-volume-data), with their data.

1. Remove the environment's block from the manifest.
2. Check what saving it changes. `app plan` lists the environment the save
   deletes with a `-`:

   ```console
   $ piquelctl app plan --file blog.toml
   Environments:
     - qa   block removed; deleted once the save confirms it
   ```

3. Save the manifest. `app apply` names the environments it deletes and asks
   you to confirm; `--yes` confirms without asking:

   ```console
   piquelctl app apply --file blog.toml
   ```

Deleting environments this way needs `apps:delete`. A save only deletes an
environment whose block the saved manifest has. An environment it doesn't
declare, such as one created with `env create`, keeps running, and `app plan`
marks it with a `!`. A manifest with no blocks left only stops declaring
environments: saving it deletes none of them.

A push to the manifest's branch never deletes an environment: one whose block
it removes keeps running, and `piquelctl app show` and the application's
**Overview** tab list it as no longer declared. Delete it with
[`piquelctl env delete`](#delete-an-environment) or the dashboard.

When a push renames a block, the old environment keeps its route hostnames
until it is deleted. If both render the same hostname, delete the old
environment before you deploy the new one: deploying it first fails with
`hostname_conflict`, which names the old environment and suggests `env
delete`. Saving a manifest that renames such a block fails the same way unless
the save confirms the old environment's deletion.

A block also sets where its environment deploys from:

| Setting | Effect |
| --- | --- |
| `branch`, `commit` | The branch it follows, or the commit it deploys |
| `sync` | Whether pushes to its branch [deploy it](deploy-on-push.md#deploy-every-push) |
| `promote_from` | The environment it [receives releases from](#promote-releases), instead of building |
| `visibility` | `private` [keeps all its routes on your tailnet](#keep-an-environment-on-your-tailnet) |
| `variables` | Its [own values](#give-each-environment-its-own-values) |

[Manifest settings](../reference/manifest-settings.md#specenvironmentsenvironment-table)
describes each one. When a block sets where its environment deploys from,
the environment's **Source** card in the dashboard says so, and can't change
it:

![The Settings tab of production, promoted from staging. Its Source card says that it receives releases promoted from staging and never builds, and that the manifest sets its source in spec.environments.production](../../images/applications/environment-source.png)

## Give each environment its own values

Values that differ between environments, such as a hostname or a number of
replicas, come from variables. Declare a default, override it for an
environment, and use it as `${{ vars.<name> }}`. Here, production runs three
replicas of `web`, and staging one.

### In the dashboard

1. On the application's **Configuration** tab, under **Variables**, which has
   a row per variable and a column per environment, select **Add variable**.
   Fill in **Name** with
   `web_replicas`, **Default** with `1`, and the **production** column with
   `3`, then select **Save changes**.
2. On `web`'s **Image & process** tab, select **Show** beside **Source &
   scaling**. Set
   **Replicas** to `${{ vars.web_replicas }}`, and select **Save changes**.
3. Deploy each environment, from its row on the application's **Overview**
   tab.

### With piquelctl

```console
piquelctl app variable set hello web_replicas 1
piquelctl app variable set hello web_replicas 3 --env production
piquelctl app service replicas hello web '${{ vars.web_replicas }}'
piquelctl env deploy hello staging
piquelctl env deploy hello production
```

In the dashboard or with `piquelctl`, when the manifest doesn't declare
environments yet, setting a value for one environment adds a block for every
existing environment, which
[declares](#declare-environments-in-the-manifest) them all. From then on,
deleting them fails with `environment_declared`, and
[renaming](#rename-an-environment) one moves its block.

### From the manifest

1. Add these blocks to the end of `hello.toml`:

   ```toml
   [spec.variables]
   web_replicas = 1

   [spec.environments.staging]

   [spec.environments.production.variables]
   web_replicas = 3
   ```

   A `[spec.environments.<name>]` block, even an empty one, declares its
   environment, so the manifest lists both. An environment may also set a
   variable that has no default, such as its hostname.

2. Make `web` use the variable, in its existing `[[spec.services]]` entry:

   ```diff
    [[spec.services]]
    name = "web"
   -replicas = 2
   +replicas = "${{ vars.web_replicas }}"
   ```

   Production runs three replicas, and staging one.

3. Check what production would run:

   ```console
   $ piquelctl app plan --file hello.toml --env production
   Application: app-01a16d8f99567681ada904f809903066

   Changes:
     ~ services.web.replicas   2 → 3

   Actions: 1 total · 0 runtime mutations · 0 destructive · 0 blocking
     Network, volume, and service changes are not listed yet: the deployment plans them once it has resolved the sources. Source resolution and declared jobs are listed.
      1. Resolve image web
         no risk · resolution required

   Variables:
     app.name = hello
     deployment.id = preview
     env.name = production
     env.slug = production
     vars.web_replicas = 3

   Rollout:
     web: start-first (derived) · monitor 30s
   ```

   The plan shows the values production renders. Its actions stop at
   resolving the image: the deployment plans the scaling once it knows the
   image. piqueld sets system
   variables, such as `env.name` and `app.name`, itself. The
   [manifest reference](../reference/manifest.md#variables) lists them, and
   the settings that accept variables.

4. Save the manifest:

   ```console
   piquelctl app apply --file hello.toml
   ```

5. Deploy each environment:

   ```console
   piquelctl env deploy hello staging
   piquelctl env deploy hello production
   ```

## Keep an environment on your tailnet

To keep an environment's routes on your tailnet, whatever each route says,
set its visibility to private:

- **In the dashboard,** set **Route visibility** to **Private: every route
  is tailnet-only** on the **Visibility** card of the environment's
  **Settings** tab, and select **Save visibility**.
- **With `piquelctl`,** run `piquelctl env visibility hello staging private`.
- **In the manifest,** set `visibility = "private"` in the environment's
  `[spec.environments.<name>]` block.

Deploy the environment to apply it. A promoted environment gets its
visibility from the release it receives instead: promote a release that
staging deployed after the change. When the manifest doesn't declare
environments yet, setting a visibility in the dashboard or with `piquelctl`
declares them all, as setting a variable's value for one environment does.

`piquelctl env show hello staging` prints the visibility the environment
deploys with, on its `Visibility` line.

## Promote releases

Once a deployment of an environment has built or pulled its images, piqueld
records a release: the manifest it deployed and its exact images. A promoted
environment never builds. It receives the release another environment runs,
so production runs exactly the images you tested on staging. When its rollout
fails, it [rolls back](restore.md#roll-back-failed-rollouts-automatically) to
its last successful deployment unless you choose otherwise.

### Set up staging and production

This section creates a new application, `blog`, that builds on staging from
every push to `main`, and promotes to production.

If you created `blog` while following [deploying on push](deploy-on-push.md),
delete it first. This removes its containers and history:

```console
piquelctl app delete blog
```

1. Commit the manifest to the application's repository as
   `infra/piqueld.toml`, and push it to `main`:

   ```toml
   api_version = "piqueld.dev/v1alpha1"
   kind = "Application"

   [metadata]
   name = "blog"

   [spec.environments.staging]
   sync = true
   visibility = "private"

   [spec.environments.staging.variables]
   domain = "staging.blog.example.com"

   [spec.environments.production]
   promote_from = "staging"

   [spec.environments.production.variables]
   domain = "blog.example.com"

   [[spec.services]]
   name = "web"

   [spec.services.source]
   type = "git"
   repository = "self"

   [spec.services.source.build]
   type = "docker"
   dockerfile = "Dockerfile"

   # A runtime setting, not a build argument, so staging's image suits production.
   [spec.services.environment]
   ORIGIN = "https://${{ vars.domain }}"

   [spec.services.healthcheck]
   type = "http"
   port = 80
   path = "/"

   [[spec.routes]]
   name = "web"
   hostname = "${{ vars.domain }}"
   service = "web"
   port = 80
   visibility = "public"
   ```

   - `staging` follows `main` and deploys every push to it.
   - `production` only receives releases promoted from `staging`.
   - Each environment serves its own hostname, through the `domain`
     variable. Staging's route stays on your tailnet.

2. Create `blog` and connect it to the repository, as in
   [deploying on push](deploy-on-push.md#connect-the-application-to-the-repository),
   and turn on deploying on push, polling every 120 seconds: set **Deploy on
   push** on the **Settings** tab, or add `--sync poll --interval 120` to
   `piquelctl app repository connect`. Don't deploy it yet: its only
   environment, production, will be promoted.

3. Add the `staging` environment, and deploy it. In the dashboard, select
   **New environment** on the **Overview** tab, fill in **Environment
   name** with `staging` and **Branch** with `main`, and select **Create
   environment**, then **Deploy** on staging's page. With `piquelctl`:

   ```console
   piquelctl env create blog staging
   piquelctl env deploy blog staging
   ```

Staging's deployment reads the manifest, which declares both environments.
Production now receives releases promoted from staging, and waits for its
first promotion:

```console
$ piquelctl env list blog
NAME        STATE         SOURCE                 RESOLVED  ID
production  not_deployed  promoted from staging  none      env-01a16d95dab27100a7df0f7acf4d907c
staging     ready         main                   1         env-01a16d95dac072e2beee6b3df0553b0c
```

### Promote staging to production

1. On staging's **Overview**, note **Release** under **Runtime status**.
   Test the staging site from a device on your tailnet. Check **Release**
   again. If it changed during the test, start over with the new release.
2. On the application's **Overview**, find **production** and select
   **Promote from staging**. You can also start from staging's **Promote**
   menu and choose the same destination.
3. In the plan, match **Release** to the one you tested. Expand **Variable
   values** to check the production hostname. If staging has moved, cancel and
   [choose the tested release](#deploy-an-earlier-release).
4. Select **Promote release**. When the deployment finishes, open
   production's **Overview** and check **Release** against the ID you noted.
   Visit the production URL and repeat your check there.

![The Overview tab of blog: production, promoted from staging, has a "Promote from staging" button, and staging, which follows branch main, has a "Deploy" button](../../images/applications/environments.png)

With `piquelctl`:

1. Run `piquelctl env history blog staging` and note the current successful
   deployment's `operation-…` ID before testing. Use that ID in both commands
   below. If staging moves, the promotion will stop.

   ```console
   piquelctl env promote blog production --deployment operation-01a16d95dac676919a2e9efe0dc3299b --plan
   ```

   The plan lists how production would change, the release and where it
   comes from, and the values it renders there. `…` marks the lines left out
   here:

   ```text
   Application: app-01a16d95dab27100a7df0f7acf4d907b

   Changes:
     + manifest   path: infra/piqueld.toml, repository: branch: main, url: https://github.com/example/blog.git, sync: interval seconds: 120, mode: poll
     + routes.blog.example.com   name: web, port: 80, service: web, visibility: public
     …

   Actions: 3 total · 2 runtime mutations · 0 destructive · 0 blocking
     …

   Release:
   rel-01a16d95e1627d5191c37f6cf0e8a041  commit 16139dfe6e37dc5f6a12c04c24629136d4c4e289  created 2026-10-24 11:05:01Z
     Images: all present
     web: sha256:c0dcd0655ca8b48797f2ba02f1e323d17d12b04b18bf7a9f82c27849475d4fc4 (built from https://github.com/example/blog.git (16139dfe6e37dc5f6a12c04c24629136d4c4e289) at 16139dfe6e37dc5f6a12c04c24629136d4c4e289)
     Origin: promoted from staging's deployment operation-01a16d95dac676919a2e9efe0dc3299b

   Variables:
     …
     env.name = production
     …
     vars.domain = blog.example.com
   …
   ```

2. Promote it:

   ```console
   $ piquelctl env promote blog production --deployment operation-01a16d95dac676919a2e9efe0dc3299b
   Promoting release rel-01a16d95e1627d5191c37f6cf0e8a041 into environment production: promoted from staging's deployment operation-01a16d95dac676919a2e9efe0dc3299b, deployment operation-01a16d964c787761b0128e7898e78122.
   Operation: operation-01a16d964c787761b0128e7898e78122
     State: succeeded
     Environment: env-01a16d95dab27100a7df0f7acf4d907c
     Phase: routing
   ```

   After you confirm, production deploys the release staging runs, rendered
   with production's variables, and the command waits until it's done.

Promotion never happens on its own: pushes to `main` only redeploy staging.
Promote again whenever staging runs something you want in production.

Only staging's current deployment can be promoted, once it succeeded and runs
healthy. To promote exactly the deployment you tested, pass its ID with
`--deployment`. If staging deploys again in the meantime, the promotion then
fails rather than promoting the newer deployment.

### Deploy an earlier release

The application's **Releases** tab lists its releases, newest first, with the
environments they were promoted to. So does `piquelctl app releases blog`:

```text
rel-01a16d95e1627d5191c37f6cf0e8a041  commit 16139dfe6e37dc5f6a12c04c24629136d4c4e289  created 2026-10-24 11:05:01Z
  Images: all present
  web: sha256:c0dcd0655ca8b48797f2ba02f1e323d17d12b04b18bf7a9f82c27849475d4fc4 (built from https://github.com/example/blog.git (16139dfe6e37dc5f6a12c04c24629136d4c4e289) at 16139dfe6e37dc5f6a12c04c24629136d4c4e289)
  Deployed to: production as operation-01a16d964c787761b0128e7898e78122, promoted from staging's deployment operation-01a16d95dac676919a2e9efe0dc3299b
```

On iPhone, tap the application name in **Applications**, then **Releases**.
Tap a release to check its service images, commits and destinations.
**Pull by digest** means piqueld needs to fetch an image again. **Unknown**
means the daemon couldn't check availability. Tap a promotion or restore
to open that deployment if the environment still exists. Use **Older releases**
to go back another page.

For a promoted environment, tap **Review for** and its name on the
expanded release. Check the release ID, image availability, changes and
new volumes. With `apps:deploy`, tap **Deploy release** and confirm. This
uses the destination's settings and secrets and can run jobs again.

On the dashboard, expand the release on the **Releases** tab, and
select **Deploy to production**. Review the plan, then select **Deploy
release**. With `piquelctl`, deploy it to the promoted
environment by ID:

```console
piquelctl env promote blog production --release <release-id>
```

Images from a registry are pulled again. Images piqueld built can only be
deployed while it keeps them: what each environment runs, and its last three
successful deployments.
[`images.keep_deployments`](../reference/daemon-settings.md#imageskeep_deployments),
in the daemon's configuration, changes that number. With a [build
machine](../reference/configuration.md#build-machine), images it built are
pulled again from the build registry, which keeps those of each environment's last
[`images.registry_keep_deployments`](../reference/daemon-settings.md#imagesregistry_keep_deployments)
successful deployments, 10 by default.

To return any environment to a deployment exactly as it ran, with the
variables and secrets it had, [restore it](restore.md) instead.

### Keep builds the same in every environment

A release's images are built once, on staging. So every setting that goes
into a build must be the same in production: the image, the Dockerfile and
context, the build arguments and the target. A build argument that uses a
variable, such as `GREETING = "Hello from ${{ vars.domain }}"`, stops the
promotion:

```text
web.source.build.args.GREETING: renders differently in this environment than in the release, whose images were built from it (release_incompatible)
```

Pass such values to the running service instead, in `environment`, as
`ORIGIN` is above.

### Promote without declaring environments

An environment the manifest doesn't declare can be made promoted in the
dashboard or with `piquelctl`. Neither deploys anything.

In the dashboard, choose the source in **Promote from** when you create the
environment. For an existing one, open its **Settings** tab, set **Deploys** on
its **Source** card to **Releases promoted from staging**, and select **Save
source**. **Builds its own source** makes it build again.

With `piquelctl`, create a promoted environment, convert an existing one, or
make it build its own source again:

```console
piquelctl env create blog production --promote-from staging
piquelctl env source blog production --promote-from staging
piquelctl env source blog production --tracking
```

## Try a promotion with hello

Use the `hello` example after you've [added staging](#add-an-environment).
Both environments should be ready and use the saved manifest. You need
no public route for this exercise.

### In the dashboard

1. Open **staging** → **Overview**. Check **Observed services** and note
   **Release** under **Runtime status**.
2. Open **production** → **Settings** → **Source**. Set **Deploys** to
   **Releases promoted from staging** and select **Save source**.
3. Return to **hello** → **Overview**. Beside **production**, select
   **Promote from staging**. Match the release to the one you noted and
   select **Promote release**.

### With piquelctl

Run `piquelctl env history hello staging` on your signed-in machine. Replace
`<deployment-id>` in both commands below with the current successful
deployment's `operation-…` ID. Review the planned release before confirming.

```console
piquelctl env source hello production --promote-from staging
piquelctl env promote hello production --deployment <deployment-id> --plan
piquelctl env promote hello production --deployment <deployment-id>
piquelctl env history hello production
```

## Check and undo the exercise

Open the newest deployment on production's **Deployments** tab, or read
its entry in `piquelctl env history hello production`. Check the origin
for staging's deployment ID. Both environments may already have had the
same release ID before you promoted it.

To let production deploy its own changes again, choose **Builds its own
source** and **Save source** on its **Source** card, or run
`piquelctl env source hello production --tracking`. This leaves the running
release in place. You can now [delete staging](#delete-an-environment).

If you want to delete the entire example instead, check both environments
belong to the exercise. With more than one environment, the CLI requires
every name even with `--yes`.

```console
piquelctl app delete hello --environments production,staging
```

## Rename an environment

Renaming an environment deletes it and creates it again under the new name.
Warning: the environment's services, secrets, including generated ones, and
deployment history are deleted, and you can't get them back. Its volumes are
[detached](volumes-and-files.md#what-happens-to-volume-data), with their data.

The new environment deploys from the same source, and follows pushes when the
old one did, unless its block sets another source. It starts without a
deployment: deploy it next. It takes over the old one's route hostnames, which
the old one stops serving. It has none of the old one's releases, nor its
[telemetry](../operations/telemetry.md) grant, and stored secrets that list
environments don't list it.

To keep the old one's data,
[attach its volumes](volumes-and-files.md#attach-a-detached-volume) to the new
environment before you deploy it. The volumes are detached once the old
environment's deletion finishes; until then, attaching one fails with
`volume_attached`.

- **In the dashboard**, open the environment's **Settings** tab. In its
  **Environment** card, change **Environment name**, select **Rename
  environment**, then confirm. The dashboard opens the new environment's page.
- **With `piquelctl`**, use
  [`env rename`](../reference/cli-commands.md#piquelctl-env-rename), then
  confirm:

  ```console
  piquelctl env rename hello staging qa
  ```

Renaming needs `apps:write` and `apps:delete`. It fails with
`promotion_source_in_use` while another environment promotes from the
environment, with `environment_declared` when the manifest declares the new
name, and with `application_name_collision` while an environment with the new
name is still being deleted.

### Rename a declared environment

When the saved manifest declares the environment, renaming it in the
dashboard or with `env rename` also moves its `[spec.environments.<name>]`
block to the new name, so the manifest declares the new environment.

Renaming the block in the manifest yourself does the same once you save it:
saving creates the new environment and, once you confirm, deletes the old one,
as [removing a block](#declare-environments-in-the-manifest) does.

When the application reads its manifest from a repository, rename the block
there. The dashboard and `env rename` refuse to rename a declared environment
of such an application with `environment_declared`, since the next push would
declare the old name again. A push never deletes the old environment:

1. Rename the block in the repository's manifest, and push it. The push
   creates the new environment.
2. Delete the old environment with
   [`piquelctl env delete`](#delete-an-environment) or the dashboard's
   **Delete environment**.
3. Deploy the new environment.

Delete the old environment before you deploy the new one. Until it is
deleted, it keeps its route hostnames, and deploying the new one fails with
`hostname_conflict` when both render the same hostname.

## Stop an environment

Stop an environment you don't need for a while, such as staging between
tests. Its routes stop being served and its services stop, but it keeps its
configuration, volumes and secrets, and its hostnames stay reserved for it.

In the dashboard, select **Stop** on the environment's page, and confirm. Its
health then shows **Stopped**, on its page and on the application's
**Overview** tab.
**Start**, in the same place, runs it again. With `piquelctl`:

```console
piquelctl env stop hello staging
piquelctl env start hello staging
```

`env stop` waits until the services have stopped, and `env start` until they
run again. For an application with a single environment, `piquelctl app stop
hello` and `piquelctl app start hello` do the same.

On iPhone, open a deployed environment with `apps:deploy` access.
Tap **Environment actions**, then **Stop environment** or **Start
environment**. Check the profile,
account, application, environment and saved revision before confirming.
A stop interrupts traffic. Starting can run jobs again. After acceptance,
check **Runtime** to see how many replicas are healthy. If confirmation
is lost, refresh the environment before deciding whether to try again.
The sample installation shows the confirmation without sending a change.

A stopped environment stays stopped until you start it, deploy it, promote
into it, reconcile it, as `piquelctl env reconcile` does, or
[restore](restore.md) one of its deployments that succeeded: each of those
starts it again. If a conflict blocked a deployment before rollout, stopping
the environment also stops the services its jobs needed. The deployment
waits for you to start the environment even after you clear the conflict.

Pushes don't deploy it meanwhile. Starting or reconciling it deploys the
latest commit of its branch that it missed, if it
[deploys on push](deploy-on-push.md#deploy-every-push). Previews can't be
stopped: [delete them](previews.md#delete-a-preview) instead.

## Delete an environment

Deleting an environment removes its services, secrets and deployment
history. Its volumes are [detached](volumes-and-files.md#what-happens-to-volume-data),
with their data. If the manifest declares the environment, remove its block
and [save the manifest](#declare-environments-in-the-manifest) instead.

In the dashboard, select **Delete environment**, at the bottom of the
environment's **Settings** tab. With `piquelctl`:

```console
piquelctl env delete hello staging
```

## Check that it works

The application's **Overview** tab lists each environment with its state
and source. With `piquelctl`:

```console
$ piquelctl env list blog
NAME        STATE  SOURCE                 RESOLVED  ID
production  ready  promoted from staging  1         env-01a16d95dab27100a7df0f7acf4d907c
staging     ready  main                   1         env-01a16d95dac072e2beee6b3df0553b0c
```

`piquelctl env show blog production` also prints the release the
environment runs, its variables and its URLs.

## Troubleshooting

- **A command says `environment required`.** The application has several
  environments. Use the `env` command and name one, such as
  `piquelctl env deploy hello staging`.
- **It fails with `environment_declared`.** The manifest declares that
  environment, so it decides whether it exists and where it deploys from.
  Change its `[spec.environments.<name>]` block instead.
- **It fails with `environment_unknown`.** No environment has that name, and
  editing with `piquelctl` or the dashboard never creates one. Check the
  name, or declare the environment and apply the manifest.
- **Planning or deploying fails with `variable_value_missing`.** The
  environment has no value for a variable the manifest uses. Set one for it,
  or a default.
- **Deploying fails with `environment_promoted`.** A promoted environment
  never builds: promote it with `piquelctl env promote`.
- **Promoting fails with `promotion_source_not_ready`.** The source's current
  deployment failed, or one of its services isn't healthy right now. Fix the
  source first.
- **Promoting fails with `promotion_source_changed`.** The source deployed
  again since you reviewed it. Plan the promotion again.
- **Promoting fails with `release_incompatible`.** A build setting renders
  differently in the target environment. See
  [keeping builds the same](#keep-builds-the-same-in-every-environment).
- **Promoting fails with `image_unavailable`.** piqueld removed the release's
  images. Promote a newer release.
- **Promoting fails with `secrets_unavailable`.** The release mounts secrets
  the target environment doesn't have or may not use. The error lists each
  one.
- **Deleting fails with `promotion_source_in_use`.** Other environments
  promote from it. Point them at another source first.
- **Deploying fails with `hostname_conflict`.** Two environments render the
  same route hostname. Give each its own value, through a variable. When the
  other environment is one the manifest no longer declares, such as the old
  name of a block a push renamed, delete it with `piquelctl env delete`, then
  deploy again.
