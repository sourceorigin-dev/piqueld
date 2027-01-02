CREATE UNIQUE INDEX push_installation_id ON push_installation(installation_id);

-- The sessions whose phone gets alerts: the relay's subscription for each,
-- the random key its alerts name the session by, when they were allowed, and
-- the last incident handled. Ending the session or the installation's registration ends them.
CREATE TABLE phone_alerts (
    credential_id TEXT PRIMARY KEY REFERENCES auth_credentials(id) ON DELETE CASCADE,
    installation_id TEXT NOT NULL REFERENCES push_installation(installation_id) ON DELETE CASCADE,
    subscription_id TEXT NOT NULL UNIQUE,
    profile TEXT NOT NULL UNIQUE,
    allowed_at_ms INTEGER NOT NULL,
    after_incident INTEGER NOT NULL
) STRICT;
