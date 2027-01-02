# Check iPhone workflow coverage

Use this inventory when a dashboard task changes. The baseline is the
66 merged mobile changes from
[#1458](https://github.com/sourceorigin-dev/piqueld/pull/1458) through [#1525](https://github.com/sourceorigin-dev/piqueld/pull/1525)
(`676771848af5`). Match a private build by its **Build** value. A merge
doesn't tell you which build is installed.

- **iPhone** describes the implemented path. **Browser** means the app
  opens another page. **Dashboard** means you go there yourself. For
  application, environment and deployment pages, **Share link** keeps
  the selected dashboard and port. The browser needs its own login.
- **Needs** gives the minimum daemon capability and
  [permission](../user/accounts/permissions.md). Routes below are relative
  to `/api/v1/` unless they start with `/`. Compare the
  [current API](../openapi-v1.json) with the installation's
  `/api/v1/openapi.json` and check the response fields.
  If a capability is missing, use that daemon's dashboard where available
  or update the daemon. A denied action still needs the grant.
- **Tests** links to [cases in the baseline](#evidence) that cover part
  of the row. A dash means no dedicated mobile test identified there.
  [Branch-only evidence](#branch-only-evidence) lists additional cases
  under review.
  **Follow-up** links to the remaining work, including acceptance checks
  for features you can already use. PR numbers identify the implementation.

## Profiles and access

The [sign-in minimum](mobile.md#supported-daemons) for every live workflow
is an initialized HTTPS dashboard at its configured origin with mobile
device approval (first nightly `v0.3.0-nightly.20261231T023119`). The
daemon must echo `client: mobile`. That version alone doesn't establish
support for later features. **Sample installation** works offline.

| Workflow | iPhone | Needs | Tests · Follow-up |
| --- | --- | --- | --- |
| First launch, navigation and refresh | Welcome, sample, four tabs with independent stacks, last data during refresh (#1459, #1463) | Local navigation, signed-in reads for live data | — · [PQD-518] |
| Sign in again or add a profile | **Browser** for dashboard passkey and approval (#1462). Only polling completes login | `auth/status`, `auth/device` start, poll and cancel, `auth/me` | [Sign-in] · [PQD-517] |
| Rename, switch, remove and revoke | **Profiles** and the account menu. If offline removal leaves sign-out unconfirmed, revoke on the dashboard | Keychain, `auth/me` and `auth/logout` for that session | [Profiles] · [PQD-520] |
| Lock the app | **Profiles** → **App lock** applies to every profile. Links wait for unlock | Face ID, Touch ID or the device passcode | [#1530] |
| Personal alerts | **Home** → account menu → **Alerts**. Switch on, test or stop alerts for this profile. A tap waits for unlock and asks before discarding edits | Registered relay, notification permission and `auth/phone-alerts` for the signed-in session | [Profiles], [#1543] · [PQD-331] |
| Register a passkey | **Browser** for invitation, enrollment or **Add a passkey** (#1491) | Dashboard registration link or signed-in account **Access** tab | — · [PQD-343], [PQD-520] |
| Confirm a sensitive change | **Browser** for passkey confirmation, then review and submit again (#1492) | Device confirmation for the same account, action and session plus the write grant | [Sign-in] · [PQD-343], [PQD-519] |
| Small screens, keyboard and accessibility | Rows stack as space shrinks or text grows. Shared controls expose labels and roles in both appearances (#1458, #1461) | iOS, no daemon for sample screens | — · [PQD-521] |
| Edit, cancel, discard or correct a failed save | Switch tabs without losing edits. Review stale values before saving and confirm before leaving a draft | Relevant write grant and current revision for versioned edits | [Drafts], [Writes] · [PQD-522] |

## Home and applications

Start with the [dashboard sidebar](https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-ui/src/browser/dashboard.rs).
Find the five **System** destinations under [Server](#server).

| Dashboard | iPhone | Needs | Tests · Follow-up |
| --- | --- | --- | --- |
| **Overview** | **Home** shows findings, active changes, fleet and pinned environments (#1460, #1465, #1469). **Home** and **Server** show pending ingress changes | Public `/health`, signed-in `system/readiness`, `apps:read` for `overview` and applications. Older replies can omit ingress | [Health], [Profiles], [Deployments] · [PQD-327], [PQD-520] |
| **Overview** setup | **Dashboard** for initial setup and the optional checklist, including hiding and restoring items. On iPhone use **Server** → **Health** → **Run checks** for problems, suggested fixes and the last confirmed daemon heartbeat | Setup session for initialization, own account for hidden items, `system:read` for `system/checks` | [#1534] · [PQD-343] |
| **Applications** | **Apps** searches applications and environments, filters status and creates an empty application (#1464, #1485) | `applications` with `apps:read` to list and `apps:create` to create. Creation alone grants no read access | — · [PQD-341] |
| **Builds** | **Activity** → **Builds and jobs** or an environment's history. Page back through runs and output (#1475) | `builds` with application read access, `logs:read` for output | — · [PQD-334], [PQD-344] |
| **Events** | **Activity** pages through history, searches and filters daemon events (#1474) | `events`, `events:read` per application or `system:read` for daemon events | — · [PQD-334] |
| **Errors** | **Activity** → **Failures**, then a diagnostic, logs or deployment (#1474) | Filtered events and `diagnostics/{id}` with the event's grant. Logs need separate access | — · [PQD-334], [PQD-344] |
| **Analytics** | **Deployment analytics** for the installation or an environment, including outcomes and step durations (#1476) | `analytics/deployments`, `events:read` | — · [PQD-344] |
| **Notifications** | **Server** → **Webhooks** for Slack, Discord and JSON destinations, categories, tests, removal, delivery history and retries | `notifications/destinations` read with `system:read` or `notifications:manage`, changes and tests with the latter. `system:read` for deliveries, `system:operate` to retry | [#1531] · [PQD-523], [PQD-343] |

### Application tabs

Open an application in **Apps**. Reads below need `apps:read`.
**Manifest** shows the saved application. Its configuration forms save
against the reviewed generation with `apps:write` and
`deploy=false`. Check the saved revision separately from the running
deployment. Enabling sync can trigger deployments on its own. Use the
dashboard to download TOML or restore the configuration last read from Git.

| Dashboard | iPhone | Needs | Tests · Follow-up |
| --- | --- | --- | --- |
| **Overview** | Environments, sources, revision and differences from the manifest (#1480) | Application detail with generation and drift | [Deployments] covers preview lookup · [PQD-341] |
| **Overview** previews | **Previews** shows branch and sync state. Create by branch and slot, redeploy, restore, delete or prune stale previews together (#1481) | Preview list, `previews:deploy` for deploy and restore, `previews:delete` for delete and prune | — · [PQD-339] |
| **Services** | Add, rename and remove services (#1513). Edit and reorder jobs before rollout (#1522), declare volumes and mount them (#1516) | Service creation, name and deletion, jobs, volumes and mounts | — · [PQD-341] |
| **Networking** | Edit service routes, redirects and visibility (#1514), exports and imports including preview access (#1523) | Routes, exports and imports | — · [PQD-342] |
| **Configuration** | Defaults, environment and preview variables, references in numeric fields (#1515, #1525), generated secret definitions (#1524) | Variables, typed service fields and generated secrets | [Variables] · [PQD-341] |
| **Configuration** secrets | **Secrets** lists names, sets or replaces values, changes environment access and deletes (#1487). Regenerate or delete generated values from the environment (#1524) | Application and environment secrets, `secrets:write` for values and access | [Writes] · [PQD-341] |
| **Releases** | **Releases** shows captured images and use across environments (#1482). For builds use **Activity** or an environment. **Dashboard** for builds scoped to the application | Application releases and build history | — · [PQD-339], [PQD-344] |
| **Events** | **Events** lists this application's history across environments and previews. Open a failure to inspect the diagnostic | `events` with application filter before pagination, `events:read` | [#1537] · [PQD-524] |
| **Settings** | Rename or delete with all environments and previews (#1488). Under **Manifest**, connect or disconnect Git, set branch, path and sync mode (#1489) | Name and repository edits, add `apps:deploy` to enable deploy on push. `apps:delete` for removal | — · [PQD-339], [PQD-341] |

### Service forms

Choose the service under **Manifest**. All four dashboard tabs use the
same configuration save described above.

| Dashboard | iPhone | Needs | Tests · Follow-up |
| --- | --- | --- | --- |
| **Image & process** | Image or Git build, Dockerfile, context, arguments and target (#1519), command and arguments (#1517), replicas and limits (#1486) | Source, process, replicas and resources | [Writes] · [PQD-341] |
| **Configuration** | Environment variables (#1517), file and secret mounts (#1518), persistent mounts (#1516) | Environment, files, secrets and mounts | — · [PQD-341] |
| **Rollout** | Health checks and startup dependencies (#1520), rollout order and monitoring (#1486) | Health check, dependencies and rollout | — · [PQD-341] |
| **Security** | User, capabilities, privileges, read-only filesystem and telemetry receiver (#1521) | Security and receives-telemetry. Grant the environment access separately | — · [PQD-341] |

## Environments

The [tab lists](https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-ui/src/application/mod.rs)
also apply to previews. The daemon checks access in the selected
application. `apps:deploy` includes `previews:deploy` and `apps:delete`
includes `previews:delete`. Preview deploy access also allows preview logs.

| Dashboard | iPhone | Needs | Tests · Follow-up |
| --- | --- | --- | --- |
| **Overview** | Runtime, replicas, addresses and problems (#1467), release, volume bindings and private link consumers (#1471) | Environment detail and status, `apps:read` | [Deployments] covers lookup · [PQD-342] |
| **Overview** actions | Confirm deploy of the saved revision, stop and start (#1472). **Dashboard** for manifest preview, one-off branch or commit and rebuilding every image | `applications/plan` with `apps:write` for preview. Environment deploy, stop and start with `apps:deploy` | [Writes] · [PQD-335] |
| **Overview** promotion | **Review promotion** checks a deployment or captured release against its destination before submitting (#1483) | `environments/{id}/promote/plan` with `apps:read`, `environments/{id}/promote` with `apps:deploy` and expected generation | [Writes] · [PQD-339] |
| **Deployments** | Page through history (#1470), inspect a run, retry the latest failure or restore an eligible success (#1472) | `apps:read` for deployments, `apps:deploy` for reconcile and restore. Preview restore uses its own endpoint | [Deployments], [Writes] · [PQD-335] |
| **Logs** | Filter service, stream and time, search, share, pause and resume. Live buffer keeps 3,000 lines (#1473, #1477) | `logs:read` for logs and the event stream. Refresh for recent output if streaming fails | [Stream], [Lines] · [PQD-334], [PQD-520] |
| **Traffic** | Choose period and metric, inspect requests, visitors, errors and routes (#1479) | Environment traffic report, `logs:read`. Check counting and retention for missing periods | — · [PQD-344] |
| **Terminal** | Choose service, shell or command, keyboard controls, sessions, search and disconnect (#1478). Closing a session can leave the command running | Running replica, exec WebSocket, `apps:exec` | — · [PQD-344], [PQD-520] |
| **Events** | Environment history including previews, with links to diagnostics and deployments (#1474) | `events` by environment, `events:read` | — · [PQD-334] |
| **Settings** | Application **Settings** creates environments, changes source, branch, sync, route visibility and rollback, renames or deletes (#1488). Preview menu handles deletion (#1481) | `apps:write`, add `apps:deploy` to opt into push deployment and `apps:delete` to rename. Delete needs `apps:delete` | [Writes] · [PQD-339] |
| **Settings** telemetry | Allow or withdraw receipt separately from selecting a receiver service (#1488) | Environment telemetry grant, `telemetry:grant` | — · [PQD-343] |

### Deployment tabs

Open a deployment with `apps:read`. For a lost write response, refresh
the environment and check its latest operation before considering a retry.

| Dashboard | iPhone | Needs | Tests · Follow-up |
| --- | --- | --- | --- |
| **Timeline** | Step result, duration, retries and waits (#1466). Missing or expired history leaves the result visible | Operation timeline | [Deployments] · [PQD-334] |
| **Details** | Revision, source, failure and links to service logs and build output (#1461, #1475) | Deployment detail, `logs:read` for output | [Deployments] · [PQD-334] |
| **Snapshot** | **Configuration** shows captured services, jobs, variables and warnings (#1484) | Rendered deployment or the captured template while waiting for Git | [Deployments] covers isolation of detail fields · [PQD-341] |
| **Attempts** | **Earlier attempts** and their events (#1466, #1474) | Deployment attempts, `events:read` for events by operation and attempt | — · [PQD-334] |

## Server

| Dashboard | iPhone | Needs | Tests · Follow-up |
| --- | --- | --- | --- |
| **Daemon status** | **Health** for dependencies, version, resource use and checks (#1468). **Capacity** for images and previews (#1500) | Signed-in status and readiness. Server shows these screens with `system:read` for resources, capacity and checks | [Health] covers readiness · [PQD-343] |
| **Daemon status** volumes | **Volumes** finds detached data, reattaches or deletes it (#1498) | Volume inventory with `system:read`, `system:operate` to change it, also `apps:write` on attach | — · [PQD-343] |
| **Settings** | **Daemon settings** and the [connections below](#settings-and-connections) | System settings and integration APIs | — · [PQD-343] |
| **Accounts** → **Profile**, **Access** | **People and agents** edits identity, grants, passkeys, sessions and tokens. Revoke individually, **Sign out everywhere** or delete an account (#1490, #1493) | `auth/directory` and `auth/manage`, own account or `accounts:manage` for others. Grant changes require management authority | [Sign-in] covers confirmation only · [PQD-343] |
| **Accounts** invitations and credentials | Issue and revoke invitations, enrollment links and tokens (#1494). [Passkey registration](#profiles-and-access) continues in the browser | Full login, `accounts:manage` for invitations and other accounts' enrollment. Recent proof and sufficient grants | — · [PQD-343] |
| **Agents** → **Access**, **Activity** | Issue a scoped agent token, edit grants, pause, resume, revoke and inspect requests (#1490, #1493, #1494). **Dashboard** for client-specific OAuth setup and consent | Full login and delegated grants to issue. Own or managed credentials, audit access for requests | — · [PQD-343] |
| **Audit** | **Audit trail** pages, searches, filters by outcome or credential and verifies integrity (#1495) | `audit` for own requests, `audit:read` for all and `audit/verify` | — · [PQD-343] |
| Sidebar **Updates** | Read notes and history, check, update, follow restart, roll back or restore a database backup (#1496, #1497). Host-managed builds update on the host | `system/updates`, `system:read` to view and `system:operate` to act | [Notes], [Writes] · [PQD-343] |

### Settings and connections

Read with `system:read` or `settings:manage` and change with
`settings:manage` unless noted. Check host overrides before editing.
Under **Server**, look for the connection by name.

| Dashboard tab | iPhone | Needs | Tests · Follow-up |
| --- | --- | --- | --- |
| **General**, **Resources**, **Retention** | Search, edit, remove a limit or reset a setting. Review pruning and interruption warnings (#1499) | `system/settings` with per-key overrides | — · [PQD-343], [PQD-522] |
| **Networking** | Ingress settings, MCP and webhook hostnames, public IPs, DNS record preview and reset (#1501), certificates and ACME account (#1503) | Settings, addresses, public DNS and ACME | — · [PQD-342] |
| **Networking** dashboard address | Check the move, restart, copy the enrollment link and register at the new origin (#1510). Roll back from the host | Dashboard address check and change, recent passkey proof and administrator sign-in to finish | — · [PQD-342] |
| **Connections** → DNS | Add, replace or delete provider accounts and refresh checks (#1502) | DNS providers, `system:operate` for refresh | — · [PQD-342] |
| **Connections** → Tailscale | Manage dashboard node and OAuth client, inspect health, disconnect (#1507). **Browser** for node sign-in | Tailscale status, tailnet and tailnet services | — · [PQD-342] |
| **Connections** → Cloudflare | Create, import, reconnect or remove a tunnel, switch to ports or turn off public traffic (#1508) | Tunnel, provider accounts and ingress settings | — · [PQD-342] |
| **Connections** → GitHub | **Browser** for GitHub App creation and repository selection. Inspect deliveries, toggle pushes or disconnect in the app (#1505) | `github`, check, app and webhook operations, dashboard **Connections** tab | — · [PQD-341], [PQD-519] |
| **Connections** → SSH and builds | Manage repository keys and check access (#1506). Connect, check or disconnect a remote builder (#1504) | SSH repositories and build machine. `system:operate` for builder check | — · [PQD-341] |
| **Connections** → telemetry | Configure, test and remove an external collector (#1509) | Telemetry export and test | — · [PQD-343] |
| **Host** | Search **Host configuration** (#1500). Edit on the host | `system/configuration`, `system:read` only | — · [PQD-343] |

## Evidence

Run `just ts-check` from the checkout root. These mobile unit tests use
fixtures, including fake transport and storage. A link identifies the
assertion to inspect, even when several screens use the same code.

| Test | What it establishes |
| --- | --- |
| [Sign-in] | Origin and approval code, polling, expiry, cancellation and account and action checks during confirmation |
| [Profiles] | Overlapping IDs, cancelled reads, selection, pins, revocation, offline removal and storage failure |
| [Health] | Readiness failure with live HTTP, ingress, denial and revoked session |
| [Deployments] | Finding and preview resolution, selected origin, missing timeline and access loss |
| [Writes] | Stale target and lost stop reply, restore and promotion IDs, service edit without deploy, rename grants, environment policy, secret access and rollback changing to a restore |
| [Stream], [Lines] | Resume parameters, split UTF-8, access loss and structured line display |
| [Variables], [Notes] | Typed text round trips and release note formatting |

### Branch-only evidence

These cases are outside the baseline. Use the issue or review link
to check the revision and its results. A test file alone does not
establish a passing run or support in an installed build. The
[automation plan][PQD-515] tracks acceptance across branches.

| Work | Cases to inspect in review |
| --- | --- |
| [PQD-331] · [#1360], [#1543] | `profiles.test.ts` adds per-profile alerts, lost replies and sign-out during a change. `alertRouting.test.ts` checks unlock and profile selection. Actual push delivery needs a separate check |
| [PQD-332] · [#1534] | `installationCheck.test.ts` distinguishes the last confirmed daemon heartbeat from current readiness |
| [PQD-345] · [#1530] | `LockTests` simulates enrollment changes, cancellation, relaunch and passcode fallback |
| [PQD-351] · [#1542] | `simulation.test.ts` and `SampleRecoveryTests` exercise an offline repair, deployment and reset without using a saved login |
| [PQD-512] · [#1526] | `health.test.ts` adds pending ingress on **Home** and **Server**, mixed failures and the fallback for daemons without `readiness` |
| [PQD-516] · [#1539] | `strictness.test.ts` exercises lint failures for unsafe transport and unhandled promises. `configuration.ts` checks mismatched edit bodies at compile time |
| [PQD-517] · [#1527] | `session.integration.ts` uses disposable HTTPS daemons for device approval, overlapping IDs, revoked access and a lost create reply |
| [PQD-518] · [#1528] | `SampleTests` checks a standalone build's revision, cold launch, sample network requests, prompts, failed deployment and return from background |
| [PQD-519] · [#1533] | `writes.integration.ts`, `administration.integration.ts` and `WritesTests` cover save versus deploy, conflicts, lost replies, promotion, restore, passkey confirmation and a simulated GitHub App handoff |
| [PQD-520] · [#1540] | `lifecycle.integration.ts` and `LifecycleTests` exercise overlapping profiles, links, reconnection, log rotation, revoked access and terminal sessions |
| [PQD-521] · [#1544] | `AccessibilityTests` checks a small screen, Dynamic Type, light and dark appearances, focus after dismissal, failure details, editor confirmation and terminal controls |
| [PQD-522] · [#1538] | `drafts.test.ts` exercises a service and a privileged setting through refresh, validation, discard and save |
| [PQD-523] · [#1531] | **Server** → **Webhooks**. `webhooks.test.ts` uses a loopback receiver for delivery and redaction. `WebhookTests` checks read-only destinations, the secure field and the duplicate warning |
| [PQD-524] · [#1537] | **Apps** → application → **Events**. `events.test.ts` checks interleaved histories, an older preview match, overlapping profiles and access loss. `ApplicationEventsTests` follows a diagnostic and a deployment |

The Swift suites need the simulator runner in [#1528]. To check the
webhook retry warning, use a checkout containing both [#1528] and [#1531]
and run `just mobile test-ios WebhookTests` on a Mac. For application
history, use [#1528] with [#1537] and select `ApplicationEventsTests`.
The TypeScript cases in the two feature reviews run independently of Xcode.

### Browser handoffs

Use a disposable dashboard on a non-default HTTPS port. Check the
destination and what happens after dismissal separately.

1. For [passkeys](https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-mobile/src/passkeys.tsx),
   open an invitation or enrollment link. Check its origin and
   `/dashboard/auth` path. Close the sheet. Only the address should be
   filled in. From an existing account, **Add a passkey** should open
   that account's **Access** tab and refresh the profile on return.
2. For [GitHub App creation](https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-mobile/src/github.tsx),
   start without an app. **Connect on the dashboard** should open
   `/dashboard/settings?tab=connections` on the selected origin. Close
   without connecting, then repeat with a simulated connection. Check
   that the refreshed status reflects the daemon's answer in both cases.

The [account tests](https://github.com/sourceorigin-dev/piqueld/blob/main/tests/playwright/tests/auth.spec.ts)
and [GitHub return test](https://github.com/sourceorigin-dev/piqueld/blob/main/tests/playwright/tests/settings.spec.ts)
exercise the dashboard side. Neither drives the iOS browser sheet.
See the [branch-only cases](#branch-only-evidence) for the simulated
GitHub App flow and focus after dismissing an invitation. Verify real
passkey registration and GitHub App creation separately.

### Simulator and field reports

The merged stack reports simulator runs with sample or mock data.
For example, [#1497](https://github.com/sourceorigin-dev/piqueld/pull/1497)
simulated a restart. [#1491](https://github.com/sourceorigin-dev/piqueld/pull/1491)
and [#1505](https://github.com/sourceorigin-dev/piqueld/pull/1505) leave
real registration and GitHub App creation unverified.

[PQD-327] records an earlier standalone build on iPhone 16, with passkey
sign-in, session persistence and Tailscale recovery. Those observations
predate this baseline. For a [private build check](mobile.md#verify-a-private-build),
record the revision, iOS and daemon versions, grants, fixture and result.
Keep physical confirmations separate, including the real passkey prompt
and tailnet path. Omit credentials, private links and one-time values.

### Outstanding acceptance checks

Check the results for the build you intend to use. Keep the issue open
for any missing cases, even when a related test passes.

- Check a mismatched edit body against the compiler [PQD-516]. Exercise
  an unsupported daemon capability and denied writes [PQD-517].
- Match the installed revision to the simulator report [PQD-518]. Check
  job and volume effects, cleanup retries and cancellation without replay
  [PQD-519]. Check gaps in live logs and terminal resizing across a trip
  to the background [PQD-520].
- Check VoiceOver order, traits and focus on return [PQD-521]. Confirm
  that secret inputs stay out of persisted drafts and diagnostics [PQD-522].
- Confirm webhook delivery and retry against a disposable receiver
  [PQD-523]. Open an event after its target is deleted and check which
  history remains available [PQD-524].
- Check ownership and dependencies before removal, denied network changes
  and reconnection after a dashboard move [PQD-342].

## Update the inventory

```console
git diff --stat origin/main...HEAD -- apps/piqueld-ui apps/piqueld-mobile docs/openapi-v1.json
```

From the checkout root, review both clients and the API in your branch.
Check local edits with `git status --short` too.

1. Find the dashboard destination and tab, including its forms, history,
   bulk actions and reverse actions. Check [affected surfaces](surfaces.md)
   and the [daemon guard](architecture/authorization.md#trace-a-permission-change).
2. In the same change, record the iPhone path, browser handoff or
   dashboard fallback. Give the required capability and grant. Link
   outstanding work. If the row still applies, explain why in the pull
   request.
3. Link the smallest [test](contract-coverage.md) that proves the change.
   When a review lands, update the baseline and affected rows. Replace
   its branch-only entry with links to the merged cases. Record results
   for the actual build separately from the implementation.
4. Run `just docs` from the checkout root. It checks local links, including
   the linked test files. Review the rendered tables in
   `target/book/dev/mobile-workflows.html`.

[Sign-in]: https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-mobile/test/signIn.test.ts
[Profiles]: https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-mobile/test/profiles.test.ts
[Health]: https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-mobile/test/health.test.ts
[Deployments]: https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-mobile/test/deployments.test.ts
[Writes]: https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-mobile/test/commands.test.ts
[Stream]: https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-mobile/test/follow.test.ts
[Lines]: https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-mobile/test/logLine.test.ts
[Variables]: https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-mobile/test/variables.test.ts
[Notes]: https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld-mobile/test/releaseNotes.test.ts
[PQD-327]: https://linear.app/sourceorigin/issue/PQD-327
[PQD-331]: https://linear.app/sourceorigin/issue/PQD-331
[PQD-332]: https://linear.app/sourceorigin/issue/PQD-332
[PQD-334]: https://linear.app/sourceorigin/issue/PQD-334
[PQD-335]: https://linear.app/sourceorigin/issue/PQD-335
[PQD-339]: https://linear.app/sourceorigin/issue/PQD-339
[PQD-341]: https://linear.app/sourceorigin/issue/PQD-341
[PQD-342]: https://linear.app/sourceorigin/issue/PQD-342
[PQD-343]: https://linear.app/sourceorigin/issue/PQD-343
[PQD-344]: https://linear.app/sourceorigin/issue/PQD-344
[PQD-345]: https://linear.app/sourceorigin/issue/PQD-345
[PQD-351]: https://linear.app/sourceorigin/issue/PQD-351
[PQD-512]: https://linear.app/sourceorigin/issue/PQD-512
[PQD-515]: https://linear.app/sourceorigin/issue/PQD-515
[PQD-516]: https://linear.app/sourceorigin/issue/PQD-516
[PQD-517]: https://linear.app/sourceorigin/issue/PQD-517
[PQD-518]: https://linear.app/sourceorigin/issue/PQD-518
[PQD-519]: https://linear.app/sourceorigin/issue/PQD-519
[PQD-520]: https://linear.app/sourceorigin/issue/PQD-520
[PQD-521]: https://linear.app/sourceorigin/issue/PQD-521
[PQD-522]: https://linear.app/sourceorigin/issue/PQD-522
[PQD-523]: https://linear.app/sourceorigin/issue/PQD-523
[PQD-524]: https://linear.app/sourceorigin/issue/PQD-524
[#1360]: https://github.com/sourceorigin-dev/piqueld/pull/1360
[#1526]: https://github.com/sourceorigin-dev/piqueld/pull/1526
[#1527]: https://github.com/sourceorigin-dev/piqueld/pull/1527
[#1528]: https://github.com/sourceorigin-dev/piqueld/pull/1528
[#1530]: https://github.com/sourceorigin-dev/piqueld/pull/1530
[#1531]: https://github.com/sourceorigin-dev/piqueld/pull/1531
[#1533]: https://github.com/sourceorigin-dev/piqueld/pull/1533
[#1534]: https://github.com/sourceorigin-dev/piqueld/pull/1534
[#1537]: https://github.com/sourceorigin-dev/piqueld/pull/1537
[#1538]: https://github.com/sourceorigin-dev/piqueld/pull/1538
[#1539]: https://github.com/sourceorigin-dev/piqueld/pull/1539
[#1540]: https://github.com/sourceorigin-dev/piqueld/pull/1540
[#1542]: https://github.com/sourceorigin-dev/piqueld/pull/1542
[#1543]: https://github.com/sourceorigin-dev/piqueld/pull/1543
[#1544]: https://github.com/sourceorigin-dev/piqueld/pull/1544
