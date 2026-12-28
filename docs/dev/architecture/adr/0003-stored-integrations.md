# ADR 0003: Integrations are stored, and the configuration file pins them

Status: accepted, 2026-12-10. The shared rules (point 5) were adopted
2026-12-13. Amended 2026-12-18 for DNS providers (PQD-308), and 2026-12-24
for named file providers and the tunnel beneath a pin (PQD-261), and
2026-12-25 for registry logins (PQD-208). The build
machine moved onto the shared rules 2026-12-21: it holds no credentials, so
it uses the precedence, pinning, removal, auditing and applying rules, and
checks a new pair by connecting to its BuildKit daemon and registry before
storing it.

DNS providers are an exception to the section-wide pin below. Each
`[[dns.providers]]` entry is read-only and may have a `name`. A named entry
pins the account of that name, as notification destinations do: the stored
account is kept, unused, and can only be deleted, until the file stops
naming it. An unnamed entry pins nothing and can't be selected by name.
Names are unique within the file. At startup and after each change, ingress
uses the file's entries, then the stored accounts they don't pin. Zone
selection and conflict detection run across this effective list, and
changes to a pinned account skip the dashboard zone check, since it serves
no zone.

Requests that name a DNS provider, such as listing Cloudflare accounts and
creating or deleting a tunnel, resolve it in the same effective list. File
credentials are used in place: they are never copied into the database.

The Cloudflare Tunnel keeps one exception to its own pin: the stored
connector beneath it can be forgotten. That removes only the stored
credentials, so the pinned connector keeps running and Cloudflare is
unchanged. Deleting the tunnel at Cloudflare is refused until the pin is
removed.

If the credential read fails after a write, `Integration::try_apply` leaves
ingress unchanged and the DNS endpoint reports that the change was saved
but could not be applied.

## Context

The daemon has two kinds of configuration:

- **The configuration file**, `/etc/piqueld/config.toml`, read once at
  startup. Secrets come from `_file` settings, usually systemd credentials.
- **Daemon settings**, declared with `settings!` in
  `crates/piqueld-core/src/settings`, stored in the database and changed
  while the daemon runs. The file's `[settings]` table pins them.

Everything piqueld connects to is in the file: DNS providers, its tailnet
node, the gateway and its ACME account, the apps node, the Cloudflare Tunnel,
the webhook hostname, the build machine and telemetry. Setting one up means
writing a credential file, passing it to the service with `systemctl edit`,
editing the TOML and restarting. Only someone on the host can do that, so an
installation can't be set up from the dashboard.

## Decision

1. **The file keeps the bootstrap settings:** what the daemon needs before
   anyone can reach the dashboard, or what defines the host's boundary.
   These are `[server]` (`data_dir`, `runtime_dir`, `listen_mode`, `port`,
   `allowed_hosts`), `[docker]` and `[updates] feed_url`.

2. **Integrations are stored in the database.** An integration is something
   piqueld connects to, such as a DNS provider account. Each has its own
   tables and endpoints, because it is structured and holds secrets, which
   `settings!` doesn't fit. Its credentials are encrypted with the secret
   master key, under their own `SecretOwner` context, like notification
   destinations. No endpoint returns them. Changing an integration needs
   `settings:manage`, is audited, and records a security event.

3. **A section in the file pins its integration.** When the file has the
   integration's section, such as `[[dns.providers]]`, the daemon uses the
   section and ignores what is stored. Creating or changing one through the
   API fails with 409 `integration_pinned`, while deleting one still works,
   to remove credentials stored before. The dashboard shows the integration
   as set in the configuration file, read-only. The whole section pins, not single
   fields. Declarative installs, such as NixOS with agenix, keep working
   unchanged.

4. **Changes apply live.** At startup, the daemon uses the file's section,
   else the stored integration. The API service changes the store, then
   hands the resolved integration to the running subsystem before the
   request answers, in a task a dropped request doesn't stop. The subsystem holds its configuration behind a snapshot it can
   replace, so work already running finishes with the snapshot it started
   with. Nothing watches the database, and nothing restarts.

5. **Integrations share one set of rules**, which two small pieces of
   code hold. An integration that uses them keeps its own request and
   response types, tables, checks and running subsystem: there is no
   generic integration table, form or plugin.
   - **Precedence:** the file's section, else what is stored, else none.
     The API reports which one is in use: a [`SettingSource`] for a single
     integration, or `pinned` beside the stored accounts of a list such as
     DNS providers. Health comes from the running subsystem, never from
     the store.
   - **Validation:** credentials are trimmed, and an empty one is refused.
     New credentials are checked with the provider before they are
     stored.
   - **Pinning:** the service's `Integration` holds the file's pin.
     `require_unpinned` refuses every change but removal while it is set.
   - **Write-only credentials:** the store's `Replacement` decides each
     change: creating a row needs credentials, and a change without them
     keeps the stored ones. `Sealed` names the row's `SecretOwner` and
     field, and encrypts, decrypts and checks the master key with them.
   - **Removal:** deleting stored credentials works while the file pins
     the integration, so none are left behind unused.
   - **Auditing:** `Store::begin_integration_change` checks
     `settings:manage` in the change's transaction, and its `commit`
     records the security event and the audit entry, never a credential.
   - **Applying:** `Integration::apply` reads the stored integration and
     hands it to the subsystem under one lock, so concurrent changes apply
     in the order they were stored. A failed read, such as after
     the master key is lost, is logged and the subsystem keeps what it
     uses.

DNS providers move first (PQD-262), as a list of accounts, and are the
first to use the shared rules. The Tailscale Services API credentials
follow, as a single integration. The tailnet node, the gateway, the tunnel,
the apps node, the webhook hostname, the build machine and telemetry follow
the same pattern, and adopt the shared rules as they move onto them. Until
then, an integration may differ. The apps node's name holds no secret and is
one value, so it is a daemon setting, `ingress.apps_hostname`, which
`[ingress.private] hostname` pins.

Notification destinations were stored from the start, and the file pins
them one at a time: each `[[notifications.destinations]]` pins the
destination of its name. The queue uses a global event cursor and a fingerprint
on each file delivery to resume pending work without sending them to a
replacement webhook. The file supplies the settings and URL at
startup. A stored destination with the same name resumes on unpin.

Registry logins are a list keyed by registry host, pinned one host at a
time, as notification destinations and named DNS providers are: each
`[[registries]]` entry pins the login of its `host`. A stored login for a
pinned host is kept, unused, and can only be deleted; logins for other hosts
can still be stored. The per-host pin fits because a login applies to one
registry and the two sources never compete for the same pull. A new or
changed login is checked with the Docker Engine's `/auth` before it is
stored. The running subsystem is the Docker boundary: `RegistryLogins`, a
snapshot shared by the API service and the Docker adapter, which
`Integration::apply` replaces with the file's logins, then the stored ones
the file doesn't pin. An image pull and a Swarm service create or update
read the login of their image's registry host as they start. Builds never
read it.

Git SSH trust is shared by host and port. Each repository has a separate
deploy key sealed with its repository identifier. Configuration can pin
server trust and individual repositories. Recovery deletes saved deploy
keys and shared trust while leaving configuration intact.

The GitHub App's `[github.app]` pins the app as one integration. The
running daemon reads the file's app in place of the stored one, which stays
until it is disconnected, so the app's installations on GitHub carry over.

Telemetry export moves as a single integration: `[telemetry] endpoint` pins
the collector, and its headers are encrypted like other credentials. A new
collector must accept a test log record before it is saved. The
`telemetry.containers` setting remains independent.

## Consequences

- The database and the master key together reveal integration credentials,
  as they already reveal application secrets. A backup holds them too.
- `piqueld check-config` checks only the file. A stored integration is
  checked when it is saved, and its status reports failures afterwards.
- The configuration reference describes each integration section as an
  optional pin.
- Restoring a database backup restarts the daemon, which then resolves the
  restored integrations as at any startup.

## Alternatives considered

- **Restart to apply.** The daemon could save the change and restart itself.
  This needs the unit to restart on success, not only on failure, and every
  change would interrupt deployments and browser sessions.
- **The daemon writes the configuration file.** The daemon can't write
  `/etc/piqueld`, and on NixOS the file is generated and read-only.
- **A `settings!` entry per field.** Settings are single numbers, flags or
  choices, and none of them is secret. An integration is structured and holds
  credentials.
- **Watching the database.** One writer, the API service, already knows
  when an integration changes. A watcher would add a second path for the
  same change.

[`SettingSource`]: https://github.com/sourceorigin-dev/piqueld/blob/main/crates/piqueld-core/src/api/system.rs
