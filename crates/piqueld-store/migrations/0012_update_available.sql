-- Existing notification destinations receive the new `update_available`
-- category, as new ones do, from events after this migration on.
INSERT INTO notification_destination_categories(destination_id, category, after_event_id)
SELECT id, 'update_available', COALESCE((SELECT MAX(id) FROM events), 0)
FROM notification_destinations;
