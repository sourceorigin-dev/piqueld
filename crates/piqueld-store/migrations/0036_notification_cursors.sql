-- Delivery progress for file receivers. Replacing a receiver detaches its
-- history so retries and recoveries cannot reach a different webhook.
CREATE TABLE notification_file_cursors (
    name TEXT PRIMARY KEY,
    receiver BLOB NOT NULL,
    rules BLOB NOT NULL,
    after_events TEXT NOT NULL CHECK (json_valid(after_events)),
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
) STRICT;

ALTER TABLE notification_deliveries ADD COLUMN file_receiver TEXT
    REFERENCES notification_file_cursors(name) ON DELETE SET NULL;
CREATE INDEX delivery_file_receiver ON notification_deliveries(file_receiver);

CREATE VIEW notification_receivers AS
SELECT id FROM notification_destinations d
WHERE enabled AND NOT EXISTS (SELECT 1 FROM notification_file_cursors WHERE name=d.name);
