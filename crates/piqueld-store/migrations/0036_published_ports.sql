-- Host TCP ports granted to environments. Each port belongs to at most one
-- environment, so two environments never publish the same port.
CREATE TABLE published_ports (
    port INTEGER PRIMARY KEY CHECK (port BETWEEN 1 AND 65535),
    environment_id TEXT NOT NULL REFERENCES environments(id) ON DELETE CASCADE
) STRICT;
CREATE INDEX published_ports_environment ON published_ports(environment_id);
