-- The addresses piqueld serves itself at, stored when chosen during
-- onboarding, `piquelctl setup` or in Settings: the dashboard's origin
-- (`auth.public_url`) and the public MCP hostname (`ingress.mcp_hostname`).
-- NULL means the default. A value the configuration file sets wins over the
-- stored one, which stays unused.
CREATE TABLE addresses (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    public_url TEXT,
    mcp_hostname TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
) STRICT;
