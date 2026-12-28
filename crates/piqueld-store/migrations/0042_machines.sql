-- Machines set through the API: the other machines that join the host's
-- Swarm, each reached through its Docker Engine at `docker`, and the host's
-- own settings once changed. A machine the configuration file declares
-- under `[machines]` ignores its row here. With the previews role
-- (`previews` = 1), previews may reserve up to its capacity, each limit
-- NULL for unlimited. Placement prefers the active machine with the highest
-- `priority`; `alert` records `machine_unavailable` when it stays
-- unreachable. Without a row, the host runs previews without limits of its
-- own, at the lowest priority, and never alerts.
CREATE TABLE machines (
    name TEXT PRIMARY KEY,
    docker TEXT CHECK ((name = 'host') = (docker IS NULL)),
    previews INTEGER NOT NULL CHECK (previews IN (0, 1)),
    preview_cpu_millis INTEGER CHECK (preview_cpu_millis IS NULL OR (previews = 1 AND preview_cpu_millis >= 0)),
    preview_memory_bytes INTEGER CHECK (preview_memory_bytes IS NULL OR (previews = 1 AND preview_memory_bytes >= 0)),
    preview_count INTEGER CHECK (preview_count IS NULL OR (previews = 1 AND preview_count >= 0)),
    priority INTEGER NOT NULL CHECK (priority BETWEEN 0 AND 65535),
    state TEXT NOT NULL CHECK (state IN ('active', 'draining', 'disabled')),
    alert INTEGER NOT NULL CHECK (alert IN (0, 1))
) STRICT, WITHOUT ROWID;
