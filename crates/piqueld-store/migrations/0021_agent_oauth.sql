-- Agents an MCP client signs in for through OAuth. The agent records the
-- client it was issued to, by its client ID. An authorization code, approved
-- once, exchanges for the agent's tokens: short-lived access tokens and a
-- refresh token that rotates on every use. A rotated refresh token is kept,
-- spent, so presenting it again is caught. Both kinds are bound to the MCP
-- resource they were issued for. Codes and tokens go with their agent.

ALTER TABLE auth_credentials ADD COLUMN oauth_client TEXT;

CREATE TABLE auth_oauth_codes (
    code_hash TEXT PRIMARY KEY,
    credential_id TEXT NOT NULL REFERENCES auth_credentials(id) ON DELETE CASCADE,
    client_id TEXT NOT NULL,
    redirect_uri TEXT NOT NULL,
    -- The PKCE S256 challenge the code's redemption must answer.
    code_challenge TEXT NOT NULL,
    resource TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    spent INTEGER NOT NULL DEFAULT 0 CHECK (spent IN (0, 1))
) STRICT;
CREATE INDEX auth_oauth_codes_credential ON auth_oauth_codes(credential_id);

CREATE TABLE auth_oauth_tokens (
    token_hash TEXT PRIMARY KEY,
    credential_id TEXT NOT NULL REFERENCES auth_credentials(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('access','refresh','spent')),
    resource TEXT NOT NULL,
    expires_at INTEGER NOT NULL
) STRICT;
CREATE INDEX auth_oauth_tokens_credential ON auth_oauth_tokens(credential_id);
