# Configuring services

A service is one container image that piqueld runs as one or more replicas.
This page sets up the services of a small application, `notes`: a PostgreSQL
database, and an nginx web server that starts once the database is ready.

## Before you start

- You've [deployed your first application](../getting-started/first-app.md),
  so you know how to create an application and add services to it.
- For CLI examples, use a machine where you've
  [signed in to piquelctl](../getting-started/first-account.md#sign-piquelctl-in).
- Creating `notes` needs the `apps:create`
  [permission](../accounts/permissions.md#grants). Editing it needs
  `apps:write` on it, and deploying it `apps:deploy`.

On iPhone, open **Applications**, tap the application name, then
**Manifest**. Check the saved revision, source, service images and replica
counts, health checks, dependencies, jobs, routes and volumes. You need
`apps:read`. A saved change may still be waiting for deployment.
[Open **Runtime**](../operations/history.md#inspect-a-deployment-on-iphone)
in an environment to compare its running services.

For the complete manifest, tap **Edit TOML** with `apps:write`. To start
from an example instead, tap **New application** in **Applications**
with `apps:create`. Edit the TOML, tap **Check manifest**, review the
fields, environments and diagnostics, then **Save without deploying**.
For one environment the comparison uses its last deployment. With several,
choose the saved manifest or an environment before checking. This changes
the comparison only. The save still updates the shared manifest.

Removing a block offers **Save and keep environments**. They keep running
outside the manifest. With `apps:delete` you can instead select **Save and
delete removed environments**. Check the names carefully. This deletes
their services, secrets and deployment history and detaches their volumes.

Sync and environment settings can take effect when saved. Leave secret
values out of the file. Leaving the editor discards the draft. If another
person saves first, copy your changes and reopen the editor.

With `apps:write`, tap a service under **Manifest**. In **Edit**, choose
replicas (1–100), an image, **Resource limits** or **Rollout**. Git builds
keep their source. Use **Edit TOML** for templated fields. Clear a limit
to remove it. Choose **Default** for the derived rollout order or clear
the monitor window to restore 30 seconds. Enter memory in MiB unless
the saved value needs exact bytes. Check the unit beside the field.

Tap **Review change**, check the old and new values, then **Save**. This changes the shared manifest. A later Git
update can replace the edit. To apply it, open the target environment and
tap **Environment actions** → **Deploy saved revision** with `apps:deploy`. To undo the edit, save
the previous value and redeploy wherever needed.

## Set it up

`notes` has two services:

- `db` runs PostgreSQL. Its password is a secret piqueld generates; see
  [secrets and variables](secrets-and-variables.md).
- `web` runs two replicas of nginx, and starts once `db` is healthy.

Each has a health check, which tells piqueld when it is ready.

> **Warning:** here, `db` keeps its data in its container. A deployment that
> changes `db` replaces its container, and the data with it. Before you store
> anything, give it a volume, as [volumes and files](volumes-and-files.md)
> shows.

### In the dashboard or with piquelctl

Create `notes` and add `db` and `web` to it, as in
[deploying your first application](../getting-started/first-app.md#create-and-deploy-it),
with the images `postgres:17-alpine` and `nginx:alpine`. Then set each service's
settings as the sections below describe.

In the dashboard, open the application's **Services** tab, then the service.
Its page spreads its settings over four tabs, **Image & process**,
**Configuration**, **Rollout** and **Security**, with a card for each group of
settings, then a **Logs** tab with its output. Each group shows its saved
values in brief. Select **Show** to open its fields. **Hide** keeps your
draft and marks the group **Unsaved edits**. **Security** holds the
container's [hardening](../reference/manifest.md#security) and the
[telemetry](../operations/telemetry.md) it receives. Once you change a field,
select **Save changes** below it.

![The web service's page, on its Rollout tab: under Health check, an HTTP check of port 80 and path /, every 10 seconds, with a 3-second timeout, no start period and 3 retries](../../images/applications/service-health-check.png)

With `piquelctl`, `piquelctl app service` has a command for each setting.

To give the database its generated password, declare it and mount it as
[generating a secret](secrets-and-variables.md#generate-a-secret) shows. Then
give `db` the [environment variables](#environment-variables) that PostgreSQL
reads: `POSTGRES_USER` and `POSTGRES_DB`, both `notes`, and
`POSTGRES_PASSWORD_FILE`, `/run/secrets/db-password`.

### From a manifest

1. Save this manifest as `notes.toml`:

   ```toml
   api_version = "piqueld.dev/v1alpha1"
   kind = "Application"

   [metadata]
   name = "notes"

   [[spec.services]]
   name = "db"

   [spec.services.source]
   type = "image"
   image = "postgres:17-alpine"

   [spec.services.environment]
   POSTGRES_USER = "notes"
   POSTGRES_DB = "notes"
   POSTGRES_PASSWORD_FILE = "/run/secrets/db-password"

   [[spec.services.secrets]]
   name = "db-password"
   target = "/run/secrets/db-password"

   [spec.services.healthcheck]
   type = "command"
   command = ["pg_isready", "-U", "notes"]
   interval_seconds = 5
   start_period_seconds = 30

   [[spec.services]]
   name = "web"
   replicas = 2
   depends_on = ["db"]

   [spec.services.source]
   type = "image"
   image = "nginx:alpine"

   [spec.services.healthcheck]
   type = "http"
   port = 80
   path = "/"

   [[spec.secrets]]
   name = "db-password"
   generate = { type = "random", bytes = 32 }
   ```

2. Save it and deploy it:

   ```console
   piquelctl app apply --file notes.toml --deploy
   ```

### Deploy it

`app apply --deploy` saves the manifest and deploys it at once. A change you
save in the dashboard, or with `piquelctl app service`, changes the
application's configuration, not what's running. To apply it, select **Deploy to production** on the application's page, or run
`piquelctl app deploy notes`. An application with several
environments deploys one at a time:
`piquelctl env deploy notes <environment>`.

The deployment deploys `db` first, waits until it passes its health check,
then deploys `web`.

`piquelctl` waits for the deployment for up to 15 minutes; `--wait-timeout`
changes that. When a deployment changes a service, Docker watches its new
replicas for 30 seconds, as [rollout order](#rollout-order) explains.

If `piquelctl` stops waiting first, it exits with code 4, but the deployment
carries on. Keep following it on its page, from the environment's
**Deployments** tab, or with `piquelctl env wait notes`.

The services of an application reach each other by name: `web` reaches the
database at `db:5432`. Services of other applications can't, unless you
[connect the applications](links.md).

## Replicas

A service runs one copy, or replica, by default, and up to 100. In the
dashboard, open the service's **Image & process** tab, select **Show** on
**Source & scaling** and set **Replicas**. With `piquelctl`:

```console
piquelctl app service replicas notes web 3
```

In the manifest, it is `replicas`, in the service's entry.

## Environment variables

Every replica of a service gets its environment variables. In the dashboard,
open the service's **Configuration** tab and select **Show** on
**Environment**. With `piquelctl`:

```console
piquelctl app service env set notes web GREETING hello
piquelctl app service env remove notes web GREETING
```

In the manifest:

```toml
[spec.services.environment]
POSTGRES_USER = "notes"
```

Values reach the container as written, once
[variables](secrets-and-variables.md#use-variables) are replaced. Docker's
own templates, such as `{{.Service.Name}}`, aren't expanded.

Don't put passwords here: [mount them as secrets](secrets-and-variables.md)
instead.

## Command and arguments

The command replaces the image's entrypoint, and the arguments its default
arguments. Each element is one argument, passed as written, without a shell.
To raise PostgreSQL's connection limit, for example, give `db` the arguments
`-c` and `max_connections=200`:

- **In the dashboard,** use **Command & arguments** on the service's **Image
  & process** tab, one element per row.
- **With `piquelctl`,** give the elements after `--`, and give none to go back
  to the image's own:

  ```console
  piquelctl app service arguments notes db -- -c max_connections=200
  piquelctl app service arguments notes db --
  ```

  `piquelctl app service command` sets the command the same way.
- **In the manifest,** set `command` and `arguments` in the service's entry:

  ```diff
   [[spec.services]]
   name = "db"
  +arguments = ["-c", "max_connections=200"]
  ```

## Health checks

A health check tells piqueld when a replica is ready. Deployments wait for
it, and Docker restarts a replica that keeps failing it. A service without a
health check counts as ready as soon as it runs.

There are two kinds:

- An **HTTP** check sends a `GET` request to a port of the container, which
  must answer with a 2xx or 3xx status. It needs nothing in the image, not
  even a shell, so it also works in minimal images. Its path is `/health`
  unless you set one.
- A **command** check runs a program in the container, which must exit with
  0. It runs without a shell: to use one, run `sh -c "…"`.

Both take these settings:

| Setting | Default | Meaning |
| --- | --- | --- |
| Interval | 10 | Seconds between checks. |
| Timeout | 3 | Seconds before a check fails. At most the interval. |
| Retries | 3 | Failed checks in a row before the replica is unhealthy. |
| Start period | 0 | Seconds after the replica starts during which failed checks don't count. |

Give slow starters, such as databases, a start period.

### In the dashboard

On the service's **Rollout** tab, select **Show** on **Health check**.
Choose the **Check type**, then fill in its fields. **None** removes the check.

### With piquelctl

`health http` and `health command` replace the check. They take the settings
above as `--interval`, `--check-timeout`, `--retries` and `--start-period`:

```console
piquelctl app service health http notes web 80 --path /
piquelctl app service health command notes db --interval 5 --start-period 30 -- pg_isready -U notes
```

Other commands change one setting, or remove the check:

```console
piquelctl app service health start-period notes db 60
piquelctl app service health clear notes web
```

### In the manifest

```toml
[spec.services.healthcheck]
type = "http"
port = 80
path = "/"
```

```toml
[spec.services.healthcheck]
type = "command"
command = ["pg_isready", "-U", "notes"]
interval_seconds = 5
start_period_seconds = 30
```

The settings above are `interval_seconds`, `timeout_seconds`, `retries` and
`start_period_seconds`.

## Startup dependencies

A service can depend on other services of the same application, which must
be ready before it is deployed. On the service's **Rollout** tab in the dashboard,
select **Show** on **Startup dependencies** and check the services it needs. With `piquelctl`:

```console
piquelctl app service depends-on notes web -- db
```

In the manifest, it is `depends_on`:

```toml
[[spec.services]]
name = "web"
depends_on = ["db"]
```

A deployment waits until every replica of `db` passes its health check before
it deploys `web`. A dependency without a health check counts as ready once its
replicas run. If `db` fails, `web` keeps running its previous version.

Dependencies only order deployments: once deployed, `web` keeps running even if
`db` stops.

## Rollout order

When a deployment changes a service, Docker replaces its replicas one at a
time, in one of two orders:

- **`start-first`** starts the new replica, then stops the old one. There is no
  downtime, but both run for a moment.
- **`stop-first`** stops the old replica, then starts the new one. They never
  overlap, but the service is briefly unavailable.

By default, a service that mounts a [volume](volumes-and-files.md) it can
write to stops first, so that two copies of a database never write the same
files. Others start first.

Docker also watches each new replica, for 30 seconds by default. If one fails
within that time, Docker pauses the rollout: the replicas it hasn't replaced
yet keep running the previous version, and the deployment fails.

To choose the order and how long Docker watches, open the service's **Rollout**
tab in the dashboard and select **Show** on the **Rollout** card. With `piquelctl`, run the command below;
without flags, it restores the defaults:

```console
piquelctl app service rollout notes web --order stop-first --monitor-seconds 30
```

In the manifest:

```toml
[spec.services.rollout]
order = "stop-first"
monitor_seconds = 30
```

`piquelctl app plan --file notes.toml` lists each service's order:

```text
Rollout:
  db: start-first (derived) · monitor 30s
  web: start-first (derived) · monitor 30s
```

Once `db` mounts a volume, as in [volumes and files](volumes-and-files.md),
its order becomes `stop-first`.

## Resource limits

Limit how much CPU and memory each replica may use. Without limits, a
replica may use all of the host's, except in [previews](previews.md#limits),
which get the daemon's defaults. CPU is in thousandths of a core, and memory
in bytes.

In the dashboard, use **Resource limits** on the service's **Image & process**
tab, and leave a field empty for no limit. With `piquelctl`:

```console
piquelctl app service cpu notes web 500
piquelctl app service memory notes web 268435456
piquelctl app service cpu notes web --clear
```

In the manifest:

```toml
[spec.services.resources]
cpu_millis = 500          # half a CPU core
memory_bytes = 268435456  # 256 MiB
```

## Rename a service

In the dashboard, select the pencil beside the service's name, on its page.
Fill in **Service name** and select **Save**. Save or discard your other edits
to the service first. With `piquelctl`:

```console
piquelctl app service rename notes web frontend
```

Its routes, jobs and exports, and the services that depend on it, follow the
new name. In the manifest, change its `name`, and every place that names it.
Applications that [import](links.md) it must import the new name. The next
deployment replaces the running service with one of the new name.

## Remove a service

In the dashboard, select **Remove service** on the service's page. With
`piquelctl`:

```console
piquelctl app service remove notes web
```

Its routes, jobs and export go with it, and other services stop depending on
it. In the manifest, delete its `[[spec.services]]` entry, and remove those
yourself: every route, job, export and `depends_on` that names it. Either way,
the volumes it mounts keep their data, and the next deployment removes the
running service.

## Check that it works

In the dashboard, open the environment: **Observed services** lists each
service with its healthy replicas. With `piquelctl`:

```console
$ piquelctl env show notes
production of notes (env-01a16d95420677219cf7b65149b4f7e8)

Intent: ready
Runtime: ready (observed just now)
...
```

`Runtime: ready` means every service runs all its replicas, and each passes its
health check.

## Troubleshooting

- **The deployment fails with `service_update_failed`.** A new replica failed
  its health check, exited, or never started, and Docker stopped the rollout.
  The deployment's error names the service and, when Docker gave one, its
  reason, such as `No such image`. The dashboard's environment page shows the
  same reason under **Diagnostics**. Read the service's logs on its **Logs**
  tab, or with `piquelctl app logs notes --service web`, fix the cause, and deploy again.
- **A service never becomes healthy.** Check that the health check's port and
  path match what the container serves. An HTTP check connects to `127.0.0.1`
  inside the container, so the service must listen there too, such as on
  `0.0.0.0`. It doesn't follow redirects.
- **The deployment fails with `convergence_timeout`.** A service didn't become
  ready in time. A deployment gives up when no service has become ready for
  120 seconds, start periods included, and piqueld then retries on its own.
  An environment that
  [rolls back automatically](restore.md#roll-back-failed-rollouts-automatically)
  restores its last successful deployment instead, and retries only when it
  can't.
  Give a slow service a longer `start_period_seconds` so it isn't restarted
  while it starts, and raise
  [`reconciliation.convergence_timeout_seconds`](../reference/daemon-settings.md#reconciliationconvergence_timeout_seconds),
  in the daemon's configuration, if it needs more than that.
- **Validation fails with `service_dependency_cycle`.** Two services depend on
  each other, directly or through others. Remove one of the dependencies.

[Manifest settings](../reference/manifest-settings.md#specservices-table) lists
every setting of a service, and
[`piquelctl app service`](../reference/cli-commands.md#piquelctl-app-service)
every command that changes one.
