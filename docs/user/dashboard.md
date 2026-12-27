# Application dashboard

Use the dashboard to change what an application runs and check what each
environment is serving. Start with **Applications** and select a name.

| I want to… | Open |
| --- | --- |
| [Add my first service](getting-started/first-app.md) | The application's **Services** tab |
| [Check a change before it goes live](#review-a-change-before-deploying) | **Preview** on the application or the selected environment |
| [Try a branch in its own environment](#work-with-previews) | **New preview** on **Overview** for an application connected to Git |
| [See what production runs](#inspect-a-deployment) | **production** → **Deployments** |
| [Read container output](#read-service-logs) | The environment's **Logs** tab |
| [Investigate a warning](#what-needs-attention) | **Overview** in the sidebar → **Needs attention** |

**Preview** shows a plan. **New preview** creates a running copy of the
application. Use the plan if you only want to see what would change.

## Create and edit an application

Create an application with **New application**, then add its services and
volumes. Open a service to edit its image, Git build, replicas, environment
variables, command, mounts, files, health check, startup dependencies,
rollout or resource limits. Each settings group has its own **Save changes**
button. Lists of routes, links, jobs and volumes save each change as you
make it. Saving leaves running containers alone.

## Review a change before deploying

**Preview** opens a dialog for the selected environment and revision.
**Configuration changes** marks each field as **Added**, **Changed** or
**Removed**. The preview matches settings by name and skips unchanged list
items. A minus marks the previous value and a plus marks its replacement.
Expand **Hidden or empty service settings** to see fields added with
empty or protected values. **Variable values** shows what the plan uses.
The dialog also shows planned actions by stage,
rollout order and monitor window for each service, and any warnings.
When network, volume and service changes depend on image resolution or
builds, the dialog says which actions piqueld can only plan during
deployment. For a saved manifest, select **Deploy to \<environment>** to
continue or close the dialog without deploying. Image tags and runtime
state can still change before deployment.

For an environment that follows a Git branch, the preview is read-only.
It shows the last known configuration. **Deploy** fetches the repository
again, so it can pick up changes made since the preview. To deploy a
specific commit, close the preview and select **Deploy revision**.
Under **Deploy**, choose **A commit**, then enter the full commit hash
and select **Deploy**.

![The deployment preview for hello in production, with the saved revision, changes and deploy button](../images/getting-started/deployment-preview.png)

**Deploy** captures the saved configuration
in a persisted deployment and applies it. Both buttons require all local edits
to be saved or discarded. Every deployment supersedes pending work and
refreshes image resolution, including when configuration has not changed.
Completed deployments retain their terminal state in history.
Retries use the captured deployment, not subsequent configuration edits.

## Find your way around

The piqueld logo links to the home page. The sidebar groups Overview,
Applications, and Builds; the Observe section (Events, Errors, Analytics,
Notifications); and the System section (Daemon status, Settings, Accounts,
[Agents](accounts/agents.md), Audit). Notifications and Daemon status need `system:read`. Settings
needs `system:read`, or `settings:manage`, which alone shows every tab but Host;
retrying a failed notification delivery needs `system:operate`, and changing
a [daemon setting](operations/settings.md) `settings:manage`.
Notifications lists [destinations](operations/notifications.md) and
deliveries. With `notifications:manage` it adds, edits, tests and deletes
destinations: their kind, URL (write-only), categories with an optional message
each, applications and previews.
Settings has six tabs. **General** holds update checks, registration with
the [push relay](operations/push-relay.md), token and agent lifetimes and
reconciliation, and links to Notifications and Agents.
**Networking** holds the [ingress switches](operations/settings.md#serve-deployed-routes),
the **Addresses** card, which shows the dashboard's address and sets the
[public MCP hostname](networking/mcp.md) and the
[webhook hostname](networking/webhooks.md), the
[public addresses](networking/dns-records.md#set-the-public-addresses) public routes' records point at, and the
[certificate authority](networking/wildcards.md#choose-the-certificate-authority) DNS-01 certificates come from.
**Connections** lists the [GitHub App](applications/github.md),
[SSH repositories](applications/git-builds.md#read-private-repositories-over-ssh), DNS
providers, the [Cloudflare Tunnel](networking/cloudflare.md#create-the-tunnel),
the [dashboard’s tailnet node](networking/tailscale.md),
[Tailscale Services](networking/private-routes.md#use-a-tailscale-service-instead-of-a-domain),
the [build machine](applications/build-machine.md) and the
[telemetry collector](operations/telemetry.md#set-the-collector-from-the-dashboard).
With `settings:manage`, you can connect or disconnect them. **Resources**
limits builds, previews, Git checkouts and local snapshot uploads. **Retention** controls
how long to keep history and images. **Host** shows what only the
configuration file sets, such as the HTTP listener and the Docker socket. Links to the former **Integrations** tab open **Connections**.
The sidebar footer links to **Documentation** and shows daemon connectivity and the signed-in account with a sign-out
button. On a narrow screen, such as a phone, the sidebar is a bar at the top
whose **Menu** button opens the navigation and the footer.

On **Overview**, select a [finding](#what-needs-attention) under **Needs attention** to open the
failed deployment or the affected environment or preview. The count covers
all findings you can read. One environment can have several. The list shows
up to 50, failed deployments first and newest observations first within each
group. The home page and Applications show the five most recent deployments
across applications, the latest of each environment; each row opens that
deployment in its environment's history.
With `system:read`, Overview also lists what is left to
[set up](#finish-setting-up).
Daemon status also runs the [installation checks](reference/cli.md#installation-checks)
when it opens and on demand, showing each with its next step, and lists the
[detached volumes](applications/volumes-and-files.md#delete-a-detached-volume)
no environment binds, such as those of deleted environments, each with a **Delete** button for accounts with
`system:operate`. Select **Updates** on **Daemon status** to check the
[release channel](operations/updates.md), install a build, roll back or
restore a database backup. **Check for updates** at the foot of the sidebar,
which reads **Update available** while a new build is out, opens the same
dialog from any page. The dialog stays open
through the restart and the dashboard reloads on success. Changing a public
hostname on **Settings** restarts piqueld too: the same dialog shows the
restart, and closes once piqueld answers again.

## Open an application or environment

Applications also has a clickable directory with each application's health (its
least healthy environment) and last deployment time. Select **Find
applications** to filter by application name, environment name or health.
Press Escape to clear the search.

An application's page holds its shared configuration and history across all
of its environments. Saving changes future deployments of every environment;
running deployments keep their captured configuration. Its first tab,
**Overview**, lists the environments under **Environments** with their health and latest deployment, deploys any one
of them, and creates new ones, including for an application with no
environments. Clicking anywhere on an environment's row opens its own page,
`/dashboard/applications/<app>/environments/<environment>`, with a breadcrumb
back to the application. Its Overview shows the runtime status; its other tabs
are Deployments, Logs, [Traffic](operations/traffic.md), Terminal, Events, and
Settings, which holds the environment's variables, secrets and source, and
renames or deletes the environment. The **Mounted secrets** card on its Settings tab lists each secret the
manifest it deploys mounts and where the value comes from: generated for the
environment, the application's secret store (with its version), missing from the
store, which would fail the next deploy with `secret_missing`, not allowed by the
secret's access list, which would fail it with `secret_access_denied`, or discarded by key recovery, which fails it with
`secret_unavailable` until the value is replaced. A promoted environment not
promoted into yet lists what the release its source runs mounts. Below it, the
application's secret store works as on the application's Configuration tab, limited to the
secrets this environment may mount or mounts; a new secret saved there may be mounted by
this environment only, unless its access is changed. Then the environment's generated values
can be regenerated for the next deployment, or deleted so a later deployment
generates new ones. Deletion confirms the environment
name, detaches its volumes, keeping their data, and leaves the application and other
environments intact; **Retry deletion** resumes cleanup when needed. An
environment page whose environment no longer exists says so rather than showing
another environment.

## Run a command

The **Terminal** tab of an environment or preview runs a one-off command in a
running task of one of its services, like
[`piquelctl app exec`](reference/cli.md#running-commands). It needs
[`apps:exec`](accounts/permissions.md#application-permissions) on the
application. Choose a **Service**, enter a **Command** (`/bin/sh` by default)
and select **Run**. The command is split into arguments with shell quoting, but
no shell runs it unless you name one.

**Interactive terminal**, on by default, gives the command a terminal the size
of the tab: what you type, paste and resize reaches the command. Without it, the
command gets no input and its output is shown as is. The terminal shows 16
colors from the dashboard's palette, with other colors shown as the nearest of
them, and keeps 5000 lines of history for the mouse wheel. To copy, select text
and copy it as you would anywhere else. Ctrl+Shift+V or Command+V pastes. On
macOS, Option types characters, as in Terminal.app, rather than acting as
Meta; with arrows and other named keys it still acts as Meta.

When a command can't start, the tab shows the daemon's reason, such as
"Service has no running task". Once the command ends, it shows its exit code.
Switching tabs keeps the session. **Disconnect**, running another command, or leaving the
page stops the output, but the command may keep running in the task, as when
`piquelctl` ends early. History records the command's start and exit, never the
command.

## Work with previews

The **Previews** section of the application's **Overview**, below its
environments, lists the application's
[previews](reference/manifest.md#previews), never shown among its
environments. Its list has a dashed outline and each row leads with a branch
icon, to tell previews from environments. Each row shows the preview's branch,
slug, slot, branch state (exists, moved or gone, with shortened commits; local
while it runs a local snapshot, with the branch head or "never pushed"; or unknown with the repository error), and
status (or **Deleting**) with its status message on hover. A **Bounded**
badge marks a preview whose deployment runs a service with the
[`previews`](reference/configuration.md#previews) default limits or fewer replicas than
its manifest asks for, listed on hover. It also shows whether pushes
redeploy it, with the commit sync last deployed or found.
The list loads when the tab opens and on **Refresh**, not on a timer, since
each load reads the repository's branches. **New preview** asks
for a branch and an optional slot, which tells apart several previews of one
branch (one per agent, say), then opens the preview's deployments; for a
preview of that branch and slot that already exists, it opens it without
redeploying. It is disabled until a manifest repository is connected on the
**Settings** tab.
**Delete** confirms, then deletes the preview with every volume it created and
their data. **Prune gone** confirms, then deletes every preview whose branch
was gone when the list loaded; the daemon checks each branch again, keeps any
it can no longer confirm gone, and deletes nothing while the repository cannot
be read. None of them needs a saved revision, so unsaved edits elsewhere on the
page don't block them.

Each row opens the preview's page, which has an environment page's tabs.
Its Overview shows the preview's branch, slot, slug, and ID, with its branch
state, what it deploys and its bounds read on load and on **Refresh**, then its
runtime and URLs. Its Settings tab shows its variables rendered for previews,
its secrets, and a card to delete it.
**Deploys** is the head of its branch, or, after `piquelctl preview deploy
--local`, the local snapshot's commit and the base it was uploaded against,
with what **Redeploy branch head** does then. **Redeploy branch head** always
deploys the head of its branch from the repository, replacing a local snapshot;
for a branch never pushed it fails until the branch is pushed. Snapshots are
only uploaded from a worktree with the CLI. Deployment history shows a local
snapshot's origin as "Local snapshot \<commit> on \<base>".

## Deploy or stop an environment

**Preview** and **Deploy to \<environment>** on an environment page target that
environment. On the application page they target its only environment; with
several, **Deploy** opens a list of every environment, each with its own **Deploy** or
**Promote from \<source>** button; with none, **Deploy** opens the **Create
environment** dialog. On an environment's own page the button is just **Deploy**. Deployment actions
are disabled for deleting environments. Preview uses the saved manifest
for an environment following the branch
`spec.manifest` names, once the application has read a manifest from it (it is
deployed until a push changes the manifest there). For one that follows another
branch, it uses the one last fetched from it, so Preview is disabled until its first
deployment. When the manifest builds a service from Git, **Rebuild** deploys
like **Deploy**, but [builds every image
again](applications/git-builds.md#build-an-image-again) instead of reusing the
images of unchanged builds. An environment following a branch also offers
**Deploy revision**.
It deploys the manifest on the head of another branch of the application's
repository, or on a commit given by its full hash, once, like
`piquelctl env deploy --branch` or `--commit`. Nothing is saved: the
environment's next deployment, or a push to its branch when it deploys on push,
returns to its own branch. A service's Logs tab reads the only
environment's logs, or links to each environment's logs.

A deployed environment's page also offers **Stop**, which confirms, then
[stops](reference/api.md#stopped-environments) it: the gateway withdraws its routes and
its services scale to zero, keeping their configuration and volumes. Its
health then shows **Stopped** on its page, in the Environments list, and on the
application, and its Source card says pushes don't deploy it. **Start** runs it
again, as does deploying or promoting into it. Previews have no Stop; delete
them instead.

A promoted environment never builds, so its page and its Environments row offer
**Promote from \<source>** instead of Preview and Deploy, and its source's page
offers **Promote**, before Deploy, listing the environments promoted from it, each
with its own **Promote from \<source>** button. Either first plans the promotion of
its source environment's current release and shows it: where the release comes
from, the release itself (commit, each service's image, availability), the
changes against the environment's current deployment, new (empty) volumes, the
runtime actions, and every secret that is missing or that the environment may
not use. **Promote release** is disabled while a secret is listed or the
release's images were removed, and promotes
exactly the source deployment that was planned: if the source deployed again
meanwhile, the daemon refuses it (`promotion_source_changed`) and the dialog
shows why.

## Inspect a deployment

An environment's or preview's **Deployments** tab lists its deployments, newest
first, twenty at a time, with **Load older deployments** for the rest. Each row
shows when the deployment was **Created** under its title. The title tells you
what started it, such as "Deployment" for a build from the environment's source,
"Promotion from \<environment>", "Restore", "Automatic rollback" or "Release
redeployed". The row also shows the branch and commit, configuration revision
and whether this is the **Current target** or **Last successful** deployment.

If piqueld retries a deployment, the creation time stays the same. For example,
**Attempt 2** on a promotion can mean piqueld repaired drift in the same release.
The finish time and duration belong to the latest attempt. While it runs, the
row shows steps completed, estimated time left and a segment per step.

Select a row to open the deployment's own page, whose address you can share or
bookmark. Its header has its state, where it came from, its commit, revision
and release, and its progress (see [deployment
timelines](#deployment-timelines)). Its tabs show its steps (**Timeline**), its
operation's fields and why it failed (**Details**), the configuration it
captured (**Snapshot**), and each time piqueld tried it (**Attempts**).
When its latest attempt failed, the page says above its tabs where the attempt
stopped, why, and what to do about it, with links to the environment's logs
and to the failure's [diagnostic](operations/history.md#find-out-why-something-failed).
A step the attempt never started reads **not run**.
A deployment that succeeded offers **Restore** at the top of its page, unless
it is the newest and already current, so you can also return to it after a
newer deployment failed. Once confirmed, it deploys the deployment again exactly as it
ran, like `piquelctl env restore`: its manifest, images and secret versions, without running its jobs
and without reverting volume contents or migrations. The restore is a new
deployment whose origin reads "Restored from deployment \<id>", and becomes the
current target; the dashboard opens its page. A deployment whose images or secret versions are gone is
refused with the reason. An [automatic rollback](reference/manifest.md#rollback)
is listed the same way, its origin reading "Rolled back from deployment
\<failed> to deployment \<restored>".

## Change application settings

Values that differ between environments come from manifest variables. The
**Variables** card, first on the application's **Configuration** tab, edits them: one row per variable, with its default, one column
per environment, including environments the manifest configures before they
exist, and a Previews column for `[spec.previews.variables]`. An environment's
or the previews' value overrides the default, and an empty cell has no
value, so a variable may have only per-environment values. Fields that accept variables, such as replicas
or health check settings, take `${{ vars.<name> }}` in place of a literal. An
environment's Settings tab lists the value of each variable there, marking variables
without one. Environments that render the same hostname conflict; the error
names the environment already reserving it.

### Application tabs and releases

Applications have one main tab row: Overview (the default), Services,
Networking, Configuration, Releases, Events, and Settings. Every page keeps its shown tab in its address, as `?tab=events`
for example, so reloading the page or sharing its link opens the same tab. The Releases tab lists the application's immutable releases under **Releases**, newest
first: each successful preparation of an environment's deployment (never a preview's) records one,
environments that prepared the same content share it, and deleting an environment keeps
them. Expanding a release shows the commit its manifest was read from, its
content hash, and for each service its image (a registry digest or local image
ID), where it came from, and the build inputs it was prepared from. A badge
says whether its images are still present, will be pulled again by digest
when deployed, or were removed, so it can't be deployed again. **Deployed to**
lists every environment it was promoted into, deployed again by release ID, or
restored in, with that deployment. **Deploy to \<environment>**, offered for each promoted
environment, plans deploying the release there with that environment's current
secrets, like `piquelctl env promote --release`, and deploys it once confirmed.

### Jobs, volumes and networking

The **Jobs**
card, below the service list on the **Services** tab, lists the one-shot jobs
that run before each rollout, in the order they run, and adds, edits,
reorders, and removes them. A job's fields, with one row per command element,
are in its dialog; each change saves the job list at once.
Jobs inherit the referenced service's startup dependencies, which start or
update and become healthy first. Other services wait for all jobs to succeed;
if a job fails, its dependencies return to the running deployment. A job's
volume access is read-only by default; exclusive access stops the services
using its writable volumes until the rollout. **Stop service first** stops
the job's own service before it runs, until the rollout. Each job also lists the
environment variables and secret files only its container gets, added to its
service's. The **Named volumes** card below it lists the named volumes with
the services mounting each, and adds, renames, and removes them in a dialog
too. The **Links** section of the **Networking** tab, below the routes, edits the
application's [links](reference/manifest.md#links): the services it exports
and the applications that may import them (and whether their previews may),
and the services of other applications it imports, with an optional
environment; exports and imports each save their own list. The **Routes** card,
first on the Networking tab, edits hostnames, each with an optional [name](reference/manifest.md#routes)
and pointing at a service port or a redirect with a public or
private visibility, and shows each deployed route's name, effective visibility, the DNS
records its hostname needs, whether piqueld
[manages them](networking/dns-records.md) (`manual`, `managed`, `pending` or
`dns_conflict`), HTTPS readiness and diagnostics in every environment and preview.
Each environment's Settings tab sets its visibility ceiling, and its **Rollback**
card chooses what happens when a rollout fails: **Automatic** restores the last
successful deployment, **Manual** leaves the environment degraded, and
**Default** is automatic for promoted environments and manual for the others
(see [rollback](reference/manifest.md#rollback)).

Saving routes updates only the route field;
Deploy activates the change. The Services tab lists saved services, with their observed
health merged in when the application has one environment, then the
**Jobs** and **Named volumes** cards. Below **Variables**, the Configuration tab
holds the application's secret store, the secrets piqueld generates (each a
random value or an RSA key; changing or removing one keeps values already
generated), and each service's secret file references. The Overview tab ends with the application's identity and configuration
revision, and the Settings tab holds its repository connection and the delete
action. Builds, below the releases on the Releases tab, and Events cover every
environment, each linking to its environment, and include application-wide
events such as edits and renames; a deleted environment's events remain until
the application is deleted. Events has an **Errors only** filter.

### Environment and service details

An environment's Overview shows the runtime status and the latest deployment,
linking to its page, and when that deployment failed, where it stopped, why and what
to do about it. It then shows a URLs card, a Links card when it imports services or others import its
services, observed services, a
[Volumes](applications/volumes-and-files.md#see-an-environments-volumes) card
listing the volume each volume name is bound to with its size, and
reconciliation diagnostics. Its Settings tab
has a Telemetry card when it is granted the daemon's
[telemetry](operations/telemetry.md#receive-telemetry-in-an-application) or
deploys a service receiving it (whether it is granted, which service receives
it, and whether the daemon is connected). The Overview's **Links** card
lists each import as connected or waiting, with why, and the environments of
readable applications importing its services; a preview's Overview shows it
too. The URLs card
lists the URL of each route the current deployment renders, with its name,
visibility, destination and state: **Ready**, or **Pending** with what it waits
for (ingress, HTTPS, DNS records, or a healthy service), as the daemon reports
it in [URL readiness](reference/api.md#url-readiness). Each service row opens a service page with a
breadcrumb back to the application and five tabs: **Image & process** (source
and scaling, command and arguments, resource limits), **Configuration**
(environment, files, volume mounts), **Rollout** (health check, startup
dependencies, rollout), **Security** (security, telemetry), and **Logs**. Files lists each
read-only file's container path, mode, and inline content; files a
repository-backed manifest reads show their repository path. Startup dependencies list the
application's other services as checkboxes. Rollout selects an order (derived
from mounts, stop first, or start first) and an optional monitor window, blank
for the 30-second default. Telemetry marks the service as the application's
telemetry receiver. Select **Show** to open a service settings group.
**Hide** and switching tabs both keep the draft. A collapsed group with a
draft shows **Unsaved edits** beside its saved summary.
Selecting None for a health check hides its remaining fields.
The pencil beside the application name opens its rename form.
The pencil beside a service's name, on its page, renames the service. Routes,
jobs, exports and startup dependencies that name the service follow the new
name, and the dashboard opens the renamed service's page. Save or discard edits
to the service's other settings first.
### Deployment details

A deployment's page has Timeline, Details, Snapshot, and Attempts tabs.
Attempts load when first opened; refresh and older-attempt controls appear
below the list. Operation IDs appear in the page's header and its Details,
next to the deployment's release, which links to it in the application's
Releases tab, and its origin: built from the environment's source, promoted
from another environment's deployment, a release deployed again, or, for a
preview, a local snapshot with its commit and base. The
environment's Overview links to the release its current target runs. Current target, last successful deployment, and observed runtime health
are distinct. Old history is pruned as
[history and diagnostics](operations/history.md#how-long-history-is-kept)
describes.

### Remove an application

Deploying an empty application removes its runtime services and network. Removing volumes
keeps their data, and deleting an application detaches environments' volumes,
keeping their data; deleting an
application deletes every environment and preview, with the previews' volumes,
its configuration, and all database history. The
confirmation names the environments being deleted.

## Save changes

Forms save typed fields or settings sections through individual endpoints, without
resubmitting the application manifest. Related fields within a form save atomically.
All form saves update configuration only; Deploy remains explicit. A
repository-backed application's forms edit it the same way; its settings tabs
then list its [edits](reference/manifest.md#editing-repository-backed-applications)
from the manifest last read from the repository, which deployments of the
connection's branch deploy until a push changes the manifest there, and
**Reset to repository** discards them, after confirmation. Its Overview says whether its configuration is read from Git or
also edited in piqueld.
Concurrent edits are rejected using configuration revisions; failed saves retain
local form values. **Reload saved configuration**, offered after a failure or a
change made elsewhere, reloads it in place: forms without edits show the latest
version, and edited ones keep their edits until saved or discarded, discarding
back to the latest version. Navigation warns about unsaved edits. The host's
settings are read-only. There is no raw manifest editor.

## Connect to the dashboard

The daemon can serve the dashboard over HTTP on loopback or over HTTPS on a
[dedicated Tailscale node](networking/tailscale.md). To serve it
on your own domain through private ingress, set a
[dashboard hostname](networking/private-routes.md#serve-the-dashboard-on-your-own-domain).
The API Unix socket is API-only, and the daemon does not add CORS, browser telemetry,
or a public binding.

## Accounts, permissions and audit

Passkey login
establishes an HTTP-only session cookie; the Accounts page manages accounts and
their grants, invitations, passkey enrollment links, and tokens. See
[managing accounts](accounts/accounts.md). Pages, tabs, and actions the
signed-in account cannot use are hidden. Without `apps:write` on an
application, its configuration forms are read-only. The daemon still checks
every request, and refuses what the account's grants don't allow with
`permission_denied`. See
[permissions](accounts/permissions.md#what-people-without-access-see).
A link from `piquelctl sign-in-link` opens a page that signs the browser in as
the [host operator](accounts/recovery.md#the-host-operator) for 12 hours, without
an account. The dashboard then shows "Host operator" as the signed-in user and
hides actions that need an account: adding passkeys, creating tokens,
invitation and enrollment links, and CLI login approval. Accounts with
`accounts:manage` see live host operator sessions on the Accounts page; since
those sessions act with `admin` on everything, only accounts holding that can
revoke them. When the session expires or is revoked, the dashboard asks to sign
in again over the current page, keeping unsaved edits; signing in as another
account or the host operator reloads the dashboard without them.
The Audit page shows the [audit trail](operations/audit.md), naming the
application or environment each request addressed, and each
session or token links to its own activity. New tokens can be bound to a
tailnet user or tag; see [tailnet-bound tokens](accounts/cli-and-tokens.md#bind-a-token-to-tailnet-devices). With `audit:read`, **Verify
integrity** checks the trail's [hash chain](operations/audit.md#check-that-nobody-changed-it).

## Manage secrets

The **Secret store** card, on the application's **Configuration** tab, lists the secret store's names, versions and
who may mount each one, by environment name. It creates or replaces write-only
text values, edits access (every environment, including ones created later, or
the checked environments, plus whether previews may mount it, which "every
environment" never includes), and
deletes secrets no environment uses. Submitted values are cleared and cannot
be read back; use the CLI for binary secret files. If a write or deletion fails,
further secret changes are disabled until metadata refresh succeeds. Metadata
refresh and secret writes cannot overlap. Pending deletion is shown explicitly;
retry Delete to complete cleanup. After daemon-wide key recovery, affected secrets
show “Value discarded by secret key recovery.” Replace each value and explicitly
deploy to adopt it; old deployments never silently pick up replacements. Recovery
itself is available through `piquelctl secrets recover-key`.
Each service has a separate
secret-file reference editor. Save references, then deploy explicitly to mount
those versions. Secret values and unsaved references participate in navigation warnings.

## Health and browser updates

Healthy replica counts come from Docker's container healthcheck verdicts for
services that declare one; services without a healthcheck count running tasks
as healthy.

Accessibility coverage includes semantic headings and lists, a skip link,
keyboard-operable buttons, visible focus, live status/error regions, responsive
layouts for narrow widths, and a permanent dark palette with contrast-oriented status colors.

The supported browser baseline is a current evergreen Chromium, Firefox,
Safari, or Edge release with WebAssembly, ES modules, Fetch, and standard CSS
media-query support. Internet Explorer, JavaScript-disabled browsing, and
older browsers without those primitives are outside the support target.

Deployment history polls every two seconds while its tab and the page are visible.
It ends at the oldest deployment the daemon
[still keeps](operations/history.md#how-long-history-is-kept).

## Choose an image or Git source

Service source settings explicitly select a container image, a Git repository
with a Dockerfile, or the manifest repository with a Dockerfile. Git settings include repository, branch, optional commit,
Dockerfile path, and build context relative to the repository root. Saving
scaling or other service settings preserves the selected source.

On the application's **Settings** tab, choose **Connect repository** or
**Edit repository**. To disconnect, clear **Load configuration from Git on
deploy** and select **Save changes**. The repository settings select the
repository and exact manifest file,
shared by every environment, and, when connecting, the branch and optional commit
every environment starts following. Deploy fetches that file from the
environment's branch before preparing service sources.
The application page shows the manifest last fetched from the branch
`spec.manifest` names, and reloads it after a fetch unless repository settings
are being edited.

Each environment of a repository-backed application follows its own branch.
**New environment** asks for the branch (by default the one `spec.manifest`
names) and an optional commit, the Environments list shows each environment's
branch, and the **Source** card on an environment's Settings tab changes it; nothing
is redeployed until its next deployment. The environment's Variables card and
Logs service filter read the manifest last fetched from its branch; the
Variables card says when it has fetched nothing yet.

The **Source** card makes this one choice: **Deploys** either *Builds its own source* (the
saved manifest, or for a repository-backed application the branch and optional commit
below) or *Releases promoted from \<environment>*, which never builds and only receives
releases promoted from it. The card says what the environment does now and what the
selected choice would do; **Save source** applies it, redeploying nothing. A promoted
environment's card links to its source.
**New environment** can create a promoted environment directly. Its Variables
card reads the manifest of the release last promoted into it. Its Visibility and
Rollback cards edit the saved manifest, like every environment's; since a
promoted environment uses the visibility, rollback and variables recorded in the
release it receives, a saved change applies once its source records a new
release and it is promoted. Unsaved changes in the Source, Visibility,
Rollback, and rename forms block deployment and warn before navigation, like
other forms.

When the manifest [declares environments](reference/manifest.md#declared-environments),
it owns their existence, so **Delete environment** is disabled for them.
**Rename environment** moves the environment's block in the saved manifest,
and is disabled when the manifest comes from a repository: rename the block
there. Since renaming deletes the environment, the button is also disabled
without `apps:delete`, and its tooltip says so. When an environment's `[spec.environments.<name>]` block sets its
source, it also owns its source and deploy on push: its **Source** card then names that block and is
read-only, and so is **Deploy on push**. A
**Differs from the manifest** card above the Environments list shows changes
waiting for the manifest's next save or fetch, and environments it doesn't
declare (*Not declared*), which keep running until **Delete environment**
deletes them. **Reset to repository** names the environments whose block the
repository's manifest removes in its confirmation, and deletes them once you
confirm when your account has `apps:delete`; without it, they keep running,
no longer declared. A repository manifest with no blocks deletes none. **New environment**
then says that environments it creates aren't declared.

A deployment's Snapshot shows the manifest path and revision it was fetched
from, and a warning when the fetched file's own `spec.manifest` names another
repository or path (`manifest_connection_ignored`); that section is ignored.

## Follow a branch

**Deploy on push** in the repository settings selects how the application
[follows pushes](reference/manifest.md#deploying-on-push): off, polling every
given number of seconds, or the [GitHub App](applications/github.md)'s
webhooks. While it is on, the card shows the last check of the repository's
branches and why it failed. When you choose webhooks, the dialog shows the GitHub App status before
you save. Its link opens the **Settings** page in another tab,
where the GitHub App is connected. If the dashboard loses the connection
while saving, choose **Reload saved configuration** in the dialog.
Your draft stays open so you can check whether the save went through.

On an environment's Settings tab, the **Source** card says
whether pushes deploy it (following, off, pinned, not opted in, stopped, or
waiting for a deployment, with the reason) and the branch head of its last
deployment ("Not pushed" when a local snapshot was deployed before its branch
existed); **Deploy on push** opts it in without a saved revision, and
**Stop deploying on push** opts it out. A
preview's Overview shows the same, without the opt-out. Events caused by sync name
`sync:poll` or `sync:webhook` as their requester.

## Grant or revoke telemetry

An environment's Settings tab
has a **Telemetry** card: whether it is granted the daemon's telemetry, which
deployed service receives it and whether the daemon exports to it. **Grant
telemetry** confirms, then grants the environment telemetry, and **Revoke
telemetry** revokes it, for holders of `telemetry:grant`.

## Download the manifest

**Manifest**, beside the deployment actions, downloads the current server-saved configuration as TOML. Unsaved form edits and runtime/deployment state are excluded. Repository connection settings are preserved; the download does not fetch Git or require Docker. Original comments and formatting are not retained.


## Read service logs

Log display preferences persist in browser local storage.

Environment and service Logs tabs show the latest 200 lines from the last hour,
then new output as Docker writes it, keeping the newest 1000 lines. A badge says
whether the output is **Live**, **Paused** or **Stopped**. **Pause** holds the
shown output, and **Resume** reads the latest lines again. Service and
stdout/stderr dropdowns filter in the daemon. Merged terminal output appears only with Both streams selected.

Runtime and build output share a monospace terminal with grey messages, separate
metadata, local HH:mm:ss timestamps (full precision on hover), red backgrounds
for ERROR/FATAL messages, and subtle warning backgrounds for other stderr output.
Task IDs and stream labels are omitted. Timestamp, service visibility, and wrap
preferences persist in this browser. Environment logs default to showing timestamps
and services. Build timestamps default off and have a separate saved preference;
build output never shows service labels or a service toggle. Wrapping defaults off,
and service labels default hidden in a service’s own Logs tab. Terminal escape formatting is stripped. New output follows
the bottom only when the reader has not scrolled up.

## Check the daemon

System status is one row
per component, each with its state and a line about it; rows with more to say
open on demand. The Previews row counts the previews against their limit,
installation-wide, and opens to each readable application's count and the CPU
and memory limits of their deployed replicas. It also shows which DNS providers manage
route records and, on one row, the state of their certificates, the Cloudflare Tunnel's ID and connection state in tunnel mode, and the private listener
with the apps tailnet node's name and addresses. With `system:operate`,
**Check DNS providers** checks their credentials now.

The main overview and Daemon status group daemon connectivity with deployment
readiness for SQLite, Docker reachability, Swarm suitability, and HTTPS ingress,
plus the tailnet node when enabled. A Telemetry export row per destination
shows the `[telemetry]` endpoint and the receiving service of each granted
environment of a readable application, with whether it is connected. A Built images row shows
how many images this installation built that image cleanup kept, and the size
of those it removed since the daemon started. With a build machine, a
Registry images row shows how many images this host's builds pushed are
still in the build registry, how many cleanup deleted since the daemon started, and
why the last cleanup couldn't delete them all, if it couldn't. Colored labels state
each result in text. The ingress, tailnet node and DNS provider rows use the states
of the [installation checks](reference/cli.md#installation-checks), so a node that
starts or waits for a login is **Pending**, not failing. One refresh updates the complete dashboard status.
These diagnostics never disable configuration controls.

## Inspect a build

Build history is available from the main navigation and under **Builds** on
each application's Releases tab. Compact attempt rows expand to show source, revision, Docker build settings,
operation timing, commit, image, where it was built, and retained output size. A
build that reused the image of an earlier build is tagged **Reused**, and names
that build. With `system:read`, a host with a [build
machine](reference/configuration.md#build-machine) shows it above the list, with
its latest check and a warning if it failed. **Check now**, with
`system:operate`, checks it again. Opening a row loads its
output into the same accessible log viewer used by the Logs tab. Running attempts
refresh output every 30 seconds while expanded and visible, stopping after the
final completed output loads. Opening shows the newest output; Load older output
prepends preceding pages. Refresh replaces the output with the latest page.
New captures retain timestamps and stdout/stderr identity, allowing daemon-side
stream filtering. Expiration and truncation remain explicit.

## Finish setting up

With `system:read`, **Overview** shows a **Finish setting up** checklist
until nothing is left on it. It comes from the same
[installation checks](reference/cli.md#installation-checks) as
`piquelctl doctor`, so the two agree. It covers route traffic, public or
private, a DNS provider, certificates, the GitHub App, the webhook
hostname, the build machine and telemetry export. Only working features count
as done. Features turned off on purpose don't appear or count, wherever they
were set, the configuration file and NixOS included.

- **Not set up** lists the features nobody has set up yet. **Set up** opens
  the corresponding Settings tab. **Not needed** hides the feature from
  your checklist.
- **In progress** lists the features that are set up but not confirmed to
  work yet, with what each waits for and its next step. An example is a
  GitHub App waiting for its first push. **View** opens the page to follow it
  on, and **Hide** hides it from your checklist.
- **Set up, not working** lists the features whose connection is degraded
  or blocked, with what the check found and its next step. **Repair** opens
  the page that shows what failed, or where to fix it. You can't hide these,
  and a hidden feature that fails appears here.

The checks probe the network, so the checklist runs them when Overview opens
and when you select **Check again**.

Hiding an item doesn't change the installation or what `piquelctl doctor`
reports, and other accounts still see it. piqueld keeps your choice with your
account, so it follows you to another browser or a new dashboard address. To
see hidden items again, select **Show hidden setup items** at the top of
**Settings**.

You can't hide items while signed in as the
[host operator](accounts/recovery.md#the-host-operator), which has no
account, or with `piquelctl`.

## What needs attention

An older release can still serve traffic after a deployment fails. Check
the deployment outcome and runtime health separately.

| Finding | What it means | What clears it |
| --- | --- | --- |
| **Deploy failed** | The latest retained success or failure for this environment was a failure. | A retry, replacement or rollback succeeds. Queuing a change or recovering service health leaves the failure visible. |
| **Environment issue** | The daemon couldn't reconcile the environment, for example because a plan was blocked or deletion failed. The same deployment error appears only once. | The environment leaves the failed or degraded state, or the deletion error clears on retry or completion. |
| **Unhealthy** | A fresh scan found degraded services, or no services when replicas were expected. | A fresh scan no longer finds the problem. |
| **Stale** | The last replica observation is older than three scan intervals, with a minimum age of 45 seconds. It can no longer establish health. | A fresh observation replaces it. |
| **In progress** | The change has waited to start or run for at least five minutes. Check the last recorded step or wait and its time. | The change finishes or a new attempt starts its own clock. |

A long wait or a step taking longer than the historical median doesn't
prove a failure. Open the operation timeline for current progress, deadlines
and retries. Use **Events** and **Errors** to investigate earlier incidents.

## Deployment timelines

A deployment's timeline shows each of its steps on one time axis, so you can
see what it is doing, what is left, and which step took longer than usual.

A deployment's page follows it live while it runs. Its header has its state,
one segment per step, the steps done and running, how long it has run, about
how long is left, and how long it usually takes. The browser tab's title
shows the share of steps done, then ✓ once it is deployed.

While a deployment runs, its environment's or preview's **Overview** tab shows
it in brief at the top: its state, the steps running, the steps done, about
how long is left, and a segment per step. Its row on the **Deployments** tab
shows the same progress. Select either to open the deployment's page.

Steps are grouped by stage: **Prepare** (fetching the manifest, building and
resolving sources, planning), **Jobs**, and **Roll out**. Each step that
started has a bar from its start to its end, growing while it runs, and a
dashed outline of how long it usually takes: the median of the same step in
the environment's last five successful deployments. A step taking notably
longer than usual is outlined in amber, and so is its duration. Steps left
are placed where they should run. Until a deployment has built its sources,
the steps of its environment's previous successful deployment stand in for
its rollout, marked as a forecast; steps that appear once it plans them flash
briefly.

The step running is shown below the steps: how long it usually takes and has
taken, its attempt, how many requests it retried, and why it failed. A build
or job step shows its **Build ID**. With `logs:read`, it shows the end of
that run's output, read again every 2 seconds while it runs. The detail
says when the output expired or was truncated. An older step without a
recorded ID has no output link.

For the running step, **Waiting for** names the current wait when known.
**Last progress** shows the last observed activity, including stored build
output. **Deadline** shows an actual timeout when recorded. An amber outline
means the step is slow. A retry within the step shows under **Request
retry**. When the operation can retry automatically, the earliest retry
time appears above the steps.

A **Wait for service** step shows the service's Swarm tasks as it rolls out:
a lane per task, old and new, colored by state (preparing, starting while its
health check runs, running, stopped). While Docker watches a new task for
failure, during its [monitor window](reference/manifest.md#rollout), its lane
is striped and a ring counts the window down. When no task of the service
served requests, a red striped bar marks it on the step's row, and the detail
says for how long. A `stop-first` rollout has this downtime. When an old task
is seen serving until a new one does, as in a `start-first` rollout, the
detail says there was none. piqueld looks at the tasks at least once a second,
so a shorter downtime may not show. Select another step to show it instead, and
**Follow live** to return to the running one. With `events:read`, **Live
events** lists the deployment's events as they are recorded, newest first, and
**All events** opens them on the Events page.

The page's **Timeline** tab shows the same steps once the deployment ended.
**Preview** lists the steps deploying would run the same way, without times.

![The page of a deployment of hello/production: its progress, then on its Timeline tab its steps by stage on a time axis, each bar beside the dashed outline of its usual duration, the detail of its last step, and its live events](../images/operations/deployment-timeline.png)

See [history and diagnostics](operations/history.md) for history, daemon
statistics and analytics, [telemetry](operations/telemetry.md) for telemetry
export, and [notifications](operations/notifications.md) for webhook delivery.

