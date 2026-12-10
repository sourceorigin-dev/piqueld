-- DNS provider accounts set through the API, by name. When the
-- configuration file has `[[dns.providers]]`, the daemon uses those instead
-- and leaves these unused. An account's credentials are one JSON object,
-- encrypted with the master key; lost-key recovery deletes the accounts.
-- An OVH account's API region isn't secret, so it is stored in plain text.
-- Existing databases start with none.
CREATE TABLE dns_providers (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('cloudflare', 'ovh')),
    ovh_endpoint TEXT CHECK (ovh_endpoint IN ('ovh-eu', 'ovh-ca', 'ovh-us')),
    manage_records INTEGER NOT NULL CHECK (manage_records IN (0, 1)),
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    CHECK ((kind = 'ovh') = (ovh_endpoint IS NOT NULL))
) STRICT;
