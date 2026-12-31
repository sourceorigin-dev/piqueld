# Agents

Let an AI agent, such as Claude Code, manage piqueld for you, with only the
access you give it, and review its activity. You manage agents on the
dashboard's **Agents** page or with `piquelctl agent`.

[Create an agent](#create-an-agent), then [check its access](#check-access-from-an-mcp-client)
before you give it a task. Try a [prompt for your agent](#prompts-to-try)
or [investigate a failed build](monitoring.md). Afterwards,
[review its activity](#see-what-an-agent-did)
and [revoke it](#revoke-an-agent) when you're done.

## What an agent can do

An agent is a credential that belongs to your account, like an
[API token](cli-and-tokens.md#create-an-api-token), made for an AI agent to
act with. Its access is limited in three ways:

- **It never holds what reaches too far.** Agents can't hold `admin`,
  `apps:exec` or `secrets:write`, nor any installation-wide permission other
  than `apps:create` and `system:read`. So no agent manages accounts, reads
  the audit trail, changes settings, runs commands in containers or sets
  secret values. See [permissions](permissions.md#application-permissions)
  for what each permission allows. These limits don't contain code: an
  agent that may both write and deploy an application deploys code of its
  choosing there, which can read that application's secrets.
- **It always expires**, after 30 days by default, and never later than the
  daemon's
  [`auth.max_agent_days`](../reference/daemon-settings.md#authmax_agent_days)
  allows.
- **It never exceeds your access.** Every request is limited by your
  account's current access, so lowering your access lowers your agents' too.

Like API tokens, agents can't create credentials or give anyone access, and
can't take actions that need a
[recent passkey sign-in](accounts.md#confirm-with-your-passkey). The [audit trail](../operations/audit.md)
records changes, refusals, sensitive reads and MCP grant checks under the
agent's own credential.

## Before you start

- You have [an account](../getting-started/first-account.md) with a passkey.
  The host operator, who isn't an account, an API token and another agent
  can't create agents.
- You hold every permission you give an agent.
- The `piquelctl` commands on this page run on your machine, signed in to
  your account as in [sign piquelctl in](cli-and-tokens.md#sign-piquelctl-in),
  with `PIQUELD_URL` set to the dashboard's address.

## The Agents page

Open **Agents** in the dashboard's sidebar. It lists each agent with its
access in a few words, its owner, its status and when it was last used. Its
status is **Active**, **Paused** or **Expired**. Select an agent to open its
page: the **Access** tab holds its details and grants, and the **Activity**
tab what it did.

![The Agents page: claude-code, with five grants on blog, active, and reviewer, read-only and paused](../../images/accounts/agents-page.png)

Without `accounts:manage`, the page only shows your own agents. With it, the
page lists every account's agents, and the tag on each row names its owner.

**Last MCP client** on the **Access** tab and `piquelctl agent list` show
the name the client reported during initialization and its version if
provided. Both omit the entry when the name is blank. To verify a tool
call, [check the agent's activity](#see-what-an-agent-did).

**Last OAuth refresh** appears on the **Access** tab and in
`piquelctl agent list` after the client first
[renews its access](../networking/mcp.md#how-clients-sign-in).
It shows the latest successful renewal. The agent's expiry stays the same.

## Create an agent

### In the dashboard

For ChatGPT, follow [Connect ChatGPT](chatgpt.md) for the OAuth settings
and a first read-only request.

1. On the **Agents** page, select **New agent**.
2. Pick your client (**Claude**, **ChatGPT**, **Claude Code**, **Codex**, or
   **Somewhere else**).
3. Check how your client reaches piqueld.
   - **ChatGPT** and **Claude** connect over the internet through the
     [public MCP hostname](../networking/mcp.md). If it's missing, an
     administrator with `settings:manage` can select **Set MCP hostname**
     here. Choose an unused name in a domain you control. The wizard
     suggests an example from a healthy DNS provider when available.
     Saving restarts piqueld. Keep the tab open or reload it to return
     to the same client. Your browser needs access to the dashboard for
     approval, even when the dashboard stays private.
   - If your dashboard is already public over HTTPS, you can select
     **Advanced connection settings**, then **Use the dashboard address**
     instead. A private dashboard won't work, even over HTTPS.
   - For local clients, **Private network** uses the dashboard address
     on your tailnet or local network. **Public URL** uses the dedicated
     MCP hostname.

   ![Set a dedicated MCP hostname while connecting ChatGPT](../../images/accounts/agent-public-endpoint.png)

   The public URL shows what piqueld serves. Before connecting, wait for
   DNS and the HTTPS certificate and [check the endpoint from outside
   your network](../networking/mcp.md#check-that-it-works).

4. Copy the URL or run the command shown. Web apps link to their connector
   settings. On the consent page, approve the agent's access with your
   passkey. The OAuth connection works only at the address you chose.

![Claude Code setup with Public URL selected and the command for mcp.example.com](../../images/accounts/agent-connection.png)

For headless environments, CI, or clients that do not support OAuth, select
**Create a token manually** at the bottom of the client picker. These
tokens work at the dashboard address only.

- **Access**: pick a **Preset**, then adjust permissions and applications.
  Only permissions agents may hold are offered, and **Effective access**
  shows the grants within your own access. Select **Continue**.
- **Details**: enter an **Agent name**, keep **Expires in days** at 30 (or
  choose fewer days), optionally set a **Tailnet user or tag**, and select
  **Create agent** (confirming with your passkey if needed).
- **Token**: copy the one-time token, MCP endpoint URL, or JSON snippet,
  then select **Done**.

![The New agent access step: the developer preset on blog, which agents hold without apps:exec and secrets:write](../../images/accounts/new-agent.png)

### With piquelctl

```console
$ piquelctl agent create claude --preset developer --app blog
Warning: agents cannot hold secrets:write, apps:exec, so the agent gets the rest of the developer preset
pqd_7Hc2…

To connect Claude Code 2.1.327 or later to piqueld, run this in a terminal:
  cat | claude mcp add-json piqueld -
It waits for this line. Paste it there, then press Enter and Ctrl-D:
  {"headers":{"Authorization":"Bearer pqd_7Hc2…"},"type":"http","url":"https://piqueld.<tailnet>.ts.net/api/v1/mcp"}
```

It prints the agent's token, then how to
[connect Claude Code](#connect-claude-code-to-piqueld) with it. The token
isn't shown again: piqueld only keeps a hash of it.

- `--preset`, `--permission` and `--app` choose the agent's access, as in
  [give an account access](permissions.md#give-an-account-access). A preset's
  permissions that agents can't hold are left out, and the warning names
  them. An explicit `--permission` that agents can't hold is refused.
- `--days` sets its lifetime, 30 days by default.
- `--tailnet` accepts the token only from a tailnet user's devices or tagged
  devices, as for [tokens](cli-and-tokens.md#bind-a-token-to-tailnet-devices).

If you last signed in with your passkey more than 2 minutes ago, `piquelctl`
asks you to [confirm in a browser](cli-and-tokens.md#confirm-a-sensitive-action)
first. [`piquelctl agent create`](../reference/cli-commands.md#piquelctl-agent-create)
lists all its options.

## Connect Claude Code to piqueld

piqueld serves an MCP endpoint at `/api/v1/mcp` on the dashboard's address.
On the machine where you use Claude Code, connect it in one of two ways.

With OAuth sign-in, run the command **New agent** showed.

With a token, run this in a terminal, with Claude Code 2.1.327 or later:

```console
cat | claude mcp add-json piqueld -
```

It waits for the server's JSON. Paste the line `piquelctl agent create`
printed, with the token in it, then press Enter and Ctrl-D:

```json
{"headers":{"Authorization":"Bearer pqd_7Hc2…"},"type":"http","url":"https://piqueld.<tailnet>.ts.net/api/v1/mcp"}
```

For a token created in the dashboard, paste only the object after `"piqueld":`
in the **MCP client configuration** snippet, from its `{` to the matching `}`,
since `add-json` refuses the `mcpServers` wrapper.

Pasted this way, the token stays out of your shell's history and of the
command's arguments, which other users of the machine can read. Claude Code
keeps it in `~/.claude.json`.

Claude Code then reaches piqueld as the agent, with the agent's access.

## Prompts to try

Start with the first prompt. Choose the next one based on the permissions
it reports. Replace `blog` and `production` with an application and
environment the agent can read. These prompts ask for information or
a plan. Review any proposed action before approving it.

**Access and inventory**

> Call `get_effective_grants` and explain what you can do on each
> application. If you have `apps:read`, page through `list_applications` and
> use `list_previews` for each readable application. Which environments
> can you see?

**Health and changes** (`apps:read`)

> Use `get_overview` to find environments that need attention. Check
> `get_environment_detail` for each one. Separate active deployments from
> unhealthy services and flag missing or stale observations.

**Installation readiness** (`system:read`)

> Run `get_system_checks`. Which checks block deployment? Separate optional
> features I haven't set up. Tell me what I need to do next.

**Failed deployment** (`apps:read`, plus `logs:read` for logs)

> Use `list_deployments` to find the latest failed deployment of blog
> production. Use `get_operation_timeline` to identify the failed step
> and attempt. If you can read logs, summarize the relevant error.
> Stop before retrying.

**Manifest review** (`apps:read` and `apps:write` on blog)

> Read blog with `get_application`. Plan two replicas of the web service
> with `plan_application`, using the ID and generation you read. Explain
> the changes. Don't save or deploy anything.

**Rollback options** (`apps:read`)

> Check how blog production gets its releases. Use `list_deployments` to
> find a successful release before the current one. If the environment
> accepts promotions, review that release with `plan_promotion`. Otherwise
> explain my restore options. Don't promote, restore or deploy anything.

See [recovery and release verification](#recover-an-environment-and-verify-the-release)
before acting on a recommendation.

## Let an agent check the installation

An agent with `system:read` can see how ready the installation is, over MCP:

- `get_system_checks` runs the host checks and lists each optional feature,
  such as ingress, the tailnet node or backups, with the next step;
- `get_tailscale` shows each Tailscale capability, without login URLs;
- `get_addresses` shows the dashboard's address and the public MCP hostname;
- `get_github` shows the GitHub App and how far its push delivery got, and
  `check_github_app` asks GitHub where it is installed, where its webhook
  delivers, and how its latest delivery went.

An agent can't change settings. It tells you what to change, in
**Settings** or with `piquelctl`, and you change it.

## Check access from an MCP client

Ask the agent to call `get_effective_grants`. It returns the signed-in
identity and the grants the daemon allows now. The grants you configured
can be broader if your account has since lost access.

The tool list reflects those effective grants. Each call also checks the
target application. A 404 can mean the target is missing or hidden.
With `apps:read`, `previews:deploy` and `previews:delete`, the agent can
create, redeploy and delete previews, read their logs and plan a promotion.
It needs `apps:deploy` to deploy or promote to a regular environment, or to
reconcile, start or stop any environment, including a preview.

Call `get_system_status` for the daemon and API versions and instance status.
Any agent can see the public MCP URL and the dashboard's tailnet address
when configured. Agents never receive the link to enroll the tailnet node.
Without `system:read`, the daemon hides DNS providers, certificates, the
build machine, its registry and the configured telemetry endpoint.
Preview quota and resource totals cover the whole installation. Only
readable applications appear in the per-application counts and telemetry
receivers.

### If the agent sees no applications

1. Ask it to call `list_applications` without a name filter or cursor.
   An empty result means it sees no applications. A successful response
   still confirms the connection works.
2. Check `get_effective_grants` for `apps:read` on the applications you
   expect. If access is missing, [review the agent's grants](#change-an-agents-access)
   and your own. The list can't tell you whether other applications exist.
3. To check installation readiness, ask for
   [system checks](#let-an-agent-check-the-installation) if the agent has
   `system:read`. An empty list tells you nothing about host setup.
4. To start a new application with `apps:create`, ask the agent to
   [plan a manifest](#plan-and-save-a-manifest-with-an-agent) with
   `expected_generation` set to zero. Stop after `plan_application` to
   review the plan without saving or deploying anything.

## See what is running

Call `get_overview` or send `GET /api/v1/overview` with `apps:read`.
Every count and row covers only applications you can read. The snapshot
counts regular environments and previews separately. It reads stored
observations without contacting Docker or Git.

Check `missing_observations` and `stale_observations` before using the
healthy and desired replica totals. Both totals cover the same fresh
samples and are null if there are none. A scan older than three scan
intervals (at least 45 seconds) is stale. The snapshot gives the cutoff
and the oldest and newest sample times in Unix milliseconds. During a
start-first rollout, old and new tasks can both be healthy, so the healthy
count can briefly exceed the desired count.

A pending deployment can coexist with healthy replicas. `active_count`
counts every requested or running operation. `active` lists the newest
50 with the published and target revisions when known. `current_generation`
is the revision published by `current_deployment_id`. Renaming an application
can advance the environment's `resolved_generation` without publishing a
new deployment. A published target can still be converging. Follow an
`operation_id` with `get_operation`.

Check `problem_count` and `problems` for [what needs attention](../dashboard.md#what-needs-attention).
Each row names the environment or preview, the reason and `observed_at_ms`.
Use the failed `operation_id` and `attempt` to investigate that deployment,
even if another attempt is running. For `environment_failed`, read the reason.
If a deletion is retrying, use its `operation_id` with `get_operation`.
For a blocked plan, check the environment's status message.
For a `long_running` change, call
`get_operation_timeline` for current progress. If a health observation is
`stale`, report its age and leave current health unknown.

## Get alerts while the chat is closed

Asking an agent to check health gives you a snapshot. For ongoing alerts,
[add a Slack, Discord or JSON webhook destination](../operations/notifications.md#add-a-destination).
You need `notifications:manage`. If you also have `system:read`, open
**Notifications** in the dashboard sidebar. You can also use
`piquelctl notification set` without `system:read`.

By default, alerts cover every application but exclude previews. To select
individual applications, you need `apps:read` on them.
Review the categories, such as **Service degradation** and **Recoveries**,
then send a test notification. Keep the webhook URL out of chat.

When an alert arrives, ask the agent to investigate the affected
application and environment. It needs `events:read` to read the
application's [incident history](#read-events-and-incidents).
To start an investigation automatically,
the agent's host must be able to [start a task from a webhook](monitoring.md#start-a-task-from-a-webhook)
or [watch incidents over MCP](monitoring.md#watch-incidents-over-mcp)
and start a turn when an update arrives.

To detect an outage of the server itself, monitor it from another machine.
piqueld can't send alerts while its host is down.

## Read events and incidents

Use `resources/list` and `resources/templates/list` to discover the two
history views. Both return JSON text through `resources/read`. An agent
needs `events:read` on an application to see its events and `system:read`
to see daemon history. Neither view includes workload logs.

- Read `piqueld://events?kind=operation_failed` for every failed attempt.
  The [event stream filters](../reference/api.md#event-history) apply.
- Read `piqueld://incidents` for one opening per condition and one
  `recovery` when it clears. A successful operation can clear several
  conditions. Filter openings with `category=build_failures`,
  `deployment_failures`, `service_degradation` or `daemon_failures`.
  Omit the category to see recoveries too. No webhook is needed. The
  notification worker records incidents as it processes events, including
  service failures only once sustained. On upgrade, history starts with
  open conditions already reported.

Narrow either URI with `application_id` or `environment_id`. Read up to
100 items at a time (50 by default), oldest first. For example, read
`piqueld://incidents?application_id=app-example&limit=10`, then append
`&cursor=i1:42` if the page returned `"next_cursor": "i1:42"`. Keep
reading until `items` is empty. Save the entire cursor for the same URI
and filters. Pass it back unchanged. Event and incident cursors aren't
interchangeable.
Incident cursors follow announcement order. Use the original event's `id`
to deduplicate and its `operation_id`, `attempt` and `diagnostic.id` when
available to investigate. In an incident these fields live under `event`.
If the error data says `history_expired`, drop the cursor and read the
remaining history again. Events past retention cannot be recovered.

## Watch a history resource

For a complete example, [monitor build failures and recovery](monitoring.md).

With an MCP 2026-07-28 client, check for `resources.subscribe` in
`server/discover`. Read the resource through its last page. Include the
last cursor in the URI you send to `subscriptions/listen` so you catch
changes between reading and connecting. For example, the request's
`notifications` field can be

```json
{
  "resourceSubscriptions": [
    "piqueld://incidents?application_id=app-example&category=build_failures&cursor=i1:42"
  ]
}
```

Request up to eight URIs. Check which ones the first message,
`notifications/subscriptions/acknowledged`, accepted. On each
`notifications/resources/updated`, read from your last saved cursor
until caught up. The notification identifies the original URI and carries
no event data. Save each cursor after handling its page. Deduplicate by
event ID if an update repeats. The host decides whether to start an agent
turn.

Close the HTTP stream to cancel. If you lose the connection, reconnect
with the latest saved cursor. On `history_expired`, reread retained history
without a cursor before reconnecting. If access changes, check the agent's
grants again. A client without subscription support can keep using
`resources/read`.

## Plan and save a manifest with an agent

If your MCP client shows `body: unknown`, give `plan_application` these
arguments. Planning a new application requires `apps:create`.

```json
{
  "body": {
    "expected_generation": 0,
    "manifest": {
      "api_version": "piqueld.dev/v1alpha1",
      "kind": "Application",
      "metadata": {"name": "hello"},
      "spec": {
        "services": [{
          "name": "web",
          "source": {"type": "image", "image": "nginx:alpine"}
        }]
      }
    }
  }
}
```

1. Review the plan. Generation zero requires the name to be unused.
   Planning leaves the instance unchanged.
2. To create the application, pass the same arguments to `apply_application`.
   This saves the manifest. To deploy as well, you need `apps:deploy`.
   Add `"deploy": true` alongside `body`.
3. For an update, use the application ID from `list_applications` to call
   `get_application`. Put that ID in `body.expected_application_id` and
   the generation you inspected in `body.expected_generation`. To edit the
   saved manifest, copy only `api_version`, `kind`, `metadata` and `spec`
   from `data.application` into `body.manifest`. Plan and apply with both
   preconditions.

See [manifest settings](../reference/manifest-settings.md) for all fields.
In the raw MCP `tools/list` response, `inputSchema.properties.body` refers
to `$defs.ApplyApplicationRequest` in the same schema.

## Review a tool before approving it

MCP clients can use the hints in `tools/list` to decide when to ask
for confirmation. A plan checks the proposed change without applying it.
Installation checks can contact external services even though they
don't change your applications.

Review the application, environment and effects before approving a write.
Saving a manifest can remove environments. A rollout can run jobs or
replace services. Stopping an environment takes it offline. Deleting a
preview discards its volume data. A tool hint never grants access.

## Retry a change after a lost response

1. Before the first call, choose a unique key such as a UUID. On tools that
   list `idempotency_key`, pass it at the top level, alongside `body` or
   `id`. Use 1–128 ASCII letters, digits, hyphens, underscores, dots or
   colons. Omitting the key or sending `null` gives no replay protection.
   Plans are read-only and take no key.
2. If the connection drops, repeat the same call with the same key and
   arguments, including the inspected application ID and generation.
   While the receipt exists, piqueld returns the original result and
   operation IDs without restarting work. Receipts last up to 24 hours.
   Deleting a resource can remove its receipts sooner. If deletion is
   possible, check the current state before retrying a create request.
   Sending it again could recreate the resource.
3. For deliberate new work, inspect the target again and use a new key.
   If the first call had no key or its receipt may have expired, check
   deployment history before deciding whether to submit work again.

A `request_id_conflict` means the key already belongs to a different
request or account. Check what was sent before proceeding. After a
`generation_conflict` or `identity_conflict`, check the application ID
again, read the current manifest and generation, and review a new plan.
Never set `force` automatically to get past a conflict.

## Check deployments with an agent

1. Ask the agent to page through `list_applications` and call `list_previews`
   for each application. The application list leaves out previews.
   In `get_application`, a missing `drift` means there are no environment
   changes to report.
2. Ask for branch sync, runtime health and deployment progress separately.
   A refresh can be pending while the previous release is healthy.
   `get_environment_status` reports aggregate health. For replica counts
   by service, route readiness and the latest operation, use
   `get_environment_detail`.
3. After `apply_application`, follow every deployment in `operation_ids`
   and every `operation_id` in `deletions`. A save can start no work or
   affect several environments. The top-level `operation_id` only identifies
   the first deployment.
4. Poll each ID with `get_operation`. Stop on `succeeded`, `failed`,
   `cancelled` or `superseded`. A superseded deployment was replaced.
   Check which release is live before reporting success.
5. For each deletion, also keep its `environment_id`. Successful cleanup
   removes the operation itself. If `get_operation` returns `not_found`
   (404), call `get_application` with the saved ID. Verify that
   `data.environments` no longer contains that environment ID. If the
   application is hidden or missing, report that you couldn't verify
   deletion.

## Recover an environment and verify the release

First confirm the application, environment and outcome you requested.
Check that the agent has effective `apps:deploy` access to that application.
A listed tool may only be available for another application. If the agent
can't verify access, ask its owner to confirm both the agent's grants and
their own current access. Without confirmation, stop at a recommendation.

For a lost response, [replay the request](#retry-a-change-after-a-lost-response).
For a new recovery action, inspect `get_environment_detail` and choose a
new key. Check `application.generation`, `environment.run_state` and
`latest_operation` before choosing what to do.

- **Retry saved inputs.** After fixing a transient failure, use
  `reconcile_environment` if the latest operation still matches your
  intent. It returns an in-progress operation unchanged unless a running
  deletion has a recorded error, in which case it retries the deletion.
  Reconciliation can start a stopped environment.
- **Resolve fresh sources.** Use `deploy_environment` for a tracking
  environment. Pass the inspected generation as `expected_generation`
  alongside `id`. A promoted environment takes a release instead.
- **Return to an earlier release.** Only a promoted environment can
  accept a promotion, even if a plan succeeds elsewhere. Promotion reuses
  the release's images and renders the target's variables from that
  release's manifest, using current secret versions. For a tracking
  environment, or to recover the exact deployment with its pinned secret
  versions, recommend a [restore](../applications/restore.md) from the
  dashboard or `piquelctl env restore` with the deployment ID.

### Example — return blog production to yesterday's release

1. Find blog's ID and its production environment ID with `list_applications`.
   In `get_environment_detail`, verify that `environment.source.type` is
   `promoted`. Page through `list_deployments` using `next_cursor` as
   `cursor` to find yesterday's successful deployment. Match its `release`
   to the commit and images in `list_releases`. Confirm this is the
   release you want.
2. Call `plan_promotion` with production's ID and that release. Substitute
   the IDs you found for the example values.

   ```json
   {
     "id": "env-01a16b1282cf755287920502b5793cd2",
     "body": {"release": "rel-01a16d95e1627d5191c37f6cf0e8a041"}
   }
   ```

3. Review `data.changes`, `data.plan.actions` and `data.release.new_volumes`.
   New volumes start empty. Check `data.release.release.availability.state`.
   Images must be `present` or `pullable` by digest. Stop if availability
   is unknown, if `data.release.secrets` lists problems or if any
   `data.plan.diagnostics` entry has `blocking: true`.
4. Without `apps:deploy`, make no deployment call. For example, report
   “Blog production is still on the newer release. The requested release
   `rel-01a16d95e1627d5191c37f6cf0e8a041` has all images present and no
   blockers. I recommend a deployer review the changes and promote it
   to production. I made no changes.”
5. With permission and approval for that target, call `promote_environment`
   with the same `id` and `body.release`. Add the inspected generation as
   `body.expected_generation` and a fresh `idempotency_key` alongside `id`.
   Compare the returned `data.release_id` with the requested ID.
6. [Follow every operation](#check-deployments-with-an-agent). If one is
   superseded, inspect the replacement before drawing a conclusion.
   Use `get_deployment` with the environment ID and the deployment's
   operation ID as `deployment`. Look for `operation.state` of `succeeded`,
   `current_target: true` and the requested `release`.
7. Read `get_environment_detail` again. Check that `release` matches and
   `status.health_observed_at_ms` is later than the deployment's
   `operation.finished_at_ms`. Compare the age of that observation with
   `reconciliation.scan_interval_seconds`. If it's older than one scan
   interval or you don't know the interval, wait for a new observation
   before calling it fresh. A failed scan can leave the old timestamp
   in place. Confirm that `status.runtime_health` is `ready`, replicas are
   healthy and routes are ready. Report any mismatch or pending work.
   A healthy previous release alone cannot confirm recovery.

## Find output from a failed deployment

Give the agent `apps:read` for build history and `logs:read` for output
on the application. Looking up earlier actions in events also needs
`events:read`. The `read-only` preset includes all three.

1. Call `list_deployment_attempts` with the environment ID as `id` and
   the deployment ID as `deployment`. Retained outcomes come newest first.
   Follow `next_cursor` with `cursor` for older outcomes.
2. Call `get_operation_timeline` with the operation ID. Check the step's
   `attempt` and take its `build_id`. The timeline follows the current
   attempt. For an earlier attempt, use `list_events` with `operation_id`
   and look for the matching `attempt` and `action_id`. The
   `action_progressed` event with `detail.type` set to `build` has the
   same ID in `detail.build_id`.
3. Call `get_build_logs` with that number as `id`. Each page holds
   captured output in chronological order, starting with the newest page.
   To read older output, pass `previous_offset` as `before`. Set `stream`
   to `stdout` or `stderr` to read just that stream.
4. Check `expired` and `truncated`. An expired log was removed by retention.
   An empty page means no stored output matched the request. A truncated
   log lost some output.

To browse build history, call `list_builds` with `environment_id` for one
environment or `application_id` for all its environments. Records in
`data.items` include the numeric `id`, `operation_id`, service and, for job
runs, `job`. Pass `next_cursor` as `cursor` to read older records. If a
step has no recorded ID, the newest record for its service can belong to
a different attempt.

For output from service containers after rollout, use `get_environment_logs`.

## Check a quiet deployment

Call `get_operation_timeline` with the operation ID. Read the current
attempt's `running` and `retrying` steps. A `forecast` or `planned` step
has yet to start. A `wait_reason` of `build_queue` means the step needs a
build slot. With `build`, it has the slot and is waiting for the builder.

Compare `last_progress_at_ms` across calls. It advances on
[recorded activity](../reference/api.md#operation-timelines), including
stored build output. A quiet build can show `slow: true` once it
takes noticeably longer than its usual `expected_ms`. Silence alone cannot
tell you it is stuck. Look for a recorded `deadline_at_ms` and check the
outcome before reporting a timeout.

On failure, read the step's diagnostic and use its `build_id` for output.
The timeline's `retry_at_ms` gives the earliest automatic retry of the
operation. A step's `retry_at_ms` is for a request inside that step.
All three timestamps use Unix milliseconds.

## Change an agent's access

### In the dashboard

1. On the **Agents** page, select the agent. Its **Access** tab opens.
2. In the **Access** card, select **Edit grants**.
3. Change the permissions or applications, then select **Save grants**.

![An agent's Access tab: its owner, last MCP client and grants](../../images/accounts/agent-access.png)

### With piquelctl

Replace an agent's grants by its ID, from `piquelctl agent list`:

```console
$ piquelctl agent grant 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40 --preset read-only --app blog
01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40 agent claude (expires at 2027-01-09 10:12:31Z)
  apps:read on blog
  logs:read on blog
  events:read on blog
```

It takes the same `--preset`, `--permission` and `--app` as `agent create`,
and prints the agent with its new access. Narrowing an agent's access takes
effect at once and never asks for a passkey. Giving it a permission it didn't
hold needs a recent passkey sign-in, as creating it does.

## Reconnect an MCP client

If tools are missing after a grant change, ask the client to call
`get_effective_grants` and [check its access](#check-access-from-an-mcp-client).
If it has the right grants, refresh the client's tool list or reopen the
connection so it can request the list again.

If sign-in stopped working, open **Agents** and check the agent's status
and expiry on **Access**. With the CLI, run `piquelctl agent list` and
match the agent by ID. After a refresh, expired and revoked agents no
longer appear in either list.

- If you paused it deliberately, leave it paused until you want to
  [resume access](#pause-or-resume-an-agent).
- If the client asks you to sign in again, or its OAuth agent expired
  or was revoked, start sign-in from the client. [Approve a new agent](../networking/mcp.md#approve-on-the-consent-page)
  with a distinct name so you can recognize it later.
- If you set up the client with a manual token that expired or was
  revoked, [create a new agent](#create-an-agent) and replace the token
  in the client.

### Identify an old connection

If you have several agents with similar names, select the connection
you want to keep in your MCP client and ask it to call
`get_effective_grants`. Look for a new **Allowed** entry at that time
in each candidate's [activity](#see-what-an-agent-did). Reopen the tab
if you had it open when the client called the tool. With the CLI,
run `piquelctl agent activity <id>` for each ID.

Keep the agent that recorded the call. Another agent may still serve
a different client. Once you've checked where it's used, pause the old
agent and repeat the check on the connection you're keeping. Only
[revoke the old agent](#revoke-an-agent) when you're sure you no longer
need it. Revocation is permanent.

## Pause or resume an agent

Pausing an agent stops it at once, without losing it: piqueld refuses its
requests until you resume it, and ends its open streams, such as logs it was
following.

### In the dashboard

On the **Agents** page, select the agent, then **Pause**. Its status becomes
**Paused**. To let it act again, select **Resume**.

### With piquelctl

```console
$ piquelctl agent pause 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
Info: paused agent 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
$ piquelctl agent resume 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
Info: resumed agent 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
```

`piquelctl agent list` shows your agents, with `paused` next to the paused
ones:

```console
$ piquelctl agent list
01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40 agent claude (paused, expires at 2027-01-09 10:12:31Z)
  apps:read on blog
  logs:read on blog
  events:read on blog
```

`piquelctl agent show <id>` shows one. With `accounts:manage`,
`agent list --user <account>` lists another account's agents.

## See what an agent did

### In the dashboard

On the **Agents** page, select the agent, then open its **Activity** tab. It
lists the agent's part of the [audit trail](../operations/audit.md), newest
first. A new **Allowed** entry for `get_effective_grants` confirms the
agent called that tool. Routine reads such as a successful application
list don't appear.

**Last success** and **Last failure** show the latest audit entries you
can see for this agent, even when you filter the table. The latest refusal
or failure shows its HTTP status and any missing permission. **None visible**
can mean the agent made only routine reads, the record expired or the
request never identified the agent. With `accounts:manage` you can see
other accounts' agents. You also need `audit:read` to see their activity.
To check a connection now, call
`get_effective_grants` and reopen **Activity**.

Use **Outcome** to find the latest recorded request of each kind.
**Allowed** shows successful requests, **Denied** shows refusals, and
**Failed** shows requests that passed authorization but failed. Changing
the filter returns you to the newest matches. Select **Older requests**
to read further back.

![An agent's Activity tab: an allowed grant check, a service change and a refused application creation](../../images/accounts/agent-activity.png)

### With piquelctl

```console
$ piquelctl agent activity 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
2026-12-10 10:20:04Z  allowed  202 POST /api/v1/environments/{id}/deploy on environment env-01a16b1282cf755287920502b5793cd2 of app-01a16b1282cf755287920502b5793cd1  alice via agent  100.101.102.103
2026-12-10 10:19:58Z  denied  401 GET /api/v1/applications  alice via agent  100.101.102.103
```

Each line is one request, newest first, as
[`piquelctl audit`](../operations/audit.md) prints it: when, its outcome and
status, what it did and on what, and from where. Requests refused while the
agent was paused are listed too, as `denied` with status 401. `--limit` and `--cursor` page through older
requests. Your own agents' requests need no `audit:read`.

Run `piquelctl agent activity <id> --summary` for the same two outcomes.
To see the latest refusal for one agent, run
`piquelctl agent activity <id> --outcome denied --limit 1`.
Use `allowed` for a success or `failed` for a failure after authorization.

## Revoke an agent

Revoking an agent can't be undone: its token stops working for good.

### In the dashboard

On the **Agents** page, select the agent, then **Revoke**, and **Revoke
agent** to confirm. The dashboard returns to the **Agents** page, which no
longer lists it.

### With piquelctl

```console
$ piquelctl agent revoke 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
Info: revoked agent 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40 and what it issued
```

As with [revoking a token](cli-and-tokens.md#revoke-a-token), it also revokes
what was issued through the agent; agents can't issue credentials, so that is
usually nothing.

## Troubleshooting

- **An agent's requests are refused with `agent_paused`.** The agent is
  paused. [Resume it](#pause-or-resume-an-agent).
- **"agent lifetime exceeds this installation's auth.max_agent_days".** Choose
  fewer days in **Expires in days**, or pass a `--days` within the daemon's
  [`auth.max_agent_days`](../reference/daemon-settings.md#authmax_agent_days).
  The limit also applies to the default 30 days.
- **"agents cannot hold `apps:exec`"**, or another permission. Agents never
  hold it: leave out that `--permission`.
- **"the selection grants nothing agents can hold".** The preset you chose,
  such as `admin`, has no permission agents can hold. Choose another
  `--preset`, or give permissions with `--permission`.
- **A command fails with `reauthentication_required`.** Creating an agent,
  and widening its access, need a
  [recent passkey sign-in](cli-and-tokens.md#confirm-a-sensitive-action). Run
  it again without `--noninteractive` and confirm in a browser.
- **An agent is refused with `permission_denied` for something it was
  granted.** Your own account no longer holds that access, and agents never
  exceed it.
- **An agent stopped working and isn't listed anymore.** It expired, or
  someone revoked it. Create a new one.
