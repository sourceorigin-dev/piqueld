-- Keep the selected transport after lost-key recovery. Missing credentials
-- must not turn a tunnel into a listener on the host's public ports.
CREATE TABLE cloudflare_tunnel (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    tunnel_id TEXT NOT NULL,
    owner_json TEXT,
    selected INTEGER NOT NULL CHECK (selected IN (0, 1)),
    nonce BLOB,
    ciphertext BLOB,
    CHECK ((nonce IS NULL) = (ciphertext IS NULL))
) STRICT;
