# ADR 0003: Integrations are stored, and the configuration file pins them

Status: accepted, 2026-12-10.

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

DNS providers move first (PQD-262). The tailnet node, the gateway, the
tunnel, the apps node, the webhook hostname, the build machine and telemetry
follow the same pattern.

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
  choices, and none of them is secret. An integration is a list of accounts
  with credentials.
- **Watching the database.** One writer, the API service, already knows
  when an integration changes. A watcher would add a second path for the
  same change.
