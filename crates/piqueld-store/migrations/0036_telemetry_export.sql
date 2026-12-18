-- The telemetry collector saved through the API: at most one row, with the
-- headers sent to it encrypted under the secret master key, or none. When the
-- configuration file sets `[telemetry] endpoint`, the daemon exports there
-- instead and leaves this unused.
CREATE TABLE telemetry_export (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    endpoint TEXT NOT NULL,
    nonce BLOB,
    ciphertext BLOB,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    CHECK ((nonce IS NULL) = (ciphertext IS NULL))
) STRICT;
