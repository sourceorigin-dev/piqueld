-- Hosts Git reaches repositories on over SSH, saved through the API: the host
-- keys trusted there, one per line, and the key piqueld signs in with, its
-- private half encrypted under the secret master key. A host the
-- configuration file sets takes the place of the one saved here.
CREATE TABLE ssh_hosts (
    host TEXT PRIMARY KEY,
    host_keys TEXT NOT NULL,
    public_key TEXT NOT NULL,
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
) STRICT;
