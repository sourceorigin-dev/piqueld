-- Machines: the host, always present, and the other machines that join its
-- Swarm, managed through the API. A machine other than the host is reached
-- through its Docker Engine at `docker`. With the previews role
-- (`previews` = 1), previews may reserve up to its capacity, each limit
-- NULL for unlimited. Placement prefers the active machine with the highest
-- `priority`; `alert` records `machine_unavailable` when it stays
-- unreachable.
CREATE TABLE machines (
    name TEXT PRIMARY KEY,
    docker TEXT CHECK ((name = 'host') = (docker IS NULL)),
    previews INTEGER NOT NULL CHECK (previews IN (0, 1)),
    preview_cpu_millis INTEGER CHECK (preview_cpu_millis IS NULL OR (previews = 1 AND preview_cpu_millis >= 0)),
    preview_memory_bytes INTEGER CHECK (preview_memory_bytes IS NULL OR (previews = 1 AND preview_memory_bytes >= 0)),
    preview_count INTEGER CHECK (preview_count IS NULL OR (previews = 1 AND preview_count >= 0)),
    priority INTEGER NOT NULL CHECK (priority BETWEEN 0 AND 65535),
    state TEXT NOT NULL CHECK (state IN ('active', 'draining', 'disabled')),
    alert INTEGER NOT NULL CHECK (alert IN (0, 1)),
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
) STRICT;

-- The host runs previews, as every installation did before machines, at
-- the lowest priority and without limits of its own: the `previews` daemon
-- settings still bound them. The daemon runs on it, so it never alerts.
INSERT INTO machines(name, docker, previews, priority, state, alert, created_at_ms, updated_at_ms)
VALUES ('host', NULL, 1, 0, 'active', 0, CAST(unixepoch('subsec') * 1000 AS INTEGER), CAST(unixepoch('subsec') * 1000 AS INTEGER));
