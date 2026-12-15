-- The ACME account settings (`ingress.acme`) saved in Settings or with
-- `piquelctl dns acme set`: the certificate authority's directory URL and the
-- account's contact email, each NULL for its default. No row leaves both
-- unset. A field the configuration file sets wins over the stored one.
CREATE TABLE acme_account (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    directory TEXT,
    email TEXT,
    updated_at_ms INTEGER NOT NULL
) STRICT;
