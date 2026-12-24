-- The setup checklist items each account hides from its own checklist: a
-- preference of the account, never a setting of the installation. The host
-- operator has no account and so no rows. Existing accounts start with none;
-- the dashboard adds those a browser kept for an account before.
CREATE TABLE auth_hidden_setup_items (
    user_id TEXT NOT NULL REFERENCES auth_users(id) ON DELETE CASCADE,
    item TEXT NOT NULL,
    PRIMARY KEY (user_id, item)
) STRICT, WITHOUT ROWID;
