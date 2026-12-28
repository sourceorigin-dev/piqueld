# Persistence

When a change has to survive a restart, decide what must commit together
and what the controller can reconstruct by observing Docker. Start in
`crates/piqueld-store`. [ADR 0001](adr/0001-sqlx-sqlite.md) explains
the SQLite boundary.

## Follow a deployment across a restart

1. Trace the acceptance transaction. The snapshot and request receipt
   commit together. A client that lost the response can retry with the
   same key while the receipt exists.
2. Find the prepared target. Its absence can mean preparation never
   finished. A retry uses the accepted snapshot even if someone has
   edited the application since.
3. Check whether promotion committed. This determines which target the
   [controller](docker-reconciliation.md#configuration-and-targets)
   maintains. It observes Docker again to decide what work remains.

A read that decides a write belongs inside the write transaction.
Use `Store::begin_immediate` before reading. It serializes writers before
they take pooled connections, so waiting writers can't exhaust the pool.
For settings, `commit_holding` keeps the lock through notification so
observers see updates in commit order.

## Retention and deletion

A deployment can still supply an active target or a rollback candidate.
Check the [retention rules](../../user/operations/history.md#how-long-history-is-kept)
before deleting history. Deleting an environment drops the binding to
a regular volume, leaving its data available for reattachment. A
preview's own volumes are removed with it.

## Daemon settings

1. Declare the setting and its user-facing description in `settings!` in
   `crates/piqueld-core/src/settings`. Read it through `Store::settings`
   where the policy takes effect. Timers need `Store::settings_changes()`
   too, so shortening an interval wakes a sleeping loop.
2. Decide when a running operation picks up the change. Check an existing
   operation as well as a fresh one.
3. Run `just generate` from the checkout root and review the
   [generated reference](../../user/reference/daemon-settings.md).
   Test setting and resetting the value, then pin it in the file and
   check that an API write is refused.

For settings that need credentials, see
[ADR 0003](adr/0003-stored-integrations.md).

## Migrations

Each migration commits the schema, `PRAGMA user_version` and instance
metadata together. If a later migration fails, reopening the database
must resume from the last committed version with the same instance ID.

### Adding a migration

1. Add the next numbered SQL file in `crates/piqueld-store/migrations`.
   Explain what happens to existing rows. Never renumber or edit released
   statements. An upgraded installation won't run them again.
2. Check existing values against the types of any new or rebuilt
   `STRICT` table. Foreign keys are enforced. The store owns the
   transaction. Don't begin or commit one in the SQL. Changing
   `PRAGMA foreign_keys` inside it has no effect.
3. Run `just test --package piqueld-store` from the checkout root.
   The build checks queries against the migrated schema. Exercise an
   upgrade with old data too, including a failure and reopen.

The schema version also covers JSON in existing columns. If an old
daemon can't decode a new event detail, even a comment-only migration
like `0030_build_events.sql` lets rollback select a backup from before
the incompatible writes.
