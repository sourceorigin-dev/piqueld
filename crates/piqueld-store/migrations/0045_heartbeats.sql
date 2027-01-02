-- Remember an attempted check-in even when the daemon lost the answer.
ALTER TABLE push_installation ADD COLUMN heartbeat_sequence INTEGER NOT NULL DEFAULT 0;
ALTER TABLE push_installation ADD COLUMN heartbeat_pending INTEGER NOT NULL DEFAULT 0;
ALTER TABLE push_installation ADD COLUMN heartbeat_at_ms INTEGER;
ALTER TABLE push_installation ADD COLUMN heartbeat_misses INTEGER;
