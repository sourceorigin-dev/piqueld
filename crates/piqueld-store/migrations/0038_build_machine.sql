-- The build machine connected through the API: one row while it is
-- connected, holding its BuildKit daemon and the image repository it pushes
-- to, which the daemon checked as a pair. When the configuration file sets
-- `[build] builder` and `repository`, the daemon uses those instead and
-- leaves this unused. Existing databases start without one.
CREATE TABLE build_machine (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    builder TEXT NOT NULL,
    repository TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
) STRICT;
