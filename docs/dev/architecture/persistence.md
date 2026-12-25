# Persistence

SQLx's SQLite driver owns persistence (see [ADR 0001](adr/0001-sqlx-sqlite.md)).
The database at `<server.data_dir>/piqueld.db` contains application manifests,
environments with their resolved targets and status, deployments, releases,
operation and build history, accounts and their grants, encrypted secrets, the
keys of backup repositories, the audit trail, and the control-plane instance
identity. Backup repositories themselves live outside it: the daemon's
`backup` module creates and checks them in restic's format through
`rustic_core`, on a blocking thread. The workspace builds only
`rustic_backend`'s local backend, without its REST and OpenDAL backends and
their dependencies, and optimizes `scrypt` and `salsa20` in development
builds, as opening a repository derives its key with scrypt, which takes
seconds unoptimized. The store, the
`piqueld-store` crate, reads and writes these records; it does not resolve
images or plan runtime changes. The
daemon prepares its private data directory before opening SQLite, and the store
checks the database file path.

The store switches the database to WAL mode on a connection of its own before
it opens its connection pool. The mode persists in the file, so pooled
connections don't set it. Switching a new database syncs the disk several
times, so the store waits up to 60 s for it, longer than the pool's 5 s wait
for a connection. A disk slower than that fails the daemon's start.

Accepted manifests may have no resolved target yet; operation preparation
publishes the target after planning checks. Operation promotion is durable, so
restart recovery knows whether to maintain the old target during preparation or
continue the new rollout. All runtime SQLite writers, including build output,
commit metadata, completion, and recovery, share an asynchronous queue.
Read-then-write transactions acquire SQLite's write lock before reading,
preventing stale WAL snapshots during concurrent builds. Request receipts are
committed with acceptance and expire after 24 hours, independently of operation
and event retention.

Saving configuration does not create or supersede an operation. Deployment
preparation reads only its snapshot, including after restart.
The deployment input records whether sync selected the commit. Retrying
changes the operation's actor but keeps that choice, even after event
history expires. Prepared image
resolutions remain attached to that operation during retries. A new deployment
resolves image tags again. Empty applications are valid and deploy without
services or networks.

Deployment history prunes a finished deployment, with its snapshot, execution
records and attempt outcomes, once it is both older than
`retention.deployment_days` and beyond its environment's newest
`retention.deployments_per_environment` (`Store::prune_deployment_history`).
Pruning always keeps the deployments still needed, such as the environment's
current one; see
[how long history is kept](../../user/operations/history.md#how-long-history-is-kept).
Environment deletion removes the environment's database records,
environment-owned history and request receipts after runtime verification.
Its volumes stay in the `volumes` table, detached: `volume_bindings`, which
maps each manifest volume name of an environment to a volume, goes with the
environment, and the volume records where it was bound. A preview's own
volumes go with it. The application is removed with its last environment
when its deletion was requested. Daemon-scoped failures retain optional
environment context after deletion. Application events use
`retention.event_days`; shared daemon events use `retention.daemon_event_days`
(both default to 90 days; zero disables pruning). Other finished operations use
`retention.finished_operation_days`.

## Daemon settings

Daemon settings are the installation's policy, which change while the daemon
runs: retention, preview limits, reconciliation timing and the like. The
configuration file keeps what the daemon needs before its database opens and
facts about its host, such as listeners, credentials, ingress and the disk
Git checkouts may take. Integrations, such as DNS providers and the build
machine, are stored and the file pins them ([ADR
0003](adr/0003-stored-integrations.md)). Its `[settings]` table can
also pin daemon settings.

`piqueld_core::settings` declares every daemon setting once, in its
`settings!` macro, with its section, label, type, default, range, what it
needs of the installation (a `Requirement`, such as a build machine, which
the daemon updates as one is connected or disconnected) and doc
comment. A type implementing `SettingType` says which values it takes: whole
numbers, switches, choices or a DNS label. `interrupts` says what a change
interrupts, which the dashboard and `piquelctl` confirm first. The macro generates:

- the section types the daemon reads, such as `RetentionConfig`, gathered in
  `Settings`, whose schema the
  [daemon settings reference](../../user/reference/daemon-settings.md) is
  generated from;
- `SETTINGS`, one `SettingSpec` per setting, through which the API checks,
  applies and reports a value by key.

`SettingLayers` resolves the effective settings: the value the configuration
file sets (`ConfiguredSettings`), else the value set through the API, else the
default. Loading the file checks each of its values as the API checks a change,
and the API refuses to change or reset a configured one
(`SettingError::Configured`). A value stored under a configured key stays
stored, shadowed, and applies again once the file drops the key. The store keeps
the values set through the API in `daemon_settings`, one JSON value per key, and
the layers and effective settings in a watch channel. `Store::set_setting`
checks `settings:manage`, the requirement and the range, writes or deletes the
row and its audit record in one transaction, then updates the channel while it
still holds the writer, so changes apply in the order they commit. A stored
value this version doesn't take is ignored.

At startup, the daemon records the configured settings and the requirements the
installation meets (`Store::configure_settings`); the API refuses to change a
setting whose requirement it lacks.

Readers call `Store::settings` where they apply a setting, rather than once at
startup, so a change applies without a restart. Work scheduled by a setting,
such as the reconciliation scan and image cleanup, recomputes its next run
from the current value, and so does the ingress gateway's pass, which
applies `ingress.traffic`. A build takes `build.unavailable` as it is
requested (`ImageBuild::unavailable`), and keeps the output cap it started
with. Tests
that need sub-second timeouts fix them on the controller instead.

To add a setting, declare it in `settings!`, read it from `Store::settings`
where it applies, and run `just generate`.

## Migrations

Startup reads `PRAGMA user_version`, rejects an unsupported newer schema, and
applies missing embedded migrations transactionally. Each migration commits its
schema changes, `user_version`, and matching instance metadata together. A
restart or later migration failure can resume from any committed version
without changing the instance identity.

[`crates/piqueld-store/migrations/`](https://github.com/sourceorigin-dev/piqueld/tree/main/crates/piqueld-store/migrations)
holds the migrations. `0001_schema.sql` creates the whole schema, grouped by
area, with comments explaining each table; each later file explains in its
comments what it changes and what it does to existing data. The migration
tests cover reopening every committed version after a later migration fails.

### Adding a migration

Add `crates/piqueld-store/migrations/NNNN_<name>.sql` with the next number,
starting with a comment that says what it changes and what happens to existing
data. The store's build script embeds every file in name order and fails unless
the numbers are contiguous from `0001`; migration `N` upgrades schema `N - 1` to
`N`, and the number of embedded migrations is the schema version. Every table a
migration from `0009` on creates must be `STRICT`, including an older table it
rebuilds, so check that the rows it copies have their columns' declared types
first: a `STRICT` table refuses the rest. It also applies them all to a
disposable database and points `DATABASE_URL` at it, so `sqlx::query!` macros
are checked against the new schema at compile time. A migration runs as raw SQL
inside the transaction that records its version, with foreign keys enforced, so
it must not start or commit a transaction itself, and `PRAGMA foreign_keys` has
no effect there. Never edit or renumber a released migration's statements:
databases that already applied it would not run it again. Work a migration can't
do in SQL belongs in Rust, in `Store::open` after the migrations.

The schema version also covers JSON stored in the database. If an older
daemon cannot decode a new event detail, add a migration even when the
tables stay the same. A comment-only migration like `0030_build_events.sql`
lets rollback select a backup from before the new events were written.
