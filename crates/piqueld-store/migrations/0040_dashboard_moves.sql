-- The dashboard move no administrator has finished yet by signing in at its
-- destination: at most one row. `addresses` already holds the destination;
-- the previous_* columns hold the choice it replaced, both NULL for
-- localhost, which a rollback restores. `enrollment_id` names the move's
-- enrollment link in `auth_invitations`, which a rollback revokes; the link
-- may be used or expired by then. Existing databases start without one.
CREATE TABLE dashboard_moves (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    destination TEXT NOT NULL,
    previous_dashboard_hostname TEXT,
    previous_public_url TEXT,
    enrollment_id TEXT NOT NULL,
    started_at_ms INTEGER NOT NULL,
    CHECK (previous_dashboard_hostname IS NULL OR previous_public_url IS NULL)
) STRICT;
