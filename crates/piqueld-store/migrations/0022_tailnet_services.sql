-- Tailscale Services piqueld created through the Tailscale API, keyed by their
-- route hostname (`<service>.<tailnet>.ts.net`), recorded before creation and
-- deleted once removed from Tailscale, so piqueld only deletes Services it
-- owns and never removes ones defined by hand.
CREATE TABLE tailnet_services (
    hostname TEXT PRIMARY KEY
) STRICT;

-- Tailscale Services OAuth client configured through the API: at most one row,
-- with the client secret encrypted under the secret master key. When the
-- configuration file sets `[ingress.private.services]`, the daemon uses that
-- instead and leaves this unused.
CREATE TABLE tailnet_services_api (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    oauth_client_id TEXT NOT NULL,
    tag TEXT,
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
) STRICT;
