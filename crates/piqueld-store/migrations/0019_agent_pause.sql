-- Agents can be paused: `paused_at` is when, in Unix seconds, and a paused
-- agent is refused until resumed. Only agents may be paused.
ALTER TABLE auth_credentials ADD COLUMN paused_at INTEGER CHECK (paused_at IS NULL OR kind = 'agent');
