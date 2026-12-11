-- Credentials gain the `agent` kind: tokens AI agents act with. SQLite can't
-- change a CHECK constraint in place, so `auth_credentials` is rebuilt,
-- now STRICT, keeping every row. Dropping the old table deletes the grants
-- and addresses that reference it, so they are copied aside and restored.

CREATE TABLE auth_credentials_new (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES auth_users(id) ON DELETE CASCADE,
    secret_hash TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('browser','cli','token','agent')),
    name TEXT NOT NULL,
    scoped INTEGER NOT NULL DEFAULT 0 CHECK (scoped IN (0, 1)),
    -- The tailnet user or tag an API token or agent is bound to, e.g. `tag:ci`.
    tailnet TEXT,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER NOT NULL,
    expires_at INTEGER,
    -- When a passkey last proved the holder present, in Unix seconds.
    authenticated_at INTEGER,
    -- Agents always expire and are limited to their own grants.
    CHECK (kind != 'agent' OR (scoped = 1 AND expires_at IS NOT NULL))
) STRICT;

INSERT INTO auth_credentials_new(id,user_id,secret_hash,kind,name,scoped,tailnet,created_at,last_used_at,expires_at,authenticated_at)
SELECT id,user_id,secret_hash,kind,name,scoped,tailnet,created_at,last_used_at,expires_at,authenticated_at FROM auth_credentials;

CREATE TEMP TABLE kept_credential_grants (
    credential_id TEXT NOT NULL,
    permission TEXT NOT NULL,
    application_id TEXT
) STRICT;
INSERT INTO kept_credential_grants
SELECT credential_id, permission, application_id FROM auth_grants WHERE credential_id IS NOT NULL;
CREATE TEMP TABLE kept_credential_addresses (
    credential_id TEXT NOT NULL,
    address TEXT NOT NULL,
    first_seen_ms INTEGER NOT NULL
) STRICT;
INSERT INTO kept_credential_addresses
SELECT credential_id, address, first_seen_ms FROM auth_credential_addresses;

DROP TABLE auth_credentials;
ALTER TABLE auth_credentials_new RENAME TO auth_credentials;
CREATE INDEX auth_credentials_user ON auth_credentials(user_id);

INSERT INTO auth_grants(credential_id, permission, application_id)
SELECT credential_id, permission, application_id FROM kept_credential_grants;
INSERT INTO auth_credential_addresses(credential_id, address, first_seen_ms)
SELECT credential_id, address, first_seen_ms FROM kept_credential_addresses;

DROP TABLE kept_credential_grants;
DROP TABLE kept_credential_addresses;
