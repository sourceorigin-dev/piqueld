-- piqueld's tailnet node, connected through the API: one row while it is
-- connected, holding the name it joins the tailnet as. When the
-- configuration file sets `[tailscale]`, the daemon uses that instead and
-- leaves this unused. The node's login lives in its Tailscale state in the
-- data directory, not here. Existing databases start disconnected.
CREATE TABLE tailnet_node (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    hostname TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
) STRICT;
