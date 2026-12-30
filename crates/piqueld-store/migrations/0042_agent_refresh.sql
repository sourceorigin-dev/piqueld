-- Existing agents have no recorded refresh until their next successful rotation.
ALTER TABLE auth_credentials ADD COLUMN last_refreshed_at INTEGER;
