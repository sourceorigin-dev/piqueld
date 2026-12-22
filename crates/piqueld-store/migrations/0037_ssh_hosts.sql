-- NULL trust is supplied only by configuration.
CREATE TABLE ssh_hosts (host TEXT PRIMARY KEY, host_keys TEXT) STRICT;

CREATE TABLE ssh_repositories (
    id TEXT PRIMARY KEY,
    repository TEXT NOT NULL,
    host TEXT NOT NULL REFERENCES ssh_hosts(host),
    public_key TEXT NOT NULL,
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
) STRICT;
