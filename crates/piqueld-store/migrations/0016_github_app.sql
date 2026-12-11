-- The GitHub App the daemon reads repositories and receives pushes through,
-- created with GitHub's app manifest flow: at most one. Its private key, and
-- its webhook secret when GitHub reports pushes to it, are encrypted with the
-- secret master key. Lost-key recovery deletes the row.
CREATE TABLE github_app (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    app_id INTEGER NOT NULL,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    owner TEXT NOT NULL,
    organization INTEGER NOT NULL CHECK (organization IN (0, 1)),
    key_nonce BLOB NOT NULL,
    key_ciphertext BLOB NOT NULL,
    webhook_nonce BLOB,
    webhook_ciphertext BLOB,
    connected_at_ms INTEGER NOT NULL,
    CHECK ((webhook_nonce IS NULL) = (webhook_ciphertext IS NULL))
) STRICT;
