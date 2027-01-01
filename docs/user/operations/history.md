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

From **Activity → Events**, choose **Failures** and tap a diagnostic.
Read **What to do** and its causes, then open the environment's service
logs. For a deployment failure, scroll down for the events of the same
operation. Tap another failure to compare diagnostics. The request ID,
when available, helps correlate an error with a request.

From a deployment, open **Deployment events** for the full operation
or tap an earlier attempt under **Previous attempts** to see its events.
Event history requires `events:read` on the application.

## Inspect a deployment on iPhone

1. [Sign in to the iPhone app](../accounts/cli-and-tokens.md#approve-the-mobile-app)
   and check the account and dashboard address. You need
   [`apps:read`](../accounts/permissions.md) on the application.
2. Tap a **Deployment failed** row under **Needs attention**. If the
   daemon identifies the deployment, the app opens its result directly.
   To browse instead, tap **Applications**, then tap an environment directly.
   Search by application, environment or status. Combine words, such as
   `billing production`. **Needs attention** shows failed and degraded
   environments. **In progress** shows pending deployments, rollouts
   and deletions. Tap the application name to see all its environments.
3. If you're on the environment screen, choose a row under **Recent
   deployments**. The app lists ten per page, newest first. Use
   **Older deployments** and **Newer deployments** to move between pages.
   **Current target**
   marks the version piqueld is trying to run, even if a newer build failed.
4. Read the result and check the configuration revision and attempt.
   For a failure, compare the summary with the failed row under **Steps**.
   Each completed step shows its duration when recorded. For a retry,
   check **Previous attempts** for earlier failures. Queued and running
   deployments refresh every five seconds while visible. Tap **Refresh**
   to check for another attempt after a failure.
5. Check the release ID. Tap **Promoted from**, **Restored from** or
   **Rolled back** to trace the deployment to an earlier one when available.
   Expand **Captured configuration** for services, probes, jobs, routes
   and volumes from this deployment. Until the repository manifest arrives,
   the app shows the captured template. Under **Release snapshot**, tap
   **Variables** for the values used by the deployment. Open a service or
   job for its command and mounts. Tap **Environment** to reveal the
   environment values. Check that nobody else can see your screen first.
   Secret files show names and paths only.

Tap **Share link** on an application, environment or deployment to copy
its URL or send it with the iOS share sheet. Recipients open the dashboard
in a browser with their own access. Check the hostname before sharing it.

Open **Terminal** on the environment to [run a command](../applications/commands.md#on-iphone).
An application offers its service editor, routes and links, configuration
and repository settings. For installation-wide error diagnostics, open
**Activity** from the overview.

The Git commit and runtime health appear when the daemon reports them.
If step history has expired, you can still see the deployment result.
If the item disappears, go back and check the list. Someone may have
removed it or changed your access.

### Deploy or recover on iPhone

Open **Deployments** → **Environment actions**. Tap **View saved manifest**
to check the application revision, or choose a deployment action with
`apps:deploy` access. When the manifest is the only option, it appears
directly above the history.
For [previews](../applications/previews.md), use the preview's own actions. Review the profile, application, environment
and revision before you confirm. Starting a rollout can interrupt traffic.

- **Deploy saved revision** deploys the current saved configuration. For
  a tracked branch, check whether you are deploying its latest commit
  or a pinned one. Jobs can run and migrations can change your data.
- For a [promoted environment](../reference/manifest.md#promoted-environments),
  open **Review promotion** on the destination. Check the source deployment, image
  availability, changed fields, new volumes and warnings. Tap **Promote from**
  and confirm. If the source deployment changed, review a fresh plan.
  The destination uses its own secrets. Jobs and migrations can run.
- Open the latest failed deployment and tap **Retry latest deployment**
  to reconcile the environment. The daemon retries its latest operation.
  Jobs can run again.
- Open an earlier successful deployment and tap **Restore this deployment**.
  [Check data compatibility first](../applications/restore.md#restore-a-deployment).
  The captured images and secret versions return. Jobs don't run, and
  volumes and migrations stay as they are.

Check the resulting deployment and its runtime. If the phone loses the
reply, refresh the environment and check the latest attempt before
sending anything again.

### Check the runtime on iPhone

Open an environment and tap **Runtime**. Compare **Observed services**
with the release you expected. A failed build can leave an earlier image
running. Each service lists its healthy and desired replicas, the number
observed and any diagnostics.

Check **Routes** for the public or private destination and any pending
checks. Tap a concrete HTTPS address to open it. Scroll down to check
the configuration source, current release, volumes and private links.
Tap **Deployments** to return to history.

### Read service logs on iPhone

From a failed deployment, tap **Service logs** for the environment's
recent output, or **Builds and jobs** for captured output. Compare the
time and commit with the failure. Newer runs may have taken its place.
From any deployment, tap **Inspect environment**, then **Logs**.
Reading output needs `logs:read` on the application or permission to
deploy this preview. Output can contain sensitive data.

For one service, tap it under **Runtime** → **Observed services**. The
daemon filters by service before limiting the output. Tap **All services**
to clear that filter. The time and line menus cover the past 15 minutes
to 24 hours and up to 200 lines, newest first. The default is 100 lines
from the past hour. Choose
**stderr** or **stdout** to request that stream alone. Search the loaded
lines by service name, task ID or message. Press and hold to copy text.

Tap **Follow live** to stream new lines from the daemon. The most recent
lines stay on screen up to the selected limit. **Pause updates** holds
them still. Following resumes after the newest timestamp you have, so
late output from another container can be missed. Leaving the screen
closes the stream. If the connection ends, tap **Reload recent logs**
to check access and fetch a fresh window.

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

- In the dashboard, the **Events** page lists every event you can read, and
  each environment's **Events** tab lists that environment's.
- On iPhone, tap **Activity** on the overview or an environment.
  Choose **Failures** for diagnostics or **Daemon** on the overview for
  instance events. The app lists 30 events at a time, newest first. Search
  the current page by name, operation ID or message. Tap a row for the
  full time and any recorded causes and next action. Application events
  need `events:read` and daemon events need `system:read`.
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

From the overview or an environment, open **Activity** and tap
**Builds and jobs**. The list needs `apps:read`. Tap a run to read its
output with `logs:read`. Tap again to hide it. Output can include
sensitive data. Press and hold to select text.

Use **Older builds** and **Newer builds** to page through runs.
**Older output** loads earlier text from the same run. **Output expired**
means retention removed it. **Output truncated** means the daemon
reached its capture limit.

## Watch the daemon itself

The dashboard's **Daemon status** page shows:

- whether the database, the Docker engine, the Swarm manager and HTTPS ingress
  are ready;
- the **Installation checks**: whether the daemon's public URL, its tailnet
  node, the Docker engine, ports 80 and 443, ingress, DNS providers, the
  [public MCP endpoint](../networking/mcp.md#check-that-it-works), the build
  machine, telemetry export, its secret key, its API socket and its backups
  are ready, pending, degraded, blocked, turned off or not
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

On iPhone, scroll down to **Instance** on the overview and tap **Daemon**.
The version is available to anyone signed in. With `system:read` you can
also see the queue, CPU, memory and storage, refreshed every 30 seconds
while visible. Tap **Run checks** for installation checks and suggested
fixes. The daemon can contact its public address, GitHub and the MCP
endpoint during a check.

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

On iPhone, tap **Activity**, then **Analytics**. Choose a period to
compare deployment outcomes, mean step times, retries and failure codes.
The overview covers applications where you have `events:read`. Open
**Activity** from an environment to limit the report to that environment.
**Partial history** means the daemon lacks records for part of the period.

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
