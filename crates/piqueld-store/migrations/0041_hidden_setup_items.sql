-- The setup checklist items each account hides from its own checklist: a
-- preference of the account, never a setting of the installation. The host
-- operator has no account and so no rows. Existing accounts start with none;
-- the dashboard adds those a browser kept for an account before.
CREATE TABLE auth_hidden_setup_items (
    user_id TEXT NOT NULL REFERENCES auth_users(id) ON DELETE CASCADE,
    item TEXT NOT NULL,
    PRIMARY KEY (user_id, item)
) STRICT, WITHOUT ROWID;

-- 1 once the account showed every item again. The items a browser kept from
-- before are then out of date, so they are no longer added, however late a
-- browser sends them.
ALTER TABLE auth_users ADD COLUMN setup_items_shown INTEGER NOT NULL DEFAULT 0
    CHECK (setup_items_shown IN (0, 1));
