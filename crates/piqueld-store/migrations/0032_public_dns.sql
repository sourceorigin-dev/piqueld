-- This server's public addresses (`ingress.public_addresses`), saved in
-- Settings or with `piquelctl dns addresses set`, as a JSON array of IP
-- addresses. No row leaves them unset; `[]` saves none. A value the
-- configuration file sets wins over the stored one, which stays unused.
CREATE TABLE public_dns (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    public_addresses TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL
) STRICT;
