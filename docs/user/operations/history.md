# History and diagnostics

Start with the failed deployment. Find the first step that went wrong,
then check whether piqueld is still retrying it. If you expected a deployment
and none appeared, [check the branch first](../applications/deploy-on-push.md#troubleshooting).

## Trace a failed deployment

1. Open the environment's **Deployments** tab and select the failed
   deployment. On **Timeline**, find the failed step. While the deployment
   is in the failed state, the notice above the tabs describes the latest
   attempt. **Open logs** there shows the environment's logs (`logs:read`).
2. In that notice, select **Diagnostic**. Read **What to do** and check
   for **Retried automatically** or **Needs attention**. The link needs
   `events:read` and disappears when the failure event expires. For an
   earlier failure or a deployment already retrying, open **Attempts**
   and select **Events** for the attempt you want.
3. Match the failure to the evidence below. For example, if you see
   `image_resolution_rejected`, check the image name and tag. A container
   that never started won't have any service logs.

| Where it failed | What to inspect |
| --- | --- |
| Building the image | [Build output](../applications/git-builds.md#troubleshooting) for the failed attempt |
| Running a migration | [Job output](../applications/jobs.md#if-a-job-fails) and whether the job already changed the database |
| Waiting for healthy replicas | [Service logs](#read-logs-and-build-output) and the [health check](../applications/services.md#health-checks) port and path |
| Several applications at once | **Daemon status** → **Run checks** for [installation problems](#watch-the-daemon-itself) |

## Investigate a failure on iPhone

On the **Activity** tab, filter by **Failures** and tap an event. Read **What
to do** and its causes, then open the deployment or environment.
**Events around it** shows what else happened in the same operation. The
request ID, when there is one, matches the error to a request.

From a deployment, tap **Events** for the whole operation, or an attempt
under **Earlier attempts** for its own events. Reading events requires
`events:read` on the application.

## Inspect a deployment on iPhone

You need [`apps:read`](../accounts/permissions.md) on the application.

1. [Sign in to the iPhone app](../accounts/cli-and-tokens.md#approve-the-mobile-app).
   On **Home**, tap a problem under **Needs attention** to open the
   deployment that failed.
2. To browse instead, open the **Apps** tab and choose an application, then
   an environment. Search by application, environment or status, and combine
   words, such as `billing production`.
3. Tap a row under **Deployments**. **Current** marks the version piqueld is
   trying to run, even if a newer build failed. **Show all** lists the rest.
4. Read the result at the top. For a failure, **What went wrong** gives the
   reason and **Steps** shows where it stopped and how long each step took.
   **Earlier attempts** lists the ones before a retry.
5. Check **Source** for the commit and release, and for the deployment it
   was promoted, restored or rolled back from.
6. Tap **Configuration** for the services, probes, jobs, routes and volumes
   this deployment ran with. Everything else it ran with, such as commands and
   variables, is at the end. It can hold private information.

A deployment in progress refreshes by itself. To send a link to it, choose
**Share link** from the menu at the top right. People who open it need their own
access to the dashboard.

If the step history has expired, you still see the result. If the deployment
disappears, someone removed it or changed your access.

### Deploy or recover on iPhone

These need `apps:deploy`. Each asks you to confirm the application,
environment and revision. Starting a rollout can interrupt traffic.

- To deploy the saved configuration, open the environment and choose
  **Deploy** from the menu at the top right. Jobs can run and migrations can
  change your data.
- For a [promoted environment](../reference/manifest.md#promoted-environments),
  choose **Review promotion** from the same menu. Check the problems, changed
  settings, new volumes and images, then tap **Promote from**. The
  destination uses its own secrets.
- To try a failed deployment again, open it and tap **Retry**. Jobs can run
  again.
- To go back, open an earlier successful deployment and tap **Restore this
  deployment**. [Check data compatibility first](../applications/restore.md#restore-a-deployment).
  The captured images and secret versions return. Jobs don't run, and
  volumes and migrations stay as they are.

For [previews](../applications/previews.md), the menu has the preview's own
actions. If the phone loses the reply, refresh and check the latest deployment
before you send anything again.

### Check what runs on iPhone

Open an environment. The top says whether it's healthy. **Services** shows how
many replicas of each are healthy, and its image. A failed build can leave an
earlier image running. **Addresses** lists each route and what it still
waits for. Tap one, or **Open site**, to open it. **Release, volumes and
links** has the rest.

**Terminal** [runs a command](../applications/commands.md#on-iphone).

### Read service logs on iPhone

Open an environment and tap **Logs**, or tap a service for its logs alone. The
newest lines are at the bottom and new ones appear as the services write them.
Scroll up to read back, and tap the arrow to return. Reading output needs
`logs:read` on the application or permission to deploy this preview. Output
can contain sensitive data.

Warnings and errors stand out with a mark and a tint, debugging lines are
grey, and a line's time appears once. The app leaves out the time and level a
service prints itself, and shows a JSON line as its message followed by its
other values. **Share output** keeps every line as the service wrote it.

The pause button holds the output still. The menu beside it chooses the
service, the stream and a period from 15 minutes to 24 hours, and shares what you
see. Search narrows the lines already loaded. Long-press a line to copy from it.

If the connection ends, the app says so and reconnects from the last line it
has. Late output from another container can be missed. Leaving the screen
closes the stream.

## Check the recovery

Open the environment's **Overview**. Under **Runtime status**, **Release**
shows what piqueld is trying to run. A failed build leaves the previous
target in place. A rollout can fail after the target changes, so the new
release can appear here even if its containers never became healthy.
A successful [automatic rollback](../applications/restore.md#roll-back-failed-rollouts-automatically)
sets the target back to the previous release.

Check **State** and **Runtime health**, then compare the image and healthy
replica count under **Observed services** with what you expect. If piqueld
is retrying, open **Latest deployment** and follow its **Attempts** tab.
Otherwise, fix the cause and
deploy again, or [restore a working deployment](../applications/restore.md)
if it's compatible with the current data. Check the application itself too.

![A successful deployment with all four steps complete](../../images/operations/deployment-timeline.png)

For the terminal examples below, use a machine where you've
[signed in to piquelctl](../getting-started/first-account.md#sign-piquelctl-in).
For a remote server, keep `PIQUELD_URL` set in this shell or use a
[connection profile](../reference/cli.md#connection-profiles).

## See what happened

piqueld records every deployment step, configuration change, secret change
and failure as an event. Secret values, environment values and webhook URLs
are never part of them.

- In the dashboard, the **Events** page lists every event you can read.
  Open the **Events** tab of an application or environment to narrow the list.
- On iPhone, open **Apps**, tap an application’s name, then tap **Events**.
  You’ll see its environments and previews together, newest first. Tap
  **Events** in an environment to see just its history. Both views need
  `events:read` on the application. For all events you can read, open
  **Activity**. Its **Daemon** filter needs `system:read`.

  Filter by **Failures**, pull down to refresh or scroll for older events.
  Search checks the events already loaded. Tap **Search older events** to
  check the next page. Tap a failure with a diagnostic to see its causes
  and what to do. Other linked events open their deployment. A deleted
  environment’s events remain in the list, but its deployments can’t open.
- With `piquelctl`, `piquelctl event` lists every event you can read. Narrow
  it to an application with `--app`, and to one of its environments with
  `--env`:

  ```console
  $ piquelctl event --app hello --limit 3
  13  2026-10-23 23:22:17Z  operation_started  operation-01a16b1282d27232a446f3dbc4a19808  attempt 1       by host operator (uid 1000)
  12  2026-10-23 23:22:17Z  refresh_requested  operation-01a16b1282d27232a446f3dbc4a19808  attempt 0       by host operator (uid 1000)
  11  2026-10-23 23:22:17Z  environment_created  -  attempt -     created environment production  by host operator (uid 1000)
  Next cursor: v1:11
  ```

  Events come newest first, 50 at a time unless you pass `--limit`, up to
  100. Pass the printed cursor with `--cursor` to read the next page. To
  read a deleted environment's events, pass its ID with `--env` on its own.
  Deleting an application deletes its history.

Each line has the event's number, its time in UTC, its kind, and
then, where they apply, its operation, attempt, phase, resource, error code,
message, and who caused it.

To follow a deployment's steps in the dashboard:

- While a deployment runs, its environment's **Overview** tab shows how many
  of its steps are done and about how long is left. Select it, or the
  deployment's row on the **Deployments** tab, to open the deployment's page.
- The deployment's page shows how long it has run, about how long is left,
  and how long it usually takes, then its steps and its events, live. The
  browser tab's title shows its progress, then ✓ once it is deployed. See
  [deployment timelines](../dashboard.md#deployment-timelines).
- Afterwards, the same page's **Timeline** tab shows its steps the same way,
  and **All events** lists every event, with the filters of the Events page.
  **Attempts** lists each time piqueld tried it, each with a link to the
  operation's events, where each event shows its attempt.

With `piquelctl`, run `piquelctl operation <operation-id>`, which also waits
for it to finish. `piquelctl env attempts <app> <env>` lists each time
piqueld tried the environment's latest deployment, newest first:

```console
$ piquelctl env attempts hello production
Deployment: operation-0f3a9c2e7b1d4856a0c9e2f4b7d1a3c5
Attempt  State      Outcome                                        Updated
2        succeeded                                                 2026-11-21 21:14:05Z
1        failed     runtime_failed: runtime reconciliation failed  2026-11-21 21:12:40Z
```

Add `--deployment <operation-id>` for an earlier deployment, as
`piquelctl env history` lists them.
`piquelctl preview attempts` does the same for a preview.

Build and job steps in `piquelctl operation` show the run as `build #42`,
for example. Run `piquelctl build logs 42` to read that run's output with
`logs:read`. The API returns the same number as `build_id` on the timeline
step. Keep it with the attempt number if the operation retries.

While following a deployment, `piquelctl` shows what a step is waiting for,
its most recent [progress](../reference/api.md#operation-timelines), and
any known deadline or request retry. If the daemon retries a failed
operation, the wait message gives the earliest time it can try again.
The CLI shows these times in UTC.

## Find out why something failed

The **Errors** page lists failures, newest first. Filter them by period,
scope, event kind or error code. With `piquelctl`, `piquelctl event
--errors-only` lists them, and `--kind` narrows them to one event kind.

![The Errors page, listing an operation and an action of broken/production that failed with image_resolution_rejected](../../images/operations/errors.png)

Each failure has a diagnostic. An event's **Details** say what to do about
it, and **Open the diagnostic** opens its page:

- its heading says what went wrong, above its stable error code, such as
  `image_resolution_rejected`;
- a badge says whether it's **Retried automatically** or **Needs attention**;
- **What to do** says how to fix it, and **What led to it** lists its causes,
  such as the Docker request that failed and its HTTP status;
- **Where** names its environment, operation and request, and links to the
  events of its operation, which show what happened before and after it, and
  to its deployment. A diagnostic that belongs to no operation shows its
  event instead.

Each event names its environment, and **Deployment** opens the timeline of
the deployment it belongs to. Neither an event nor a diagnostic has that link
when it is a preview's, when its environment is not in the dashboard's
listing, such as once it is deleted, or when its operation is the
environment's deletion, which is no deployment.
**Events of this operation** narrows the list to
that deployment's events: the toolbar then shows the operation, with a button
that lists every event again. **Details** shows what to do about a failure,
then every field recorded with the event; next to who caused it, **Audit
trail** opens the requests of the session or token that started it. When a
command fails, `piquelctl` prints the same code and message, with a hint for
what to do next.

## Read logs and build output

- A service's output: in the dashboard, it's on the environment's **Logs**
  tab, which shows the latest lines and then new output as Docker writes it,
  including that of the tasks a deployment starts. **Pause** holds what it
  shows, and **Resume** reads the latest lines again. With `piquelctl`, run
  `piquelctl env logs <app> <environment>`, or `piquelctl app logs <app>` when
  the application has a single environment, and add `--follow` (`-f`) to keep
  printing new output until you press Ctrl-C. If the daemon restarts,
  `--follow` reconnects and goes on after the last line it printed. With
  `--json`, `--follow` prints one JSON object per line. The **Logs** tab stops
  following while its browser tab is hidden, and reads the latest lines again
  when you return. These are lines read from Docker; for a lasting record,
  [export them](telemetry.md).
- A build's output: in the dashboard, see the **Builds** page, and **Builds**
  on each application's **Releases** tab. With `piquelctl`, `piquelctl build list`
  lists recent builds, and `piquelctl build logs <id>` prints one's output.

### On iPhone

On the **Activity** tab, tap the hammer at the top right. In an environment,
tap **Builds and jobs** for its own. The list needs `apps:read`. Tap a run to read
its output, with `logs:read`. Scroll up for earlier output. Output can
include sensitive data. Long-press to select text.

**Output expired** means retention removed it.

## Watch the daemon itself

The dashboard's **Daemon status** page shows:

- whether the database, the Docker engine, the Swarm manager and HTTPS ingress
  are ready;
- the **Installation checks**: whether the daemon's public URL, its tailnet
  node, the Docker engine, ports 80 and 443, ingress, DNS providers, the
  [public MCP endpoint](../networking/mcp.md#check-that-it-works), the build
  machine, telemetry export, the push relay, [daemon heartbeats](push-relay.md#monitor-daemon-heartbeats), its secret key, its API socket
  and its backups are ready, pending, degraded, blocked, turned off or not
  set up, each with a next step when one needs action. They run when the
  page opens, and again when you select **Run checks**;
- how many previews run against their limits, what image cleanup removed, and
  where telemetry is exported;
- the daemon's uptime, memory, CPU, database size and free disk space;
- how many events and diagnostics are kept, and how much build output;
- running and queued operations, and pending and failed notifications, with
  how long the oldest of each queue has waited;
- how many database writes wait for their turn, since the daemon writes one at
  a time, and how many waited, and for how long, since it started. Writes that
  wait often or long point to a slow disk or a busy daemon.

These are current values. For their history, [export telemetry](telemetry.md).

With `piquelctl`:

- `piquelctl status` shows the daemon's version, HTTPS ingress, how many
  previews run against their limits, what image cleanup removed, and where
  telemetry is exported.
- `piquelctl doctor` runs the installation checks. It exits with code 6 when
  one fails.
- `piquelctl resources` shows the daemon's resource usage and counters.

On iPhone, open **Health** on the **Server** tab. The version is available to
anyone signed in. With `system:read` you can also see the queue, CPU, memory
and storage. Tap **Run checks** for installation checks and suggested fixes.
The daemon can contact its public address, GitHub and the MCP endpoint
during a check.

The **Settings** page shows the daemon's settings as it runs, and
`piquelctl settings` prints them.
[Changing daemon settings](settings.md) explains which change at
once and which need the configuration file and a restart.

The **Daemon status** page, `doctor` and `resources` need the `system:read`
permission. The **Settings** page and `settings` need it too, or
`settings:manage` for the daemon settings without the host's.
`status` works for anyone signed in.

The **Analytics** page sums up deployments over the last 24 hours, 7, 30 or 365
days: how many succeeded or failed, how long attempts took, how often they were
retried, how long each kind of step takes, and the most common failure codes.
`piquelctl analytics` prints the same summary, for the last 30 days unless you
pass `--since`:

```console
piquelctl analytics --since 7d
```

`--app` limits it to one application's environment. Name the environment
with `--env` when the application has several.

On iPhone, tap the chart at the top right of the **Activity** tab. Choose a
period to compare deployment outcomes, mean step times, retries and failure
codes. It covers applications where you have `events:read`. In an environment,
tap **Deployment analytics** for that environment alone. **Partial history**
means the daemon lacks records for part of the period.

## How long history is kept

| Setting | Default | What it keeps |
| --- | --- | --- |
| [`retention.event_days`](../reference/daemon-settings.md#retentionevent_days) | `90` | Application and environment events |
| [`retention.daemon_event_days`](../reference/daemon-settings.md#retentiondaemon_event_days) | `90` | Daemon events |
| [`retention.audit_days`](../reference/daemon-settings.md#retentionaudit_days) | `365` | The [audit trail](audit.md) |
| [`retention.deployment_days`](../reference/daemon-settings.md#retentiondeployment_days) | `90` | Deployments, with [`retention.deployments_per_environment`](../reference/daemon-settings.md#retentiondeployments_per_environment) |
| [`retention.finished_operation_days`](../reference/daemon-settings.md#retentionfinished_operation_days) | `10` | Finished operations other than deployments |

`0` keeps everything.

By default, each environment keeps its newest 50 deployments, and every
deployment from the last 90 days. An older deployment goes only when it is
past both limits. An environment always keeps its current deployment, its
latest one, and the deployments
[image cleanup](../reference/daemon-settings.md#imageskeep_deployments)
keeps images for, so you can restore them: at least its newest successful one,
even when `images.keep_deployments` is `0`. A preview keeps only its current,
latest and newest successful deployments, and those that finished in the last
hour, however few it has. A deployment a remaining one restored stays too,
and so does one whose [jobs](../applications/jobs.md) piqueld still has to
clean up. Until the next rollout, piqueld also keeps deployments since the
current one whose jobs succeeded or have no recorded exit code, so it knows which
services must stay down.
A removed deployment takes its build and job records with it once
their output has expired, except a build whose image a remaining deployment
[reused](../applications/git-builds.md#how-it-builds). A release no remaining
deployment uses goes once it isn't among its application's newest 50. Setting
either setting to `0` keeps every deployment, release and build record, of
previews too.

A deployment's steps, its phase and resource included, come from its events:
once they expire, its page and timeline show none.

Build output has its own limits, of
[size](../reference/daemon-settings.md#build_historylog_max_bytes) and
[age](../reference/daemon-settings.md#build_historylog_retention_days).

Deleting an environment keeps its events in the application's history.
Deleting an application deletes its history.

## Troubleshooting

- **An event you expected is missing.** You only see the applications you have
  the `events:read` permission on, and daemon events need `system:read`; see
  [permissions](../accounts/permissions.md). It may also be older than the
  retention period.
- **`piquelctl event` finds no history of a deleted application.** Deleting
  an application deletes its history, and `--app` only finds one that still
  exists. A deleted environment's events remain: pass its ID with `--env` on
  its own.
