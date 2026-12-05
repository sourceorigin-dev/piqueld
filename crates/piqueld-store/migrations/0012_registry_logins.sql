-- Logins to container registries set through the API, by registry host, such as
-- `ghcr.io` or `docker.io`, which every application image pull from that host
-- sends. The password is encrypted with the secret master key, as stored
-- secrets are; the username is not secret. Logins the configuration file sets
-- aren't stored here, and win over a row with the same host. The audit trail
-- records who set or deleted each one, never the password.
CREATE TABLE registry_logins (
    host TEXT PRIMARY KEY,
    username TEXT NOT NULL CHECK (length(username) > 0),
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
) STRICT;
