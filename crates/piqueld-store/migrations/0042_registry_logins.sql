-- Logins to container registries saved through the API, one per registry
-- host, such as `ghcr.io` or `docker.io`, which application image pulls from
-- that host send. The password is encrypted with the master key; lost-key
-- recovery deletes the logins. The username isn't secret. When the
-- configuration file's `[[registries]]` sets a host, the daemon uses that
-- login instead and leaves the row unused. Existing databases start with none.
CREATE TABLE registry_logins (
    id TEXT PRIMARY KEY,
    host TEXT NOT NULL UNIQUE,
    username TEXT NOT NULL,
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
) STRICT;
