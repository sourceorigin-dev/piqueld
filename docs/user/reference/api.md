# HTTP API

The daemon's HTTP API is what `piquelctl` and the dashboard use. This page
describes its resources, errors and limits.

[Download the OpenAPI contract](../../openapi-v1.json) for the routes and
schemas in this edition. Match it to the daemon you call.

## Follow a deployment

1. Keep the operation ID returned when piqueld accepts a deployment.
   Acceptance tells you the work can start.
2. Follow its [timeline](#operation-timelines). Keep the attempt number
   with the operation ID so you can distinguish retries.
3. Check [URL readiness](#url-readiness) for routed services. For a failure,
   use [event history](#event-history) to find the diagnostic.

## Clients and responses

To script the API from Rust, use
[`piqueld-client`](https://crates.io/crates/piqueld-client), the typed client
`piquelctl` and the dashboard use. Its documentation is on
[docs.rs](https://docs.rs/piqueld-client). Use the release matching your
daemon's version.

The API is rooted at `/api/v1` on the Unix socket. You can also enable HTTP
on loopback and [HTTPS over Tailscale](../networking/tailscale.md).
Responses use a `data` envelope; lists contain `items` and an opaque
`next_cursor`. Errors expose a safe message, code, details, and request ID.
Clients poll for progress, or follow it through the server-sent event streams
below.

An error's `code` is a stable string, such as `generation_conflict`. The
`ApiErrorCode` schema of the [OpenAPI document](../../openapi-v1.json) lists
every code, which validation errors and plan diagnostics share. A code never
changes meaning, but new ones are added, so handle a code you don't know by
its HTTP status.

Request bodies are limited to 2 MiB, and to 64 KiB on the public sign-in
endpoints (16 KiB for device starts); larger ones fail with `413
request_body_too_large`. A body that sends nothing for a minute fails with
`408 request_body_timeout`. Deployment analytics and traffic reports, logs, commands, event
streams, log streams and installation checks each run a bounded number at once
across all listeners (4 analytics and traffic reads, 8 log reads, 32 commands, 128 event
streams, 16 log streams, 2 installation check runs); more fail at once with
`503 server_busy`, which records no diagnostic. Retry them shortly.

An application owns the saved manifest and its configuration revision
(`generation`). Its environments deploy that manifest; each owns its deployment
history, operations, status, volumes, generated secrets, routes, and Docker
network; manually set secrets live in the application's secret store.
Environment IDs are the IDs Docker names, ownership labels, and history derive
from. New applications get the environments their
manifest [declares](manifest.md#declared-environments), or a
`production` environment when it declares none, each with its own `env-…` ID.
An environment's `source` is `{ "type": "saved" }` for applications without a
manifest repository, or `{ "type": "branch", "branch": "main" }` for
repository-backed ones: each such environment follows its own branch of the
application's repository, optionally pinned to a commit (`"commit"`). The repository URL and
manifest path stay on the application (`spec.manifest`). Connecting a repository
points every environment at the branch `spec.manifest` names; disconnecting
returns them to the saved manifest. A
[promoted environment](manifest.md#promoted-environments) has
`{ "type": "promoted", "environment": "env-..." }`, naming by ID the environment
it receives releases from; repository changes leave it promoted.

A repository-backed environment deploys the manifest last fetched from its
branch, which `EnvironmentDetailView.manifest` returns (null before its first
fetch). Hostname reservations read that manifest, so a fetch for one environment
never changes another. The application's saved manifest is the one last
fetched from the branch `spec.manifest` names, by any environment, with the
application's own connection; it is what
application views show and what environments deploy after disconnecting.
A sibling hostname conflict returns `hostname_conflict` with the hostname and
reserving environment name in `details.hostname` and `details.environment`;
when the manifest no longer declares that environment, the message says to
confirm its deletion in a save, or to delete it with `piquelctl env delete`
once the manifest is saved. A dashboard or MCP address that an application
route uses, sits below, or a wildcard route covers returns `hostname_conflict`
with `details.hostname`, and, when the caller can read that application,
`details.route`, `details.application` and `details.environment`.

A [preview](manifest.md#previews) is an environment whose `kind`
is `{ "type": "preview", "branch": "feat/login", "slot": "agent-2", "slug":
"notes-feat-login-agent-2-503aa8" }`; environments have `{ "type": "environment" }`.
A preview's `name` is its slug and its `source` is its branch. Application
views list previews separately in `previews`, never in `environments`, and the
environment mutation endpoints (deploy, rename, branch, source, sync, telemetry,
promote, restore, delete, reconcile, stop, start) return 404 for a preview's ID, as the preview endpoints do for an
environment's. The environment read endpoints (`GET /environments/{id}`,
`detail`, `status`, `deployments` and their attempts, `logs`, `secrets`) accept
a preview's ID. Preview creation,
deployment and deletion take no `expected_generation` and never advance the
application revision: creation is idempotent on (branch, slot) instead.

Creating a preview that would exceed a [`previews` limit](configuration.md#previews)
fails with 409 `preview_limit_reached`. Its `details` are a `PreviewLimitReached`:
the `limit` (`per_application` or `total`), its `max`, and the `previews` it
counts that the caller may read, oldest deployment first, each with its `id`,
`application_id`, `preview` (branch, slot, slug), `deleting` (previews count
until their deletion finishes) and `last_deployment` (`id`, `created_at_ms`). Returning an existing preview never counts against a limit.
`PreviewView.bounds` lists how the limits bounded the preview's deployed target:
`preview_limits_defaulted` and `preview_replicas_capped` warnings, also recorded
on its deployments and plans. `SystemStatus.previews`, null when they cannot be counted, counts previews against
the limits, installation-wide and for each readable application, sums the
CPU and memory limits of their deployed replicas, and counts the replicas
deployed before the limits applied, which run without them until redeployed.

[Deploying on push](manifest.md#deploying-on-push) is configured by
`spec.manifest.sync`. Environment views carry `sync`, true once an environment
opted in (previews follow their application), and `synced`, the branch head as
of its last deployment (`commit`, `at_ms`), which sync follows from; `commit`
is absent when a local snapshot was deployed before its branch was pushed.
`PreviewView.sync` is `following` while the application syncs and once the
preview was deployed, and `ApplicationView.sync_check` is the last listing of the repository's
branches (`checked_at_ms`, and `error` when it failed). Sync deployments are
ordinary operations whose events carry a `system` actor, `sync:poll` or
`sync:webhook`, with a `branch_synced` event naming the commit. GitHub
deliveries never reach this API; see [push webhooks](../networking/webhooks.md).

Application list items contain `id`, `name`, generation metadata, deletion
intent, timestamps, and their environments. Read `/api/v1/applications/{id}`
when the complete normalized manifest is needed.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/overview` | [Instance overview](../accounts/agents.md#see-what-is-running) for applications you can read (`apps:read`), including replica counts from fresh observations and up to 50 active operations |
| GET | `/api/v1/system/status` | Daemon status, with `tailscale`: the [tailnet node](configuration.md#tailnet-node)'s login and certificate state; `images`: the built images cleanup kept, the total size of those it removed since the daemon started, and when it last ran; DNS providers and certificates only with `system:read`; `builder`: the [build machine](configuration.md#build-machine), its repository and its latest check, only when the host has one and with `system:read`; `images.registry` and the configured telemetry endpoint also require `system:read`; preview usage installation-wide and counts per readable application; `snapshots`: the largest [local snapshot](#local-snapshots) upload, working tree and file count the daemon accepts |
| GET | `/api/v1/system/configuration` | The host's and the daemon's settings (`system:read`): `groups`, what only the [configuration file](configuration.md) sets, as display strings, and `settings`, as `GET /api/v1/system/settings` lists them; 503 `configuration_unavailable` without them |
| GET | `/api/v1/system/settings` | Every [daemon setting](../operations/settings.md) (`system:read` or `settings:manage`), each with its `value`, `default`, `source` (`default`, `changed`, or `configured` when the [configuration file](configuration.md) sets it), `overridden`, the value set through the API that the file overrides, if any, `editable`, whether a new value is taken (a reset is also taken without what the setting needs), `applies` (`live` or `on_restart`) and the values it takes |
| PUT | `/api/v1/system/settings/{key}` | Change a daemon setting to `{"value": …}`, at once, or at the next start where its `applies` is `on_restart` (`settings:manage`); 400 `name_invalid` when another tailnet name in use is the new `ingress.apps_hostname`, 404 `setting_unknown`, 409 `setting_configured` when the configuration file sets it or `setting_unavailable` when the installation lacks what it needs, 422 `setting_invalid` out of its range |
| DELETE | `/api/v1/system/settings/{key}` | Reset a daemon setting to its default, at once (`settings:manage`); 400 `name_invalid` when `ingress.apps_hostname`'s default is in use, 404 `setting_unknown`, 409 `setting_configured` when the configuration file sets it |
| POST | `/api/v1/system/heartbeat/test` | Send a [daemon heartbeat](../operations/push-relay.md#monitor-daemon-heartbeats) now and return its check (`settings:manage`). 409 `heartbeat_off` when off or paused, 409 `push_relay_unregistered` without a registration, 502 `push_relay_failed` without confirmation |
| GET | `/api/v1/system/checks` | Installation checks, each with a `state` (`ready`, `pending`, `degraded`, `blocked`, `disabled` or `unconfigured`), the `status` it sets (`pass`, `warn`, `fail` or `skip`), a next step and the `action` it takes; the host's checks are under `checks`, the optional features' under `features` (`system:read`); see [`piquelctl doctor`](cli.md#installation-checks) |
| POST | `/api/v1/system/dns/refresh` | Check DNS provider credentials and zones now (`system:operate`); returns `DnsStatus`, empty without `system:read` |
| GET | `/api/v1/system/dns/providers` | DNS providers without credentials (`system:read` or `settings:manage`). `file` lists read-only providers in [configuration file](configuration.md#dns-providers) order with their optional `name`, `kind`, `manage_records` and an OVH account's `endpoint`. `accounts` lists stored accounts by name, with the same; one whose name is also in `file` is [unused](configuration.md#name-a-provider) |
| PUT | `/api/v1/system/dns/providers/{name}` | Store a DNS provider account, `{"credentials": {"kind": "cloudflare", "api_token": "…"}, "manage_records": true}`, or for OVH `{"credentials": {"kind": "ovh", "endpoint": "ovh-eu", "application_key": "…", "application_secret": "…", "consumer_key": "…"}}`, encrypted, and use it at once (`settings:manage`). Omitting `credentials` keeps an existing account's, and omitting `manage_records` its setting; a new account defaults to `false`. 400 `dns_provider_credentials_required` for a new account without them, `dns_provider_credential_empty` for an empty one; 409 `integration_pinned` if the configuration file has that name; 409 if the private dashboard would lose its DNS zone; 422 `dns_provider_check_failed` when the provider refuses the credentials |
| DELETE | `/api/v1/system/dns/providers/{name}` | Delete a stored DNS provider account, which piqueld stops using at once; the records it created stay (`settings:manage`). Deleting one the configuration file overrides leaves the file's in use. 409 `integration_pinned` if only the file has that name, 409 if the private dashboard would lose its DNS zone, 404 for an unknown account |
| POST | `/api/v1/setup/dns/refresh` | Check every DNS provider's credentials and zones now during first-run setup, and return the onboarding state. `dns_checks` holds each provider's zones, or why its check failed. |
| GET | `/api/v1/system/tailscale` | How ready each Tailscale capability is (`system:read` or `settings:manage`): `capabilities`, one per `id` (`dashboard_node`, `apps_node`, `services`, `token_bindings`), each with a `state` (`ready`, `pending`, `degraded`, `blocked`, `disabled` or `unconfigured`), a `message` and an optional `next_step`; with the `dashboard` node, as `GET /api/v1/system/tailnet` reports it, and the `services` OAuth client, as `GET /api/v1/system/tailnet-services` reports it |
| PUT | `/api/v1/system/tailscale` | Connect Tailscale (`settings:manage`): `{"oauth": {"oauth_client_id": "…", "oauth_client_secret": "…", "tag": "tag:piqueld"}, "hostname": "piqueld"}`, either part optional. The OAuth client is stored first, then the dedicated dashboard node starts. With a tag, a node without a login logs in with a key piqueld mints. Returns the overview. Refuses before changing anything with 409 `integration_pinned` while the configuration file sets a part named, or `tailscale_missing`; otherwise fails as the two requests below do. Leaves `auth.public_url` and routes alone |
| DELETE | `/api/v1/system/tailscale` | Disconnect Tailscale (`settings:manage`): stop the dashboard node connected here, or forget a saved one the configuration file turns off, and remove the stored OAuth client. Existing Services stay in Tailscale. 409 `setting_unavailable` while the dashboard is in use at the node's address, 404 when nothing is connected |
| GET | `/api/v1/system/tailnet` | piqueld's [tailnet node](configuration.md#tailnet-node) (`system:read` or `settings:manage`): `enabled`, its `state`, the name it was connected here with as `hostname`, `login_url` while it waits for a login (`settings:manage` only), `dns_name` and `url` once it runs, and its `source`: `default` with no node, `changed` once connected here, or `configured` while the configuration file's `[tailscale]` sets it or turns it off. `missing_program` names a missing `tailscale` or `tailscaled` |
| PUT | `/api/v1/system/tailnet` | Connect the node as `{"hostname": "piqueld"}` without a restart (`settings:manage`). It starts in the background: poll the status for `login_url`, then `dns_name`. Connecting again retries a node that failed. 409 `integration_pinned` while the configuration file's `[tailscale]` sets the node or turns it off, or `tailscale_missing` if piqueld cannot run `tailscale` or `tailscaled` |
| DELETE | `/api/v1/system/tailnet` | Stop the node, or forget a saved one the configuration file turns off, and keep its login (`settings:manage`). 404 when it isn't connected, 409 `integration_pinned` while `[tailscale] enabled = true` |
| GET | `/api/v1/system/tailnet-services` | The [Tailscale Services](../networking/private-routes.md#use-a-tailscale-service-instead-of-a-domain) OAuth integration (`system:read` or `settings:manage`): `configured`, `source` (`default`, `changed` or `configured`), `stored`, `oauth_client_id`, optional `tag`, live `status` and pending apps-node `login_url` (`settings:manage` only) |
| PUT | `/api/v1/system/tailnet-services` | Store or update Tailscale Services OAuth credentials `{"oauth_client_id": "…", "oauth_client_secret": "…", "tag": "tag:piqueld"}`, verified against Tailscale and applied at once (`settings:manage`). Omitting `oauth_client_secret` keeps the stored secret on updates. 400 `tailnet_services_credentials_required` or `tailnet_services_credential_empty`, 409 `integration_pinned` while `[ingress.private.services]` is set, 422 `tailnet_services_check_failed` when Tailscale refuses them |
| GET | `/api/v1/system/ssh-repositories` | [SSH repositories](../applications/git-builds.md#read-private-repositories-over-ssh), public deploy keys, shared host fingerprints and configuration pins (`system:read` or `settings:manage`) |
| PUT | `/api/v1/system/ssh-repositories/{repository}` | Save a deploy key for the percent-encoded SSH URL (`settings:manage`). Omit `private_key` to keep or generate one. Supply `host_keys` to set trust for the entire server, or omit to reuse trust. Pinned changes return 409 |
| DELETE | `/api/v1/system/ssh-repositories/{repository}` | Delete the saved deploy key. A configured key stays active (`settings:manage`) |
| POST | `/api/v1/system/ssh-hosts/{host}/scan` | Read server keys and fingerprints without trusting them (`settings:manage`) |
| POST | `/api/v1/system/ssh-repositories/{repository}/check` | Check read access with the repository's deploy key (`settings:manage`). Returns `{"data":true}` on success, 404 for an unmanaged repository or 422 if Git fails |
| DELETE | `/api/v1/system/tailnet-services` | Remove the stored Tailscale Services OAuth credentials at once; existing Services stay in Tailscale (`settings:manage`). Works while `[ingress.private.services]` pins credentials. 404 when none are stored |
| GET | `/api/v1/system/telemetry/export` | The [telemetry collector](../operations/telemetry.md#set-the-collector-from-the-dashboard), with `unavailable: true` if the saved collector failed to load (`system:read` or `settings:manage`): `endpoint`, whether `headers` are set (never their values), `source` (`default`, `changed` or `configured`) and `stored` |
| PUT | `/api/v1/system/telemetry/export` | Save the collector `{"endpoint": "https://otel.example.com:4317", "headers": "authorization: Bearer …"}` after a test log record to it succeeds, and export there at once (`settings:manage`). Omit `headers` to keep saved headers for the same endpoint. To change endpoints, replace them or send `""` to remove them. A concurrent change to retained headers returns 409 `telemetry_export_invalid`. 400 `telemetry_export_invalid`, 409 `integration_pinned` while `[telemetry] endpoint` is set, 422 `telemetry_export_check_failed` when the collector refuses the test |
| DELETE | `/api/v1/system/telemetry/export` | Remove the saved collector and stop exporting to it (`settings:manage`). Works while `[telemetry] endpoint` is set. 404 when none is saved |
| POST | `/api/v1/system/telemetry/export/test` | Send one test log record to the collector in use (`settings:manage`). 404 without one, 422 `telemetry_export_check_failed` when it's refused |
| GET | `/api/v1/system/tunnel` | Public traffic switch and mode, and [Cloudflare Tunnel](../networking/cloudflare.md#serve-public-routes-through-a-cloudflare-tunnel) selection, connection state and owner, without credentials (`system:read` or `settings:manage`). `overridden` is the saved tunnel the configuration file replaces, if any. `off` is true while the file turns every tunnel off |
| GET | `/api/v1/system/tunnel/accounts/{provider}` | Cloudflare accounts owning zones visible to this DNS provider, stored or [named in the configuration file](configuration.md#name-a-provider) (`settings:manage`). Creating a tunnel also needs Cloudflare Tunnel Edit on the chosen account. |
| POST | `/api/v1/system/tunnel` | Change the public transport (`settings:manage`). Send `{"kind":"create","owner":{"provider":"cloudflare","account_id":"…","name":"piqueld"}}` or `{"kind":"import","credentials":"…"}` with the credentials JSON as a string. Both turn public traffic on. Use `connect` or `ports` with the saved `id` to change transport. Once stopped or switched to ports, `forget` with that ID removes the local connector, and `delete` also deletes a tunnel piqueld created at Cloudflare. File credentials pin the choice: only `forget` is allowed, with the ID in `overridden`, and it leaves the configured tunnel running and Cloudflare unchanged. While the file sets `enabled = false`, `create`, `import` and `connect` fail with 409 `integration_pinned`. |
| GET | `/api/v1/system/public-dns` | This server's [public addresses](../networking/dns-records.md#set-the-public-addresses) (`system:read` or `settings:manage`): `addresses`, their `source` (`default`, `changed` or `configured`), `overridden`, the saved addresses the configuration file overrides, `public_traffic` (`off`, `direct` or `tunnel`), and `candidates`, the addresses this server reaches the internet from, each with its `scope` (`public` or `private`), found without asking any outside service |
| POST | `/api/v1/system/public-dns/addresses/check` | Preview what saving `{"addresses": ["203.0.113.10"]}` changes in each public hostname's DNS records, writing nothing (`settings:manage`). Each of `hostnames` has its `serves` (`route`, `webhooks` or `mcp`), `change` (`create`, `update`, `unchanged`, `release`, `manual`, `conflict`, `unpublished` or `unavailable`), `current` and `desired` records and a `message`. Routes of applications you can't read are counted in `hidden`. `warnings` explains addresses the internet may not reach |
| PUT | `/api/v1/system/public-dns/addresses` | Save `{"addresses": [...]}` as the public addresses, applied at once without a restart (`settings:manage`). `[]` saves none. Public traffic stays as it is. 409 `integration_pinned` while `ingress.public_addresses` is set |
| GET | `/api/v1/system/acme` | The [ACME account](../networking/wildcards.md#choose-the-certificate-authority) DNS-01 certificates are ordered with (`system:read` or `settings:manage`): `directory`, `email`, each one's source (`directory_source`, `email_source`: `default`, `changed` or `configured`), `overridden`, the saved fields the configuration file overrides, and `certificates` and `failing`, how many DNS-01 certificates piqueld holds and how many fail |
| PUT | `/api/v1/system/acme` | Save `{"directory": "https://…", "email": "admin@example.com"}`, either field optional (`settings:manage`). When that changes the account in effect, piqueld first opens it with the certificate authority, and saves nothing if it fails. 400 `acme_settings_invalid`, 409 `integration_pinned` for another value of a field the configuration file sets, which may be left out or repeated, 422 `acme_check_failed` when the authority refuses or can't be reached |
| DELETE | `/api/v1/system/acme` | Forget the saved ACME settings, so the configuration file's and the defaults apply (`settings:manage`). 422 `acme_check_failed` as for `PUT` |
| DELETE | `/api/v1/system/public-dns/addresses` | Forget the saved public addresses, so none apply (`settings:manage`). 409 `integration_pinned` while `ingress.public_addresses` is set |
| GET | `/api/v1/system/addresses` | Where piqueld serves itself (`system:read` or `settings:manage`): `public_url`, the dashboard's origin, `mcp_hostname`, the [public MCP hostname](../networking/mcp.md), and `webhook_hostname`, the [webhook hostname](../networking/webhooks.md), when set, each with its `source`: `default`, `changed` once stored here or during onboarding, or `configured` while the configuration file sets it, and `public_traffic`, how public traffic reaches piqueld now (`off`, `direct` or `tunnel`), which decides what forwards the MCP and webhook hostnames |
| PUT | `/api/v1/system/addresses/mcp` | Store `{"hostname": "mcp.example.com"}` as the public MCP hostname and restart piqueld to apply it (`settings:manage`). Returns the `addresses` once applied and whether piqueld is `restart`ing. 409 `integration_pinned` while `ingress.mcp_hostname` is set to another hostname, 409 `hostname_conflict` when it is the website's, the webhooks' or the dashboard's hostname, or an application route uses it, a name below it or a wildcard covering it, before anything is stored |
| DELETE | `/api/v1/system/addresses/mcp` | Remove the stored public MCP hostname and restart piqueld to apply it (`settings:manage`); `restart` is `false` when none was set. 409 `integration_pinned` while `ingress.mcp_hostname` is set |
| PUT | `/api/v1/system/addresses/webhook` | Store `{"hostname": "hooks.example.com"}` as the webhook hostname and restart piqueld to apply it (`settings:manage`). Returns the `addresses` once applied, whether piqueld is `restart`ing, and `github_app`: `update_webhook_url`, `enable_webhook`, `configured_webhook` or `none`, what the connected GitHub App needs once piqueld restarted. 409 `integration_pinned` while `ingress.webhook_hostname` is set to another hostname, 409 `hostname_conflict` when it is the website's, the MCP endpoint's or the dashboard's hostname, or an application route uses it, a name below it or a wildcard covering it, before anything is stored |
| POST | `/api/v1/system/addresses/webhook/check` | Check `{"hostname": "hooks.example.com"}` as the `PUT` would, and return the change it would make with `checked` set, saving nothing and restarting nothing (`settings:manage`). Fails like the `PUT` |
| DELETE | `/api/v1/system/addresses/webhook` | Remove the stored webhook hostname and restart piqueld to apply it (`settings:manage`); `restart` is `false` when none was set. 409 `integration_pinned` while `ingress.webhook_hostname` is set |
| POST | `/api/v1/system/addresses/dashboard/check` | Check a [dashboard move](../networking/moving-the-dashboard.md) to `{"address":{"kind":"custom","hostname":"piqueld.example.com"}}`, `localhost` or `tailnet`, and return what it involves, saving nothing (`settings:manage`). Fails like the `PUT` |
| PUT | `/api/v1/system/addresses/dashboard` | Move the dashboard and restart piqueld there, returning an `enrollment_url` for the caller's account (`settings:manage` and a passkey sign-in within 2 minutes). The move stays pending, as `dashboard_move` in `GET /api/v1/system/addresses`, until an administrator signs in there with a passkey. 409 `integration_pinned` while the configuration file sets the address, 409 `dashboard_move_unavailable` for the current address or while a move is pending |
| POST | `/api/v1/system/addresses/dashboard/rollback` | Restore the address a pending dashboard move replaced, and restart piqueld there unless the configuration file sets the address. Only for the host operator, over the Unix socket without a credential: 404 otherwise. 409 `dashboard_move_unavailable` when no move is pending, or when piqueld [refuses the rollback](../networking/moving-the-dashboard.md#when-a-rollback-is-refused) |
| GET | `/api/v1/system/updates` | The [release channel](../operations/updates.md) the daemon follows, its newest build as of the last check, and whether it is newer than the daemon (`system:read`) |
| POST | `/api/v1/system/updates/check` | Check the release channel now (`system:operate`); a feed it can't read is the status's `error` |
| POST | `/api/v1/system/updates/apply` | Install the channel's newer build through the host's updater, which restarts the daemon (`system:operate`); the status's `run` follows it. 409 `update_unavailable` where the install script didn't set piqueld up or without a newer build, `update_running` while a run hasn't finished |
| POST | `/api/v1/system/updates/rollback` | Return to the previous build the same way (`system:operate`); 409 `update_unavailable` without one |
| POST | `/api/v1/system/updates/restore` | Restore a pre-migration backup the status lists, `{"backup":"pre-41-1796300897000"}`, the same way, discarding every change since (`system:operate`); 409 `update_unavailable` for one it doesn't list |
| GET | `/api/v1/github` | The connected [GitHub App](../applications/github.md), never its private key or webhook secret, with its `source`, whether it `overrides_stored`, the `webhook_url` GitHub must deliver its pushes to, `public_traffic`, and `last_delivery_ms`, when piqueld last accepted a signed delivery since it started or the webhook changed (`system:read` or `settings:manage`) |
| GET | `/api/v1/github/check` | Returns the verified `configured_app` for an app set in the configuration file. Lists the app's `installations`, each with its `account`, `all_repositories`, `push` and `suspended`, the `webhook_url` set on GitHub, and its `latest_delivery`, with GitHub's `status_code` and `status` (`system:read` or `settings:manage`). 404 without an app, 502 `github_unavailable` when GitHub can't be reached or turns the request away for now, 502 `github_refused` when it refuses the app's key or reports a different app or owner from the configuration file |
| POST | `/api/v1/github/app/form` | Start connecting a GitHub App, `{"organization": "example"}` or `{}` for the signed-in GitHub account (`settings:manage`): the `url` a browser posts the `manifest` form field to. `"mode": "repositories"` gives repository access only; `"mode": "push"` also reports pushes to the webhook hostname; without `mode`, the app reports pushes when piqueld has a webhook hostname. GitHub returns to the dashboard's settings with a code that works for an hour, or, given `"loopback_port": 43123`, to `http://127.0.0.1:43123/callback` on the browser's machine. 409 `github_app_connected` while one is connected, 503 `secret_storage_unavailable` when the secret master key can't store its credentials, 409 `github_webhook_hostname_missing` for `push` without a webhook hostname. 409 `integration_pinned` while `[github.app]` is set |
| POST | `/api/v1/github/app` | Connect the app GitHub created, `{"code": "…", "state": "…"}` as GitHub returned them (`settings:manage`); 409 `github_app_connected` while one is connected, which leaves the code to connect once it is disconnected, 400 `github_flow_unknown` for a flow this daemon didn't start within the hour or already finished, 502 `github_refused` when GitHub refuses the code, 502 `github_unavailable` when it can't be reached or turns the request away for now. 409 `integration_pinned` while `[github.app]` is set |
| DELETE | `/api/v1/github/app` | Delete the saved GitHub App credentials and return the saved app. A configured app stays active. Nothing changes on GitHub (`settings:manage`). 404 when no app is saved |
| PUT | `/api/v1/github/app/webhook` | Turn the app's push delivery on: point its webhook on GitHub at the webhook hostname, with a new secret piqueld stores, keeping the app and its installations (`settings:manage`). Run it again after the webhook hostname changes. `activate` is `true` when the webhook must still be made **Active** and subscribed to **Push** in the app's settings, which GitHub's API can't do. 404 without an app, 409 `github_webhook_hostname_missing` without a webhook hostname, 409 `setup_restarting` while a restart applies a changed one, 502 `github_refused` when GitHub refuses, which changes nothing, 502 `github_unavailable` when it can't be reached or its answer is lost: run it again, since GitHub may have changed already. 409 `integration_pinned` while `[github.app]` is set |
| DELETE | `/api/v1/github/app/webhook` | Turn the app's push delivery off: piqueld forgets the webhook's secret and refuses its deliveries, and returns the app (`settings:manage`). The webhook stays active on GitHub until you turn it off there. 404 without an app. 409 `integration_pinned` while `[github.app]` is set |
| POST | `/api/v1/system/builder/check` | Check the [build machine](configuration.md#build-machine)'s BuildKit node through Buildx and anonymous access to the registry API (`system:operate`); returns that `BuilderCheck`, which names no address and becomes the status's latest check, or 404 `builder_not_configured` without a build machine |
| GET | `/api/v1/system/build-machine` | The [build machine](configuration.md#build-machine) images build on (`system:read` or `settings:manage`): `source` is `configured` while `[build] builder` and `repository` pin it, `changed` when connected through the API, `default` while images build on the host; `stored` says whether one is saved through the API; `status` is its BuildKit daemon, repository and latest check, with `failed` naming `buildkit` or `registry` when a check fails |
| PUT | `/api/v1/system/build-machine` | Connect a build machine, or change it, `{"builder": "tls://build.example.ts.net:1234", "repository": "registry.example.ts.net:5000/piqueld"}` (`settings:manage`). piqueld verifies the BuildKit node and registry API before saving them, and builds that start afterwards use them. 400 for an invalid pair, 409 `integration_pinned` while the configuration file sets them, 422 `build_machine_check_failed`, naming the failed check, which keeps the build machine in use |
| DELETE | `/api/v1/system/build-machine` | Disconnect the build machine saved through the API, so builds that start afterwards run on the host (`settings:manage`). Works while the configuration file pins one, removing only the saved one; 404 when none is saved |
| GET | `/api/v1/openapi.json` | Generated API schema |
| GET | `/api/v1/applications?name=…` | Paginated application summaries (up to 100 per page), each environment with its `status` and `latest_operation`; `name` returns only the application with exactly that name |
| GET | `/api/v1/applications/{id}` | Full latest accepted application intent and its environments, with `drift`: how they differ from the environments the saved manifest [declares](manifest.md#declared-environments) |
| POST | `/api/v1/applications/plan` | Plan a manifest without pulling images; `environment=ID` selects the environment to compare with |
| POST | `/api/v1/applications/apply` | Save configuration by name, converging the environments it [declares](manifest.md#declared-environments); `?deploy=true` also deploys its only environment, or every declared one that builds (`operation_ids`); `?delete_environments=a,b` deletes those whose block it removes (`deletions`) |
| DELETE | `/api/v1/applications/{id}` | Request deletion of every environment and preview; no body. `environments=a,b` must name every environment when there are several |
| POST | `/api/v1/applications/{id}/environments` | Add an environment: `{ "name": "staging", "branch": "main", "commit": null, "expected_generation": 3 }`; `branch` defaults to the one `spec.manifest` names and requires a repository-backed application. `"promote_from": "env-..."` instead creates a promoted environment; it excludes `branch` and `commit` (400 `source_invalid`). A `commit` without `branch` is 400 `revision_invalid`. 409 `environment_declared` for a name the saved manifest declares |
| PUT | `/api/v1/environments/{id}/branch` | Follow another branch, or pin or unpin a commit, without redeploying: `{ "branch": "release", "commit": null, "expected_generation": 3 }`; 409 `environment_promoted` for a promoted environment |
| PUT | `/api/v1/environments/{id}/telemetry` | Grant or revoke an environment's [telemetry](../operations/telemetry.md#receive-telemetry-in-an-application): `{ "granted": true }`; needs `telemetry:grant` and no `expected_generation`. Revoking stops export at once. 404 for previews, which are never granted |
| PUT | `/api/v1/environments/{id}/sync` | Opt an environment into or out of its application's sync: `{ "enabled": true }`; needs no `expected_generation`, and opting in while it syncs needs `apps:deploy` too. 404 for previews, which follow their application |
| PUT | `/api/v1/environments/{id}/source` | Make the environment promoted, `{ "promote_from": "env-...", "expected_generation": 3 }`, or, with `promote_from` null, track the saved manifest or the branch `spec.manifest` names again; deploys nothing |
| POST | `/api/v1/environments/{id}/promote` | Promote a release into a promoted environment: `{ "deployment": null, "release": null, "expected_generation": 3 }`; 202 with `AcceptedPromotion` |
| POST | `/api/v1/environments/{id}/promote/plan` | Plan that promotion, or an earlier `release` for any environment, without changing anything; `PlanView` with `release` |
| GET | `/api/v1/environments/{id}` | Environment metadata |
| GET | `/api/v1/environments/{id}/detail` | Environment, application intent, the `manifest` it deploys, resolved generation, `status`, current release, observed runtime, operation, diagnostics, the URL of each rendered route with its state (see [URL readiness](#url-readiness)), its `links` (see below), and its `volumes`, as `GET /environments/{id}/volumes` lists them |
| GET | `/api/v1/environments/{id}/status` | Intent progress and separate runtime health |
| POST | `/api/v1/environments/{id}/deploy` | Deploy the environment from its source with fresh source resolution; supersede pending work. `branch=NAME` or `commit=SHA` fetches a repository-backed manifest from that revision instead of the environment's branch, for this deployment only. `rebuild=true` builds every Git source again |
| GET | `/api/v1/environments/{id}/deployments` | Deployment snapshots, newest first; `limit` per page, from 1 to 100, three without it. `view=summary` lists each without its manifests: its operation, origin, release, flags, and the `git_sha` and `git_branch` it was read from |
| GET | `/api/v1/environments/{id}/deployments/{deployment}` | One deployment's snapshot; 404 for a deployment of another environment |
| GET | `/api/v1/environments/{id}/deployments/{deployment}/attempts` | Retained outcomes, newest first, 100 per page |
| GET | `/api/v1/applications/{id}/releases` | The application's releases, newest first, twenty per page |
| POST | `/api/v1/environments/{id}/rename` | Delete an environment and create it again, not deployed, under a new name: `{ "name": "...", "expected_generation": 3 }` |
| DELETE | `/api/v1/environments/{id}` | Request deletion of one environment; no body |
| POST | `/api/v1/environments/{id}/reconcile` | Retry the latest operation with its saved inputs once it has ended or failed, starting a stopped environment; an operation still in progress is returned unchanged |
| POST | `/api/v1/environments/{id}/stop` | [Stop](#stopped-environments) the environment: withdraw its routes and scale its services to zero; 202 with its latest operation |
| POST | `/api/v1/environments/{id}/start` | Start a stopped environment, as `reconcile` does; 202 with its latest operation |
| POST | `/api/v1/environments/{id}/restore` | [Restore](#restoring-a-deployment) an earlier, succeeded deployment exactly: `{ "deployment": "operation-..." }`; 202 with `AcceptedOperation` |
| GET | `/api/v1/applications/{id}/previews` | Previews with status, latest operation, hostnames, the `origin` of what they run and branch state (`exists`, `moved`, `gone`, `local` or `unknown`), from one `git ls-remote`, shared by the reads of a repository that arrive while it runs; at most four repositories are listed at once |
| POST | `/api/v1/applications/{id}/previews` | Create and deploy a preview: `{ "branch": "feat/login", "slot": "agent-2" }`; 202 with `CreatedPreview` (`preview`, `operation`, `created: true`), or 200 with the existing preview of that branch and slot and its latest operation (`created: false`), never redeploying it. 409 `preview_requires_repository` without a manifest repository, `preview_limit_reached` over a `previews` limit |
| POST | `/api/v1/applications/{id}/previews/local?branch=…&slot=…` | Deploy a [local snapshot](#local-snapshots): the body is a Git bundle (`application/octet-stream`); 202 with `CreatedPreview`. 408 `snapshot_timed_out`, 413 `snapshot_too_large`, 422 `snapshot_invalid` or `snapshot_base_unavailable` |
| POST | `/api/v1/applications/{id}/previews/prune` | Delete each listed preview whose branch is confirmed gone: `{ "previews": [preview IDs] }`; returns the `DeletedPreview`s and keeps the rest. 502 `repository_unavailable`, deleting nothing, when the repository cannot be read |
| GET | `/api/v1/previews/{id}` | One `PreviewView` |
| POST | `/api/v1/previews/{id}/deploy` | Deploy the head of the preview's branch, replacing a local snapshot it runs; 202 with `AcceptedOperation` |
| POST | `/api/v1/previews/{id}/restore` | Restore an earlier, succeeded deployment of the preview exactly, as for an [environment](#restoring-a-deployment); 202 with `AcceptedOperation` |
| DELETE | `/api/v1/previews/{id}` | Delete the preview and every volume it created; 202 with `AcceptedOperation` |
| GET | `/api/v1/environments/{id}/volumes` | The [volumes](../applications/volumes-and-files.md#what-happens-to-volume-data) the environment binds its volume names to, as `VolumeView`s: `id`, `docker_name`, `pool` (`local`), `state` (`attached` or `detached`), `binding` (application, environment and `name`), `size_bytes` and `measured_at_ms` once measured, and `created_at_ms` |
| PUT | `/api/v1/environments/{id}/volumes/{name}` | Attach a detached volume under `name`, mounted from the next deployment: `{ "volume": "volume-..." }`; needs `apps:write` and `system:operate`. 409 `volume_name_undeclared` when it deploys the saved manifest and that declares no volume `name`, `volume_name_bound` when the environment binds `name` already, `volume_attached` for an attached volume, `volume_preview` for a preview or a live preview's volume |
| GET | `/api/v1/volumes?detached=true` | Every volume, attached ones first, or only detached ones, each with `detached_from` (application, environment and `name`) when known (`system:read`) |
| GET | `/api/v1/volumes/{volume}` | One `VolumeView` (`system:read`) |
| DELETE | `/api/v1/volumes/{volume}` | Delete a detached volume and its data, even if the client disconnects meanwhile (`system:operate`); 409 `volume_attached` for an attached one |
| GET | `/api/v1/operations/{id}` | Inspect progress, attempt count, and safe diagnostics |
| GET | `/api/v1/operations/{id}/timeline` | The operation's [timeline](#operation-timelines): its steps, done and left |
| GET | `/api/v1/operations/{id}/timeline/stream` | Follow the timeline live through SSE |
| GET | `/api/v1/events` | Paginated informational history, oldest first |
| GET | `/api/v1/events/kinds` | The distinct kinds of the events the caller may read, in name order, to filter the history by `kind` |
| GET | `/api/v1/events/stream` | Replay and follow history as server-sent events; see [event history](#event-history) |
| GET | `/api/v1/environments/{id}/exec` | WebSocket streaming a command in a running service task |

## Local snapshots

`POST /api/v1/applications/{id}/previews/local?branch=feat/login&slot=agent-2`
deploys a snapshot of a local worktree, which `piquelctl preview deploy
--local` makes, to the preview of `branch` and `slot`. It needs
`previews:deploy` (included in `apps:deploy`) and no `expected_generation`, and creates the preview first if needed, as
`POST /api/v1/applications/{id}/previews` does: idempotently, within the
`previews` limits. The response is always 202 with `CreatedPreview`, whose
`created` says whether the preview was new, and a new deployment.

The body is a Git bundle, sent as `application/octet-stream` (a
`Content-Length` lets the daemon refuse it early), of exactly one ref pointing
at the snapshot commit. A thin bundle needs prerequisites (at most 64), which
the daemon fetches from the application's repository: its base and, for a
history with merges, ancestors of that base. `422 snapshot_base_unavailable`
(with `details.prerequisites`) means it could not fetch them: push the base,
or send a complete bundle. The body is streamed to the daemon's data directory
and refused with `413 snapshot_too_large` (with `details.limit`) once it
exceeds `snapshots.max_upload_bytes`, which is separate from the 2 MiB limit
of other bodies, and also once its files and directories (or the prerequisites
fetched for it) take more than `checkouts.max_bytes`, which `details.limit`
then names, or number more than 500,000. `SystemStatus.snapshots` reports
these limits. The daemon receives two uploads at a time, each holding its slot
until its deployment is accepted; a body that sends nothing for 30 seconds, or
an upload not received within 10 minutes, fails with `408 snapshot_timed_out`.
The bundle is received into a new repository of its own: a malformed header, a
bundle `git bundle verify` rejects, an object that fails Git's checks,
prerequisites that are not all ancestors of one of them, the base, or a
snapshot that does not descend from its base is `422 snapshot_invalid`.

The deployment's `origin` is `{ "type": "local", "commit": …, "base": … }`
(`base` absent for a complete bundle). It reads its manifest from the snapshot
at the application's manifest path, renders `git.sha` as the snapshot commit,
and builds `repository = "self"` services from the snapshot, through the
preview's usual path, `previews` bounds and build priority included. It
records the branch's head, or its absence, for deploy on push, so a snapshot
stays until its branch moves or is first pushed. `PreviewView.origin` is the
origin of what the preview runs (of its latest deployment before one was
prepared), and its `branch` is `{ "state": "local", "head": … }` (`head`
absent while the branch was never pushed) while it runs or deploys a local
snapshot, even after a redeployment of its branch failed; pruning keeps such
previews. Snapshots no preview's latest deployment uses are removed on the next
full reconciliation scan.

## Field endpoints

All paths below are relative to `/api/v1/applications/{id}`. Edits accept
`expected_generation=N` (required unless `force=true`), `deploy=true|false`
(default false), and `Idempotency-Key`. They return `Envelope<SavedApplication>`
with HTTP 200 for saving or HTTP 202 when a deployment is accepted.
`deploy=true` deploys the application's only environment, or every environment
its manifest declares that builds, and otherwise fails with 409
`environment_required` (listing them in `details.environments`) when it has
several or none. The server
loads, edits, validates, and saves the manifest atomically; clients do not need
to read and replace it.

| Method | Path | JSON body |
| --- | --- | --- |
| PUT | `/name` | `{ "value": "new-name" }` |
| POST | `/services` | `Service` (new name required) |
| DELETE | `/services/{service}` | None |
| POST | `/volumes` | `{ "name": "data" }` |
| DELETE | `/volumes/{volume}` | None; mounted volumes are rejected |
| PUT | `/routes` | `{ "value": [{ "hostname": "notes.example.com", "service": "web", "port": 3000 }] }`; replaces this application's routes |
| PUT | `/jobs` | `{ "value": [{ "name": "migrate", "service": "web", "command": ["notes", "migrate"], "run": "before-rollout", "timeout_seconds": 300, "volume_access": "read-only" }] }`; replaces the jobs, in execution order |
| PUT | `/exports` | `{ "value": [{ "service": "api", "applications": ["notes"], "previews": false }] }`; replaces the services other applications may reach |
| PUT | `/generated-secrets` | `{ "value": [{ "name": "database-password", "generate": { "type": "random", "bytes": 32, "encoding": "hex" } }] }`; replaces the `spec.secrets` declarations, keeping values already generated |
| PUT | `/imports` | `{ "value": [{ "application": "auth", "service": "api", "environment": "staging" }] }`; replaces the services of other applications this one reaches; `environment` is optional |
| PUT | `/variables` | `{ "value": { "defaults": { "domain": "piquel.fr" }, "environments": { "staging": { "domain": "staging.piquel.fr" } }, "previews": { "domain": "preview.piquel.fr" } } }`; replaces every variable value, clearing those it omits |
| PUT | `/environments/{environment}/visibility` | `{ "value": "private" }`; sets the route [visibility](../networking/private-routes.md#make-an-environments-routes-private) ceiling of the environment with that name |
| PUT | `/environments/{environment}/rollback` | `{ "value": "manual" }`; sets what happens when the rollout of the environment with that name fails: `automatic`, `manual`, or `null` for the default ([rollback](manifest.md#rollback)) |
| PUT | `/services/{service}/name` | `{ "value": "worker" }` |
| PUT | `/services/{service}/replicas` | `{ "value": 3 }`, or a reference such as `"${{ vars.web_replicas }}"`; typed fields accept references |
| PUT | `/services/{service}/source` | `{ "value": Source }` |
| PUT | `/services/{service}/source/image` | `{ "value": "nginx:stable" }` |
| PUT | `/services/{service}/source/git/{url,branch,commit,dockerfile,context}` | `{ "value": "..." }`; commit may be null |
| PUT / DELETE | `/services/{service}/environment/{key}` | PUT: `{ "value": "..." }`; DELETE: none |
| PUT | `/services/{service}/{command,arguments}` | `{ "value": ["element", "..."] }` |
| PUT | `/services/{service}/mount` | `Mount`; adds/replaces by container target |
| DELETE | `/services/{service}/mount` | `{ "value": "/container/target" }` |
| PUT | `/services/{service}/file` | `ServiceFile`, e.g. `{ "target": "/etc/app/motd", "content": "hello" }`; adds/replaces by container target |
| DELETE | `/services/{service}/file` | `{ "value": "/container/target" }` |
| PUT | `/services/{service}/depends-on` | `{ "value": ["db"] }`; replaces the services that must be healthy before this one rolls out |
| PUT | `/services/{service}/receives-telemetry` | `{ "value": true }`; makes the service the application's [telemetry receiver](manifest.md#telemetry-receivers) |
| PUT | `/services/{service}/rollout` | `{ "value": { "order": "stop-first", "monitor_seconds": 30 } }`; replaces the rollout block, and omitted fields use their defaults |
| PUT | `/services/{service}/secrets` | `{ "value": [{ "name": "token", "target": "/run/secrets/token" }] }`; replaces file references without exposing values |
| PUT | `/services/{service}/security` | `{ "value": { "user": "1000:1000", "read_only_root": true, "drop_capabilities": true, "no_new_privileges": true } }`; replaces the container's [hardening](manifest.md#security) |
| PUT | `/services/{service}/healthcheck` | `{ "value": HealthCheck }`; null clears |
| PUT | `/services/{service}/healthcheck/{port,path,command,interval,timeout,start-period,retries}` | Typed `{ "value": ... }` |
| PUT | `/services/{service}/resources/{cpu,memory}` | `{ "value": 500 }`; null clears the selected limit |
| PUT / DELETE | `/repository` | PUT: `{ "value": RepositoryManifest }`; DELETE: disconnect |
| PUT | `/repository/{url,path}` | `{ "value": "..." }`; every environment fetches from them. Branches belong to environments: see `/api/v1/environments/{id}/branch` |
| PUT | `/repository/sync` | `{ "value": { "mode": "poll", "interval_seconds": 300 } }`, `{ "mode": "webhook" }`, or `{ "mode": "off" }`. Turning sync on needs `apps:deploy` too, as does saving or connecting with it on |

The braces listing multiple names denote separate documented endpoints. Nested
source/check settings require the appropriate variant; switch variants through
`source` or `healthcheck`. Unknown fields, missing values, invalid manifests, and
missing resources are rejected. Optional values must explicitly use null to clear.
The same validation rules apply even with `force=true`. Repository-backed
applications accept every edit; each applies to the manifests their deployments
fetch (see [editing repository-backed applications](manifest.md#editing-repository-backed-applications)).
Disconnecting a repository preserves saved services and volumes for local editing.
Renaming a service updates its routes, its jobs, its export, and dependents'
`depends_on`; removing a service removes its routes, jobs, and export and drops
it from other services' `depends_on`.
Jobs inherit the referenced service's `depends_on`, including transitive
dependencies. Those services converge before the job starts; other services
wait for all jobs to succeed. If a dependency has its own jobs, they must appear
earlier in the job list (`job_dependency_order_invalid`). `volume_access` is
`read-only` (the default) or `exclusive`; exclusive access needs the service
to mount a writable volume, and no startup dependency may mount any of those
volumes (`job_volume_access_invalid`). A job's optional `environment` and
`secrets`, shaped like a service's, are added to its service's for the job's
container only; a variable or secret target the service already sets is
rejected with `job_setting_conflict`.
Routes remain saved while their kind of traffic is off, and become active only
after deployment with `ingress.public` or `ingress.private` on.

For dashboard forms, typed section endpoints also allow atomically replacing
`/volumes`, service `/environment`, `/mounts`, `/files`, `/resources`, `/general`
(source and replicas), and `/process` (command and arguments). These never replace
the complete application manifest. See the generated OpenAPI document for exact
request schemas and error responses.

`POST /api/v1/applications` with `{ "value": "name" }` creates an empty application,
requiring the name to be absent. It supports `deploy` and `Idempotency-Key`.
Full-manifest apply remains available for import.

Saving and deployment acceptance work while Docker is unavailable. Execution
errors are recorded asynchronously. Plan requires runtime observation and
returns `503 docker_unavailable` during an outage. Environment detail remains
readable and reports unavailable runtime observation as a diagnostic.

Apply and plan accept JSON `{ "manifest": ..., "expected_generation": 3,
"expected_application_id": "app-..." }`, or complete TOML with
`Content-Type: application/toml` or `text/toml`. TOML preconditions use
`X-Expected-Generation` and `X-Expected-Application-Id`. A malformed
application ID returns 400: `json_malformed` in JSON, `application_id_invalid`
in the header.

Every mutation of an application or one of its environments, except sync opt-ins,
telemetry grants and previews, is conditioned on the inspected application revision. Apply, deploy, delete, [field edits](#field-endpoints), environment renames,
and environment creation require preconditions unless the endpoint is explicitly
called with the query parameter `force=true`. Missing preconditions return 400
`precondition_required`. Apply requires generation zero to create an absent name,
or both the inspected application ID and generation to update an existing name.
Generation zero for a taken name returns 409 `application_name_collision`, as
renaming to a taken name does.
Deploy, delete and field edits require `expected_generation` in their query;
environment creation, environment renames, source changes and promotions take
it in JSON.
Revision mismatches return 409 `generation_conflict`; identity mismatches return
409 `identity_conflict`. Checks and acceptance are atomic.

Force overrides both revision and name-based identity preconditions, even if stale
values were supplied. Forced apply overwrites whichever application currently has
the manifest name, or creates one if absent. ID-based mutations still target their
URL's ID. Force never bypasses manifest validation, resource ownership, or rename
busy/name-collision checks, and needs the same [permissions](../accounts/permissions.md)
as the change without it.

Reconcile acts on the current intent without requiring preconditions;
it accepts an optional `expected_generation` query for callers that want one.
Reconcile can continue an already-requested deletion. Plan preconditions are
also optional. The CLI supplies apply/delete/rename preconditions automatically;
`--yes` skips confirmation and `--force` requests the override independently.

Configuration generation starts at 1 and advances on saves, changed names,
application deletion intent, and environment creation, renames, deletions, and
branch and source changes,
since environment names select `[spec.environments.<name>]` configuration.
Deployments leave it unchanged; each environment records the revision it last
resolved as `resolved_generation`, which environment changes and application
renames keep current unless the configuration renders the changed name
(`${{ app.name }}`). Apply replaces the full configuration without merging. It returns
200 with `SavedApplication` (`application_id`, `generation`, null `operation_id`
and empty `operation_ids`). With `?deploy=true`, apply atomically saves and
deploys, returning 202 with one ID per deployed environment in `operation_ids`
(`operation_id` is the first). Saving during deletion is rejected.
`?delete_environments=a,b` confirms deleting those environments, whose
`[spec.environments.<name>]` block the saved manifest must have and the new
one remove while keeping at least one block: apply then requests their deletion in the same transaction, needs
`apps:delete` too, and lists each deletion in `deletions` as an
`AcceptedOperation`. A name the new manifest declares fails with 409
`environment_declared`, and any other name whose block it doesn't remove,
including environments that don't exist, are already being deleted or the
saved manifest doesn't declare, and every name when the new manifest has no
blocks, with 422 `environment_unknown`. Environments whose block it removes that the request
doesn't name keep running, no longer declared. A deleted environment's route
hostnames pass to the environment of the same application that now renders
them, and its routes leave what the gateway serves in the same transaction.

Deploy captures exactly the inspected saved revision, returning 202 with
`AcceptedOperation`. The saved manifest is rendered for the environment when
captured (repository manifests once fetched): a reference without a value
fails the request with 422 and `variable_value_missing` in `details.errors`.
Deployment snapshots record the captured manifest as `template`, the rendered
values as `variables`, and the rendered manifest as `application` (null until a
repository manifest is fetched). A fetched file's own `spec.manifest` is ignored:
the snapshot's `template.spec.manifest` is the repository, path, and revision it
was actually fetched from. When the file names another repository URL or path,
the snapshot's `warnings` lists `manifest_connection_ignored`; branches are not
compared, since they differ between environments. Every explicit Deploy creates a new snapshot and supersedes
pending work, even for unchanged configuration. It resolves image tags again;
matching healthy containers need no restart. Empty applications are valid: an
empty deployment removes services and networks while retaining volume data.

Reconciliation and retries use deployment snapshots and their prepared digests,
never newer saved edits. Configuration saves do not supersede operations. Deployments and
attempt outcomes remain indefinitely until environment deletion. The deployments
response distinguishes `current_target`, `last_successful`, and mutable operation
progress. A failed rollout is rolled back only in environments with
[automatic rollback](manifest.md#rollback), by a new restore deployment.
History endpoints accept `cursor` for subsequent pages.

## Restoring a deployment

`POST /api/v1/environments/{id}/restore` with `{ "deployment": "operation-..." }`
deploys an earlier deployment of the environment again exactly as it ran: its
rendered manifest and values, its release, its prepared target with the same
images, and the secret versions it pinned. The new deployment's origin is
`{ "type": "restore", "deployment": "operation-..." }`, and it becomes the
maintained target like any other deployment. Nothing is rendered, fetched or built, and no newer input
is substituted. Jobs never run, on the restore or on its retries: an earlier
deployment's before-rollout migrations must not run against newer data. Volume
contents and migrations are not reverted.

It needs `apps:deploy`, no `expected_generation`, and supersedes pending
work. Before anything is accepted it fails with 404 for a deployment of another
environment, 409 `deployment_not_restorable` (`details.deployment`) for one
that never succeeded, and 409 `image_unavailable` naming the service and image
when an image is gone and can't be pulled again by digest; a missing registry
image is re-pulled first. Acceptance fails with 409
`restore_secrets_unavailable`, listing in `details.secrets` every secret whose
pinned version was deleted or discarded by key recovery since, with
`secret_access_denied` for a stored secret whose access list no longer allows
the environment (access narrowed since applies; only versions are kept), and
with `secret_deleting` while one is being deleted. Links stay bound to the
applications the deployment bound while they exist, so an application that
took a bound one's name since gains nothing. A request repeating an accepted
one's `Idempotency-Key` returns its response before any check. Previews
restore through `POST /api/v1/previews/{id}/restore`, which needs
`previews:deploy`.

Each successful preparation in an environment that builds its own source (one
deploying the saved manifest or following a branch) records an immutable
release, and the deployment's `release` names it; a promotion's deployment
names the release it received. A `ReleaseView` holds the
captured manifest with references unresolved (`release.template`), the commit it
was read from when repository-backed (`release.commit`), each service's
provenance and image (`release.sources`: the registry digest of an image pulled
by reference, or the commit and local image ID of a Git build), and
`fingerprint`, each service's rendered build inputs by field: `source.image`,
or `source.repository`, `source.commit`, `source.build.dockerfile`,
`source.build.context`, `source.build.args.<NAME>`, and `source.build.target`.
`content_hash` covers the whole captured manifest (including its name and the
branch it was read from, which `${{ app.name }}` and `${{ git.branch }}`
render), its commit, and every source; preparations of one application with the
same hash share one release,
so environments running the same content name the same release. Releases
belong to the application: deleting an environment keeps them, and they are
removed with the application. `EnvironmentDetailView.release` names the release
the environment's current target runs. A recorded digest does not guarantee
the image still exists on the host: `availability` says whether it does, as
`{"state": "present"}`, `{"state": "pullable", "missing": [...]}` when only
registry images are missing, which deploying the release pulls again by
digest, or `{"state": "unavailable", "missing": [...]}` when a built image is
gone, each missing entry naming its `service` and `image`. It is absent when
Docker can't be asked. Deployments that use a retained image again fail with
`image_unavailable`, naming the service and image, when it is gone and can't
be pulled again; see
[image retention](daemon-settings.md#images-section).

A release can be rendered for another environment of its application without
rebuilding: its own manifest renders with that environment's variables, and
every build input must render exactly as in its fingerprint. Otherwise the
release is incompatible there (422 `manifest_validation_failed` with a
`release_incompatible` error per field in `details.errors`, its `path` e.g.
`web.source.build.args.VITE_ORIGIN`), typically because a build argument bakes
in one environment's domain. Promotion uses this.

A [promoted environment](manifest.md#promoted-environments) never
builds or fetches: deploying it returns 409 `environment_promoted`, making an
environment promoted returns 409 `application_busy` while a deployment of it
is requested or running, and retrying an earlier deployment that never
prepared fails with that diagnostic. Its source must be another live environment of the application,
never a preview (422 `promotion_source_invalid`, `details.environment`), and
must not promote from it, directly or through others (422 `promotion_cycle`,
`details.environments` lists the chain). Deleting an environment others promote
from returns 409 `promotion_source_in_use`, naming them in
`details.environments`.

`POST /api/v1/environments/{id}/promote` takes the source's current deployment
by default; `deployment` requires it to still be that one (409
`promotion_source_changed` otherwise), and `release`
deploys an earlier release of the application instead, with the environment's
current secrets and no source check. Both together return 400
`promotion_invalid`. Like Deploy, it requires `expected_generation` unless
forced, needs `apps:deploy`, and supersedes pending work; it never advances the
application revision. Before anything is captured, and after checking those
and the revision, it checks that the source's
current deployment succeeded, recorded a release, and its services run as
deployed and healthy now (409 `promotion_source_not_ready`, `details.environment`),
that the release instantiates for the environment (422, `release_incompatible`),
that every stored secret it mounts exists and allows the environment (409
`secrets_unavailable`, with every problem in `details.secrets` as
`{ "problem": "missing" | "access_denied" | "unavailable" | "deleting", "secret": name }`;
`unavailable` is a stored value key recovery discarded, and `deleting` covers
generated secrets too), and that its images are present or can be pulled again
by digest (409 `image_unavailable`). A request repeating an accepted one's
`Idempotency-Key` returns its response before any check. Acceptance checks
the source again in its transaction: a source whose current deployment is no
longer the requested or checked one returns 409 `promotion_source_changed` with
`details.environment` and `details.deployment`. Promoting into an environment
that builds its own source returns 409 `environment_not_promoted`.

The release's own manifest is rendered with the environment's
`[spec.environments.<name>]` block and variables from that manifest and
compiled with the release's images, and the prepared target is saved with the
accepted deployment. `AcceptedPromotion`
is an `AcceptedOperation` with the pinned `release_id` and its `origin`.
`DeploymentView.origin` records where every deployment came from:
`{ "type": "build" }`, `{ "type": "promotion", "environment": "env-...",
"deployment": "operation-..." }`, `{ "type": "release" }` for a release
deployed by ID, `{ "type": "restore", "deployment": "operation-..." }` for a
[restored](#restoring-a-deployment) deployment, with `"rolled_back":
"operation-..."` naming the failed deployment when an
[automatic rollback](manifest.md#rollback) restored it, or `{ "type": "local",
"commit": "...", "base": "..." }` for a [local snapshot](#local-snapshots)
deployed to a preview. `ReleaseView.promotions` lists, newest first, the deployments
that received the release (`environment_id`, `deployment_id`, `origin`,
`created_at_ms`).

`POST /api/v1/environments/{id}/promote/plan` takes the same body, ignores
`expected_generation`, and needs `apps:read`. It applies the source checks and
`release_incompatible`, then returns a `PlanView` whose `changes` compare the
rendered release with the environment's current deployment and whose `plan`
compares it with the observed runtime. Its `release` is a `ReleasePlan`: the
`ReleaseView` with `availability`, the `origin`, `new_volumes` that would be
created empty, and every unusable secret in `secrets`, which do not fail the
plan. An `unavailable` release adds a blocking `image_unavailable` diagnostic
for each missing image, since promoting it would fail. Plans of an earlier
`release` work for any environment.

Mutations of applications, environments and previews accept an optional
`Idempotency-Key` (1–128 ASCII letters, digits, `-`, `_`, `.`, or `:`; 400
`invalid_request` otherwise), except those of secrets,
volume attachments and `preview prune`. The CLI generates one UUID per command, or
sends `--request-id`, and reuses it for transport retries. The daemon atomically
stores the accepted response and a fingerprint of the normalized request for
24 hours. The fingerprint leaves out the preconditions a caller
inspects beforehand, `X-Expected-Generation` and the expected application ID,
and what it derives from them, apply's `delete_environments`, so a rerun that
inspected the application again still matches. A matching
request returns the original response before checking the current generation,
even after restart, failure, or supersession. It never restarts the operation. Different input,
or another account, under the same key returns 409 `request_id_conflict`. Expired keys are treated as
new requests subject to current preconditions. Receipts contain no manifests or
raw request bodies, and do not guarantee exactly-once Docker effects. Force is
part of request identity: retrying a forced request replays its receipt instead of
overwriting intervening changes again. A new forced command needs a new key.

Renaming an application with the `PUT /name` [field endpoint](#field-endpoints)
deploys nothing unless asked with `deploy=true`. It rejects pending/running operations in any
environment and deletion intent with 409 `application_busy`, occupied names
with 409 `application_name_collision`, and repository-backed applications, whose
name their fetched manifests must keep, with 409 `repository_managed`. It preserves the stable ID, runtime
resources, and operation identity; a changed name advances generation and records
an `application_renamed` event in the application's history. Update the manifest's name before
subsequent name-based apply.

Environment creation and rename return 200 with `EnvironmentView`. Names follow
the logical-name rules and are unique within the application (409
`application_name_collision`). A new environment starts `not_deployed`.
Renaming deletes the environment, as `DELETE` does, and returns the
`not_deployed` environment it creates under the new name, with the old one's
source and sync, and its route hostnames; it needs `apps:delete` as well as
`apps:write`, and fails with 409 `promotion_source_in_use` while another
environment promotes from the old one, and with 409
`application_name_collision`, naming it in `details.environment`, while an
environment with the new name is still being deleted. A repository-backed
application's declared environment fails with 409 `environment_declared`,
naming it in `details.environment` and the new name in `details.name`: rename
its block in the repository, then delete the old environment. Renaming a declared environment moves
its `[spec.environments.<name>]` block in the saved manifest, which sets the
new environment's source when the block has one. Every environment reserves the hostnames the manifest
it deploys renders for it, so environments of one application may use different
hostnames through variables; two that render the same hostname fail with 409
`hostname_conflict`. Creating, deleting, or renaming to a name the saved manifest
[declares](manifest.md#declared-environments), or changing the
branch, source or sync of one whose block sets its source, returns 409
`environment_declared`, naming it in `details.environment`. An application
edit that would add a `[spec.environments.<name>]` block for a name no
environment has, or that names one, like setting its visibility, even when it
would add none, fails with 422 `environment_unknown`, naming it in
`details.environment`. Creating an
environment with a `branch`, or changing the branch of one,
for an application without a manifest repository fails with 422
`manifest_validation_failed` and `manifest_repository_required` in
`details.errors`. An invalid branch or commit fails with 400
`git_branch_invalid` or `git_commit_invalid`, as for previews. Changing a branch or source
advances the application revision and leaves that environment unresolved until
it deploys or is promoted into.

Deleting an application requests deletion of each environment and preview and
returns 202 with `DeletedApplication` (`application_id`, `generation`, and one
`AcceptedOperation` per environment and preview). Previews need no confirmation. With several environments, `environments`
must list every environment name (409 `environment_confirmation_required`
otherwise, naming them in `details.environments`); force never skips this. The
application disappears with its last environment; an application without
environments is removed immediately. Deleting one environment keeps the
application and its other environments.

Operations have kind `apply`, `refresh` (the stored kind used by Deploy), or `delete`
and state `requested`,
`running`, `succeeded`, `failed`, `cancelled`, or `superseded`. New intent marks
pending/running older operations `superseded`, separately from cancellation.
The CLI treats supersession as success with an explicit outcome and stops waiting
immediately, without following the replacement. Each execution increments
`attempt`. Deployment attempt outcomes remain available even after event pruning.
Deletion detaches the environment's volumes, keeping their data, and
completes only after runtime absence is verified.
It then removes the environment, its operations, deployments, attempts, builds,
and receipts. Its events stay in the application's history until the application
is deleted. Clients waiting for deletion poll environment (or application)
absence; its operation endpoint also returns 404 after cleanup.

Plan returns 200 with a `PlanView`, no durable changes, and no image pulls.
The response includes the inspected generation (zero for an absent name), an
`identical` flag, latest operation, redacted manifest field changes, a runtime
plan, each service's effective rollout order (`derived` or `explicit`) and
monitor window, and `variables`: the value of every reference in scope for the
selected environment. The manifest is rendered for that environment; a missing
value fails with 422. `environments` lists how saving the manifest would change
the application's environments: `create`, `source` and `sync` changes,
`delete` for environments whose block it removes, which a save deletes once
`?delete_environments` names them, and `undeclared` environments it doesn't
declare (see
[declared environments](manifest.md#declared-environments)). A `start-first` order set on a service with a writable volume adds
a non-blocking `rollout_start_first_writable_volume` warning to the plan. Each job
appears as a `run_job` action where the deployment runs it, and a job that
stops its own service, or an exclusive job, adds a non-blocking
`job_stops_services` warning naming the services it stops. When the selected
environment rolls back automatically, each routed service without a health
check adds a non-blocking `rollback_without_health_check` warning, to plans and
to promotion plans. For an existing
environment, each import that would not connect adds a non-blocking
`import_unconnected` warning, as do promotion plans. A service receiving
telemetry in an environment not granted it adds a non-blocking
`telemetry_not_granted` warning, to plans and to the deployment. Manifest
differences and the runtime plan compare with the environment selected by
`environment=ID` (by default the application's only environment): its last
deployment snapshot, not saved configuration, and its observed runtime. Without a
selection and with several environments, they compare the saved manifests as
written and the runtime plan is empty. `runtime_coverage` says how much of the
runtime change the plan lists: `complete`; `resolution` when sources must be
resolved or built first, so the plan lists those actions and declared jobs,
while network, volume and service changes are
planned by the deployment; or `omitted` without an environment. A new application renders for the
first environment it declares that builds, or `production`. An environment of another
application returns 404, and a promoted one 409 `environment_promoted`: plan its
promotion instead. Image tags report resolution requirements even when unchanged,
matching Deploy's refresh behavior. Environment,
command, argument, and health-check values are redacted in plans, including
runtime actions. Execution computes its own unredacted plan after preparation.
Plans cannot freeze mutable tags or runtime state.

Events accept optional `cursor`, `limit` (1–100, default 50), and the filters
listed in [event history](#event-history), such as
`application_id` and `environment_id`. They survive ordinary operation pruning
and environment deletion, and are removed with their application.
Application-level facts (edits, renames) are recorded once, without an
environment: filter by `application_id`, not `environment_id`, to include them.
Event retention is independently configured by `retention.event_days` (default
90; zero disables pruning). Events contain safe diagnostics and identifiers,
never manifests, environment values, or raw Docker errors. Failure events preserve
`error_code`, `phase`, and `resource`; an operation's `phase` and `resource` are
those of the latest step its current attempt journaled: an action, such as
`building_git` on `web`, or a recorded plan, `preparing` or `planning`, whose
resource names what blocks it, if anything. A failed operation shows the
step it failed on instead: its latest failed action as it failed, if it had
one, since a source prepared alongside it may finish after the failure, and
cleanup failing later changes nothing. A requested operation has none, and so has
one whose events expired with `retention.event_days`.
`phase` names what a journaled action does, such as `building_git`,
`run_job` or `ensure_service`. Some events carry a `detail` object tagged by
its `type` field: typed configuration edits (`application_edited`) record
`{"type": "edited", "field": "jobs"}`, naming the part of the configuration
they changed. Significant resource mutations and active-target repairs are recorded,
while unchanged observations and timer ticks are omitted.

The API requires a session cookie or bearer credential on every transport,
except from the [host operator](../accounts/recovery.md#the-host-operator) on the Unix
socket. Only setup and sign-in endpoints, `auth/status` and TCP `/health` are public;
the [OpenAPI document](../../openapi-v1.json) marks the public API endpoints. What each caller may do is decided by its
[grants](../accounts/permissions.md); every operation names its requirement in the
contract's `x-piqueld-access` extension. TCP requests also validate Host and browser
Fetch Metadata headers before authentication; DNS names need `server.allowed_hosts` (see
[configuration](configuration.md)). Rejected requests return
`403 browser_access_denied`, even without credentials. Authentication checks API mutation origins against
`auth.public_url`, returning `403 origin_mismatch` for rejected origins.
Sensitive actions, like creating credentials and links, handing out `admin`,
`accounts:manage` or `system:operate`, approving a CLI login, or recovering
the secret key, need a passkey sign-in within the last 2 minutes and
otherwise return
`403 reauthentication_required`. When its `details.step_up` is `true`, a
browser session confirms with a passkey through
`POST /api/v1/auth/reauthenticate/start` and `/finish`, then retries. A CLI
login asks `POST /api/v1/auth/device/confirm` for a device request naming
the action, which its own account approves on the dashboard; polling it then
completes without a token, and the login retries. `step_up` is `false` for
API tokens, which never can. The host operator is never asked
(see [confirm with your passkey](../accounts/accounts.md#confirm-with-your-passkey)).
Undecodable URL path parameters return `400 path_invalid`, and malformed IDs
`400 application_id_invalid` or `environment_id_invalid`, with the usual JSON
error and request ID. The dashboard
is served at `/dashboard/`; `/health` is an unversioned TCP liveness endpoint.
The Unix socket serves the API alone. See [the CLI guide](cli.md) and
[the generated contract](../../openapi-v1.json).

Clients sign in with a device login: `POST /api/v1/auth/device/start`, then
`POST /api/v1/auth/device/poll` with the secret `device_code` until someone
approves or denies the `user_code` on the dashboard page
`verification_uri_complete`. A poll answers `denied` once after a
denial, and `POST /api/v1/auth/device/cancel` with the `device_code` withdraws
a request. If that fails with 400, or with 401 because a poll already
completed the request, the login may have been issued or confirmed. A start
with `"client": "mobile"` names the
[mobile app](../accounts/cli-and-tokens.md#approve-the-mobile-app): the page
then opens `piqueld-mobile://auth/return` once the request is decided. That
address is fixed and carries nothing, so the app still polls the daemon for
its login.

`POST /api/v1/mcp` accepts one JSON-RPC message per request. Tool calls
and resource reads return JSON. A [resource subscription](../accounts/agents.md#watch-a-history-resource)
returns `text/event-stream` until cancelled or closed.

OAuth access tokens, which MCP clients get when you
[connect them](../networking/mcp.md#how-clients-sign-in), work only on the MCP
endpoint they were issued for; elsewhere they return
`401 token_audience_mismatch`. The public MCP hostname answers any other
credential the same way.

`POST /api/v1/environments/{id}/deploy` prepares all sources again, including
Git builds. A Git source reuses the image of an earlier build of the
application with the same commit and build settings, while the image is still
present; `rebuild=true` builds every Git source regardless. It requires the
inspected application generation unless forced and
supersedes pending work in that environment. An identical idempotency-key replay
returns the original acceptance. Use `piquelctl env deploy NAME [ENV] --yes` (or
`app deploy NAME --yes` for an application with one environment) to request and
wait for deployment.

When `spec.manifest` is configured, each environment that is not promoted has
`source: branch`, and Deploy first fetches the manifest from that environment's
branch (or the one-off `branch`/`commit`). Once the deployment is prepared, it
becomes that environment's last fetched manifest and, when fetched from the
branch `spec.manifest` names, the application's saved configuration; other
environments keep their own. Its `refresh` operation records
`fetching_manifest` progress and a `manifest_fetched` event with the commit
hash. A fetch advances the generation when it changes the saved manifest, or
when the saved manifest's
[declared environments](manifest.md#declared-environments) change
the source of an environment with a deployment in progress.
Failures use `manifest_not_found`, `manifest_fetch_failed`, or `manifest_invalid`.
Direct apply saves a repository-backed application's configuration like any
other's. Once it read one, `ApplicationView.repository` is the manifest the
application last read from the branch `spec.manifest` names, with its
connection: where the saved manifest differs from it are its
[edits](manifest.md#editing-repository-backed-applications), which
deployments of that branch deploy until a push changes the manifest, and
applying it again (`piquelctl app repository reset`) discards them.
Reconcile retries the latest operation with its saved inputs; deploy refreshes
sources and fetches repository-backed configuration when configured.

`GET /api/v1/applications/{id}/manifest` downloads saved configuration as `application/toml`, with an attachment filename and `Cache-Control: no-store`. It does not observe Docker or resolve sources.

`GET /api/v1/environments/{id}/logs` reads Docker container output for services
owned by this environment and daemon instance. Optional `service` filters by
logical service name; optional `stream=stdout|stderr` filters before limiting
results (omit it for both, including merged terminal output). `tail` defaults to 200 (1–1000) and `since_seconds` to 3600
(1–86400). Records include timestamp, service, task ID, stream and message.
Snapshots read the 256 newest tasks, running ones first, and keep each task's
newest output within an equal share of 1 MiB of collected text (at least
64 KiB), with `truncated` indicating a partial result. Docker retains the source logs; removed containers
have no available history. No output is stored by piqueld.

`GET /api/v1/environments/{id}/logs/stream` follows the same output live
through server-sent events, with the same `service` and `stream` filters. Each
line is a `log` message whose data is a log record and whose ID is the newest
timestamp sent so far. It starts with output written after `after`, an RFC 3339
timestamp at most a day back, or from when it opens without one or with a
later one; a `Last-Event-ID` header
takes the place of `after`, so a reconnecting client resumes after the newest
line it received. Each container's lines arrive in order, but lines of several
containers interleave as they arrive. A resume never repeats a line, but skips
those another container wrote before the newest one received and hadn't
delivered yet: usually a moment's worth, more if the stream dropped while first
replaying output. Tasks that start while the stream is open, such as a
rollout's, are followed too. A malformed `after`
fails with `400 logs_query_invalid`. The stream ends with `stream_error` once
Docker can no longer be read, and otherwise like the
[event stream](#event-history). It needs `logs:read`, like the snapshot.

`GET /api/v1/environments/{id}/exec` opens a WebSocket that runs a one-off
command in a running task of a service (preferring healthy tasks over those
still starting) owned by this environment and daemon instance. Requests that
are not WebSocket handshakes return `426 upgrade_required`. The caller needs
[`apps:exec`](../accounts/permissions.md#application-permissions) on the environment's application; cookie-authenticated
handshakes must send the configured `Origin`, like mutations.

The client's first message is a JSON text message such as `{ "service": "auth",
"command": ["auth-service", "invite", "create"], "stdin": false, "tty": null }`;
`tty` takes an initial `{ "width", "height" }` size and reports terminal output
as stdout. Without it within 30 seconds, the session fails with 408
`exec_request_timeout`. Every later message is binary: a one-byte tag, then the payload, at
most 1 MiB per message. Clients send stdin bytes (1), stdin end (2; ignored with
a terminal, where disconnecting detaches) and terminal resizes (3, `u16` width
then height). Closing the connection, rather than sending stdin end, stops the
session. The daemon only sees the close after reading the input sent before it,
so while a command is not reading its input, the daemon's pings, sent every 5
seconds, notice a client whose connection closed. A client that sends Close
behind unread input but keeps its connection open is noticed when the command
reads or exits, or the daemon shuts down.

The daemon sends stdout (1), stderr (2), and finally either the exit code (3,
big-endian `i64`) or a failure (4): the `u16` HTTP status an equivalent request
would have returned, then the `ErrorBody` JSON. Failures to start the command,
such as an invalid request, `404 not_found` or `409 service_not_running`, arrive
this way too, so browsers can read them. The caller's access is rechecked while
the command runs (see [when access changes take effect](../accounts/permissions.md#when-access-changes-take-effect)); once it is
lost, the session ends with the refusal, such as `401 authentication_required`
or `403`, and the command, like after a disconnect, may keep running. When the daemon shuts down, the connection
closes without a final message. The dashboard's session cookie and page `Origin` authenticate its handshake.
Browsers hide the response to a refused handshake, so the dashboard can only
report that the connection closed before it opened. History
records `command_started` and `command_finished` events, never the command.

`GET /api/v1/system/readiness` reports top-level `ready` plus separate `database`,
`docker`, and `swarm` verdicts. Each verdict has `status: "ready"` or
`status: "failed"`; failed verdicts include a required safe `message`, while ready
verdicts omit it. HTTP 200 means deployment dependencies are available; HTTP 503
carries the same structured envelope when they are not. Probes have bounded
deadlines and do not initialize Swarm or repair resources. Docker being unavailable
does not block configuration saves or history reads. `/health` remains a
process-liveness endpoint.

A separate `ingress` object reports the gateway, without affecting `ready`. Its
`readiness` fields, like those of `tailscale` and the DNS providers in
`GET /api/v1/system/status`, tell a part that is starting or waits for a person
(`pending`) from one that fails (`degraded` or `blocked`), which `healthy`
doesn't. They take the states of the [installation
checks](cli.md#installation-checks).

- `enabled`: whether `[ingress]` is enabled.
- `healthy`: the gateway applied its configuration, or is stopped, and,
  through a Cloudflare Tunnel, the tunnel is connected. An application's
  broken network clears it.
- `readiness` and `public_readiness`: where the gateway stands, and whether
  public routes reach it.
- `gateway`: only whether the gateway applied its configuration, or is
  stopped, whatever one application's network does.
- `message`: what failed, with the details in the daemon logs.
- `public`: `{"mode": "direct"}`, or `{"mode": "tunnel"}` with the tunnel's
  `id`, `connected` and `message`.
- `private`: the apps node's `enabled`, `healthy`, `readiness`, Tailscale `state`,
  `dns_name`, `addresses` and `message`.
- `routes`: each deployed route of the applications the caller can read, with
  its `environment_id`, `name` when it has one, `hostname`, effective
  `visibility`, destination, the `dns` records its hostname needs, their
  `dns_state`, its `state` (`disabled`, `pending`, `ready` or `failed`) and
  `message`.

The [generated contract](../../openapi-v1.json) describes each field, as
`IngressStatus`.

`EnvironmentDetailView.links` reports the [links](manifest.md#links)
the environment's active target takes part in. `imports` lists each import with
the `environment` it reaches, its `alias`, and its `state`: `connected`,
`unavailable` (no deployed environment of that name exports the service to this
one; whether it exists is not told), or `full` (the exporter already links to 64
older environments). A connected import reports the exporter's current name.
`importers` lists the environments reaching its exported services, only from
applications the caller can read. Daemons older than links omit the field.

## Stopped environments

`POST /api/v1/environments/{id}/stop` stops an environment until it is
started: its services keep their configuration, volumes and secrets but run no
replicas, and the gateway serves none of its routes, withdrawing them before
the request returns; if the gateway can't be reconfigured then, its next pass
retries within ten seconds. Their hostnames stay reserved, and their
certificates and managed DNS records stay in place, so starting serves them
again within ten seconds.
`EnvironmentView.run_state` is `stopped` (`running` otherwise, and from daemons
older than stopping). Runtime health becomes `stopped` once no service this
instance owns for the environment has replicas or live tasks, even if a
migration removed a service. Its sync state is `stopped`. Pushes don't deploy
it, and sync deploys the head it missed once it starts. A stopped environment
that receives telemetry gets none.

Stopping responds 202 with the environment's latest operation. When its
deployment had rolled out and has ended, the operation runs again with its saved
inputs and no replicas, so the services stop within seconds; a deployment still
in progress continues, rolling out with no replicas. A deployment that ended
before rolling out waits for a start if a conflict blocked it. Repair scales
down the active deployment and removes leftover job dependencies if nothing
has rolled out yet. Stopping needs `apps:deploy`, takes an optional
`expected_generation`, and returns 404 before the environment's first
deployment and 409 `application_busy` while it is deleted.

`POST /api/v1/environments/{id}/start` starts it again, and so does every
deployment you request: `deploy`, `reconcile` (which `start` is), a promotion
into it, and a save or edit that deploys it. Starting retries the latest
operation once it has ended or failed, so its services scale back to their
replicas, and the gateway serves the routes again within ten seconds.

## Event history

Routes require the permissions described in [permissions](../accounts/permissions.md):
application history, diagnostics, and analytics are limited to the applications a
caller holds `events:read` on, and daemon history requires `system:read`. See the generated
[OpenAPI document](../../openapi-v1.json) for exact contracts.

| Route | Purpose |
| --- | --- |
| `GET /api/v1/events` | Cursor pagination and filtering |
| `GET /api/v1/events/stream` | Replay and follow committed history through SSE |
| `GET /api/v1/diagnostics/{id}` | Original event and details for an occurrence |
| `GET /api/v1/system/resources` | Cached process, storage and queue measurements |
| `GET /api/v1/analytics/deployments` | Deployment outcomes, retries, durations and failure codes |
| `GET /api/v1/environments/{id}/traffic` | The environment's [traffic](../operations/traffic.md); `logs:read` |
| `GET /api/v1/audit` | The [audit trail](../operations/audit.md): the caller's own requests, or every account's with `audit:read` |
| `GET /api/v1/audit/verify` | Recompute the audit trail's chain and name the first broken record; `audit:read` |
| `GET /api/v1/notifications/destinations` | [Notification destinations](../operations/notifications.md), without URLs; `system:read` or `notifications:manage` |
| `PUT /api/v1/notifications/destinations/{name}` | Create or replace a saved destination. A configured name returns 409 `integration_pinned`. |
| `DELETE /api/v1/notifications/destinations/{name}` | Delete the saved destination. A configured webhook stays active. |
| `POST /api/v1/notifications/destinations/{name}/test` | Send a test notification now |
| `GET /api/v1/notifications/deliveries` | Credential-free delivery history |
| `POST /api/v1/notifications/deliveries/{id}/retry` | Retry a failed delivery under current policy; `system:operate`. 409 `delivery_not_retryable` names why one cannot be |

Event filters: `application_id` (application-wide events and those of all its
environments), `environment_id`, `operation_id`, `attempt`, `action_id`, `kind`,
`error_code`, `errors_only`, `scope`, `since_ms`, `until_ms`, and `descending`.
Pages contain at most 100 records and use opaque `v1:<id>` cursors. Oldest-first
ordering remains the default. Timestamps are Unix milliseconds.

SSE uses the same filters with oldest-first ordering. Set `Last-Event-ID` to the
last received SSE ID to reconnect (it takes precedence over `cursor`). Without a
cursor, replay starts at retained history. When the filter excludes newer
events, the stream sends an ID-only message so `Last-Event-ID` still advances. A stale resume position receives
HTTP 410, or a terminal `history_expired` event if pruning happens during the
stream. A terminal `stream_error` indicates a storage failure. Clients should
refresh their snapshot before reconnecting after an expired history response.
Streams recheck the caller's access while open (see
[when access changes take effect](../accounts/permissions.md#when-access-changes-take-effect)): history it may no longer read
stops arriving, and a caller that lost access entirely receives a terminal
`access_ended` message whose data is the refusal's `ErrorBody`. Streams end
without a message when the daemon shuts down; reconnect with `Last-Event-ID`.

New events arrive as they are recorded, within 100 ms.

## Operation timelines

An operation's timeline lists its steps, each named by its `phase` and
`resource` like the actions in its history, in the order they run: those it
ran and is running, then those left. It needs `apps:read` on the operation's
application, and shows every step, including failures of shared
infrastructure that the event history only shows with `system:read`.

| Field | Meaning |
| --- | --- |
| `operation` | The operation, as of the newest event applied |
| `steps[].state` | `forecast`, `planned`, `running`, `retrying`, `succeeded`, `failed`, or `interrupted` |
| `steps[].started_at_ms`, `finished_at_ms` | When the step started and ended |
| `last_progress_at_ms`, `steps[].last_progress_at_ms` | Latest observation for this attempt or step |
| `steps[].wait_reason` | When known, `image_resolution`, `source`, `build_queue`, `build`, `job`, `service` or `retry` |
| `steps[].deadline_at_ms` | Recorded deadline, shared across sources during preparation |
| `steps[].retry_at_ms` | Earliest retry of a request within the step |
| `retry_at_ms` | Earliest automatic retry after a transient failure, absent once a newer operation replaces this one |
| `steps[].slow` | Whether the step has exceeded the median by at least half the median and at least one second, absent without a start or median |
| `steps[].expected_ms` | The median duration of the same step in the environment's last five successful operations of the same kind |
| `steps[].action_id` | The journaled action: filter events by it for its requests and retries |
| `steps[].attempt` | The operation attempt that started the step |
| `steps[].build_id` | Numeric ID of this step's source build or job run, absent if no association was recorded |
| `steps[].diagnostic` | Why the step failed, or why its latest request did |
| `steps[].tasks` | While a step waits for a service (`wait_for_service`): its Swarm tasks, each with `id`, `slot`, whether it runs the new specification (`current`), and its `spans`, the Docker `state` (and health verdict) it moved through, each from when it was first observed |
| `steps[].monitor_seconds` | How long Swarm watches each new task of that service once it runs |
| `promoted_at_ms` | When the operation's target was promoted |
| `cursor` | The newest event applied |

Times ending in `_at_ms` are Unix milliseconds. The duration `expected_ms`
is a historical median. A build can run longer and still succeed. Only a
recorded deadline gives a timeout, and the outcome tells you whether it
fired. A retry can start later than its backoff allows or be superseded.

Starting or ending an action, sending a request, scheduling a retry,
recording a build ID, changing the wait or observing changed rollout tasks
counts as progress. While the step runs, the daemon also checks the linked
build's latest stored output time and completion time. Buffered or discarded
output can leave the time unchanged. Polling, elapsed time, plans and
forecasts never advance it. Missing fields mean no observation is available.
A new attempt starts with no progress from the previous one.

Read the linked output with `GET /api/v1/builds/{id}/logs` and
`logs:read`. A retained record with `expired: true` has lost its output.
A missing record returns 404, as can a record hidden by application scope.
The timeline follows the current attempt. For earlier attempts, filter
events by `operation_id` and `attempt`. Each linked action has an
`action_progressed` event with `detail.type` set to `build` and the same
`detail.build_id`.

While it waits for a service, an operation records an `action_progressed`
event each time the service's tasks change state, whose `detail` lists them.
A stop-first rollout shows when no task served requests: from the old task's
shutdown to when the new one runs and passes its health check.

Steps left come from the operation's latest recorded plan: a
`plan_recorded` event whose `detail` lists the steps it plans next. It
records one when it starts preparing its sources, one before its jobs, and
one each time its runtime plan changes. Until it has planned that far, the
steps of the environment's previous successful operation stand in, as
`forecast`; an operation that already ended has no forecast.

`GET /api/v1/operations/{id}/timeline/stream` sends the whole timeline in
a `timeline` message when you connect and whenever it changes, at most
every 100 ms. New events advance the `cursor`. Stored build output, a step
becoming slow or a newer operation cancelling a retry can change the
timeline without advancing the `cursor`.

The stream ends with `stream_error` or `access_ended`, or without a message
when the daemon shuts down. Reconnecting sends the whole timeline again.

## URL readiness

`EnvironmentDetailView.urls` lists a `RouteUrl` for every route the current
runtime target of an environment or preview renders: its `name`, `url`
(`https://` and the hostname), `visibility`, destination, `state` and
`pending`. The daemon derives the state from what it already observes and
never probes the URL for a client. A URL is `ready` exactly when nothing in
`pending` holds:

1. `ingress`: the gateway acknowledged this exact route (hostname,
   visibility and destination);
2. `https` (with a `message`): the listener serving the route's visibility is
   on (public or private traffic, as the route's visibility needs) and healthy now
   (the gateway and, in tunnel mode, the tunnel for public routes;
   the apps node for private ones), and the daemon's latest check of this route
   found it `ready`, i.e. DNS answers that listener, which serves the hostname
   with a trusted certificate (a DNS-01 certificate for private routes, or
   Tailscale's for a Tailscale Service's `ts.net` hostname). A check made
   before the route changed does not count;
3. `dns` (with its `state`): the hostname's managed records are not `pending` or
   `dns_conflict` (`manual`, `managed` and `tailscale` records do not keep a
   URL pending);
4. `service` (with the `service`): the route's service is observed
   `converged` with every desired replica healthy. Redirects have no service.

Otherwise the URL is `pending`, with every condition that holds, in that
order. Daemons older than URL readiness omit `urls`; clients must not read
that as "no routes". `piquelctl env url`, `preview url` and `wait --ready routes`, and the
dashboard, read this field.

`GET /api/v1/builds` lists attempts newest first, with optional `application_id`,
`environment_id`,
`cursor`, and `limit` (1–100, default 50). Each executed Git-service preparation
creates an independent record before checkout. Image pulls do not create records.
Outcomes are running, succeeded, failed, or interrupted. Resolved commits and
image IDs are recorded when available; retries create new attempts. A build
that reused an image succeeds with `reused_build`, the ID of the build that
produced it. A build that produced an image has `built_on`: `host`, or
`build_machine` when a [build machine](configuration.md#build-machine) built
it. It also has `provenance`, which says how it built the image:

- `platform` is the platform it built for, such as `linux/amd64`.
- `builder` is the build machine's endpoint. It is absent for builds on the
  host, and for callers without `system:read`.
- `base_images` lists every image the build pulled, each once and pinned to
  the digest it used, such as `alpine:3.20@sha256:<64 hex>`. These are its
  `FROM` and `COPY --from` images and its `# syntax` frontend.

Builds recorded before piqueld kept it have no `provenance`. Job runs
appear in the same history with `job` set, the service whose container they
reuse, the image that ran, and `exit_code` once the container exited. Notes
from piqueld, such as Docker's explanation of a failed task or unavailable
output, are appended to a job's output as stderr lines prefixed `piqueld:`.

`GET /api/v1/builds/{id}/logs` returns the newest output in chronological order,
with `previous_offset` as an exclusive `before` cursor to load older chunks.
Optional `stream=stdout|stderr` filters in the daemon before paging. Each of the
up to 16 chunks includes its byte offset, capture timestamp in milliseconds,
stream, and text. Stream and capture time are required for every chunk. Pages
contain at most 64 KiB of output, decoded as lossy UTF-8; offsets count original
bytes. Truncation and expiration are explicit. Output over
`build_history.log_max_bytes` (4 MiB per attempt by default) keeps its first
half and its end, with a note of the bytes left out between them, and expires
30 days after completion.
Metadata is deleted once deployment history pruning removes its operation and
its output has expired.

See [history and diagnostics](../operations/history.md) for history, daemon
statistics and analytics, [telemetry](../operations/telemetry.md) for telemetry
export, and [notifications](../operations/notifications.md) for destinations
and their deliveries.

Manually set secrets live in one store per application; generated secrets
belong to their environment. Secret endpoints expose metadata only:

- `GET /api/v1/applications/{id}/secrets` lists the store's secrets: names,
  current generations, update times, `deleting` and `unavailable` status, and
  `access`. Access is `{ "environments": "all" | { "only": [environment IDs] },
  "previews": bool }`. `all` covers environments created later; IDs keep a renamed
  environment's access, and deleting an environment removes it from every list.
  Previews may mount the secret only when `previews` is true; `all` never covers
  them, and lists accept only environment IDs.
- `PUT /api/v1/applications/{id}/secrets/{name}` accepts an `application/octet-stream`
  value of 1–512000 bytes (other types return 415 `secret_content_type`).
  `X-Expected-Generation: 0` creates; a current generation replaces. The `environments` query parameter (`all`, or comma-separated
  environment IDs; empty for none) replaces the access list, together with
  `previews` (default `false`). `previews` alone returns 400 `query_invalid`, so
  it never resets the environments. Without them a new secret allows every
  environment and no previews, and an existing one keeps its list.
  `expected_environments` and `expected_previews`, in the same form, give the
  access you read: replacing an existing secret then fails with 409
  `secret_access_conflict` if someone changed its access meanwhile.
  `piquelctl` and the dashboard send them whenever they replace the access. Names the saved
  manifest or an environment's last fetched one declares in `spec.secrets` return
  422 `manifest_validation_failed` with `secret_name_conflict` in `details.errors`. Each store
  (and each environment's generated secrets) supports at most 100 logical secrets,
  1,000 retained values and 100 MiB of ciphertext. Discarded unavailable versions
  do not consume this value quota. Creating a 101st secret or exceeding the
  retained-version or byte quota returns 409 `secret_quota_exceeded`; delete
  unused secrets to free space.
- `PUT /api/v1/applications/{id}/secrets/{name}/access` replaces the access list
  with a JSON `SecretAccessChange` body: the new `environments` and `previews`,
  and optionally `expected`, the access you read. Environments must belong to
  the application (400 otherwise). With `expected`, the change fails with 409
  `secret_access_conflict` if someone changed the access meanwhile; read it again
  and retry. `piquelctl` and the dashboard always send it.
  Narrowing it affects later deployments only. A secret being deleted keeps its
  access (409 `secret_deleting`).
- `GET /api/v1/environments/{id}/secrets` lists an environment's generated secrets
  with the same metadata, without `access`.
  `POST /api/v1/environments/{id}/secrets/{name}/regenerate` with the current
  `X-Expected-Generation` generates a new version from the declaration in the
  manifest the environment deploys (404 when it declares none), to rotate a value or replace one
  discarded by key recovery; running deployments keep their pinned versions.
  `DELETE` at `/api/v1/environments/{id}/secrets/{name}` discards a generated
  value, so a later deployment generates a new one.
- `DELETE` on either secret path requires `X-Expected-Generation` and refuses
  references in saved configuration, the current runnable deployment, or the
  active target of any environment that uses the secret (409 `secret_referenced`).
  The captured deployment manifest protects references even before version pinning.
  Deletion waits for deployments' Docker changes in progress and holds off new
  ones, for every application, until it finishes: up to 30 seconds per
  environment whose Docker secrets it removes. It finishes even if the client
  disconnects. Partial failure or restart leaves
  `deleting: true`; retry DELETE to finish. Replacement and new configuration
  references return 409 `secret_deleting` until cleanup completes. A missing or repeated
  `X-Expected-Generation` returns 400 `secret_generation_required`, and a version
  conflict 409 `secret_generation_conflict` (`details.expected_generation`,
  `details.actual_generation`); missing or invalid key material returns 503 `secret_storage_unavailable`
  with a `details.diagnostic_id` for value-dependent work.

Both lists are unpaginated arrays returned directly in `data`, without `items` or
`next_cursor`.

A service secret mount names a generated secret when `spec.secrets` declares the
name, and a stored secret otherwise; mount names may reference variables and are
resolved after rendering. A deployment checks access when it captures its inputs,
before rollout: an environment that mounts a stored secret its access list excludes
fails with 409 `secret_access_denied` and `details` `{ "environment": name,
"secret": name }`. `POST /api/v1/applications/plan?environment=ID` returns the same error, so
it surfaces before a deploy. A name both declared and stored fails with
422 `manifest_validation_failed` with `secret_name_conflict` in `details.errors`.

Values never appear in responses, manifests or deployment snapshots. Deployments
pin immutable versions during effective-input preparation; retries preserve those
pins. Earlier ciphertext versions remain while a deployment in the
[deployment history](../operations/history.md#how-long-history-is-kept) pins
them, and are then deleted with their Docker secrets. Each environment that mounts a stored version gets its own
Docker secret for it.

Quota enforcement never evicts pinned versions. To retire a secret, save and deploy
configuration without its references, then delete it. An existing database above
the quota remains readable and deployable; new writes require freeing space.

`POST /api/v1/system/secrets/recover-key` needs `system:operate` and a
passkey sign-in within the last 2 minutes. It recovers from a lost master key by
discarding stored and generated values for **all applications and
environments**. A key is lost, and recovered, only when something is
encrypted (the database's key verifier, a stored or generated value, a
notification destination's URL, a stored DNS provider account's credentials,
a saved collector’s headers, the Tailscale Services OAuth secret, the Cloudflare Tunnel's credentials, a push relay
registration's secret, a saved SSH repository's key or the GitHub App's private key) and `secrets.key` is missing, does not hold exactly 32 bytes,
or decrypts none of it. It returns 409 `secret_key_usable` while the key
decrypts the verifier, when there is no verifier but the key decrypts a
stored value or the GitHub App's key, or when nothing is encrypted and the key file
is missing or loads. When nothing is encrypted but the key file does not hold
32 bytes, it moves that file aside and returns 200 with nothing discarded, so
the next value write generates a new key. It returns 503
`secret_storage_unavailable`, discarding nothing, when the key decrypts a
stored value or the GitHub App's key but not a corrupt verifier (restore the
database from backup), or can't be read for another reason, such as an I/O
error or a key file that is not private to the daemon user (fix the host and
retry the request that failed). It returns 503 `storage_unavailable`, or 500
`stored_state_corrupt` for an invalid application or environment ID, discarding
nothing, when a damaged database keeps it from reading the stored secrets, even
if the key is missing (restore the database from backup).
`secret_storage_unavailable` can also come once everything was discarded. It then
means piqueld couldn't move the lost key's file aside, or moved it but couldn't
sync its directory: if `secrets.key` is still there, move it yourself before
storing new values. Discarded versions are marked unavailable; metadata, running Docker services and their secrets are
preserved. Recreate the stored [notification destinations](../operations/notifications.md)
and the SSH repositories and DNS provider accounts that recovery deletes. Entries declared in the
configuration file stay active. Recovery deletes the saved telemetry collector
only if it has encrypted headers. Recovery deletes saved
[GitHub App](../applications/github.md) credentials. Recovery also removes the stored Tailscale Services OAuth client.
Reconnect both as needed. Recovery removes stored Cloudflare Tunnel credentials
and preserves the selected public route mode. It deletes the
[push relay registration](../operations/push-relay.md); piqueld registers anew
while `push.enabled` is on. A tunnel with `source: missing`
accepts `import` or `create` while the gateway remains enabled. Supplying replacement stored values creates new versions, and an
explicit new deployment is required to adopt them; that deployment also generates
new values for discarded generated secrets it mounts. Deployments that need
discarded stored values fail with `secret_unavailable` and the logical names. The response contains
`affected_environments`, `affected_applications`, `affected_secrets`,
`discarded_versions`, `deleted_destinations`, `deleted_dns_providers`, `deleted_ssh_repositories`,
`deleted_telemetry_collectors`, `deleted_push_registrations`, `disconnected_github_app`,
`disconnected_tailnet_services` and `disconnected_tunnel`. No key or
secret value is returned. Repeating the request after a lost response returns
`secret_key_usable`, because no stored value then needs the old key; it never
creates a key.
