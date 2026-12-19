-- The installation's registration with the push relay while the daemon
-- setting `push.enabled` is on: the relay's URL, the opaque ID it assigned,
-- and its secret, encrypted with the secret master key.
CREATE TABLE push_installation (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    relay_url TEXT NOT NULL,
    installation_id TEXT NOT NULL,
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    enrolled_at_ms INTEGER NOT NULL,
    rotated_at_ms INTEGER NOT NULL
) STRICT;

-- Registrations retired by turning `push.enabled` off or naming another
-- relay, kept only until their relay removes them.
CREATE TABLE push_retired_installations (
    installation_id TEXT PRIMARY KEY,
    relay_url TEXT NOT NULL,
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    retired_at_ms INTEGER NOT NULL
) STRICT;
