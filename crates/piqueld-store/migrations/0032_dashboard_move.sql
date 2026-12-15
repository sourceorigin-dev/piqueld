-- A move of the dashboard to another address after accounts exist, made in
-- Settings or with `piquelctl addresses move-dashboard`. At most one is
-- live. Until it is confirmed from the new address, piqueld moves back on
-- its own at `confirm_by`; once confirmed, the prior address can still be
-- restored until `rollback_until`, and its hostname stays reserved.
CREATE TABLE dashboard_move (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    -- The stored dashboard address before the move, as `addresses` held
    -- it: both NULL means localhost.
    prior_public_url TEXT,
    prior_dashboard_hostname TEXT,
    -- The origin the dashboard was served at before the move.
    prior_origin TEXT NOT NULL,
    -- The origin moved to.
    origin TEXT NOT NULL,
    -- The account that started the move, and the enrollment link it got to
    -- add a passkey at the new address.
    initiator_id TEXT REFERENCES auth_users(id) ON DELETE SET NULL,
    enrollment_id TEXT REFERENCES auth_invitations(id) ON DELETE SET NULL,
    staged_at INTEGER NOT NULL,
    confirm_by INTEGER NOT NULL,
    confirmed_at INTEGER,
    confirmed_by TEXT REFERENCES auth_users(id) ON DELETE SET NULL,
    rollback_until INTEGER NOT NULL
) STRICT;
