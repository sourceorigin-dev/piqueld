-- Existing notification destinations receive the new `update_succeeded` and
-- `update_failed` categories, as new ones do, from events after this
-- migration on.
INSERT INTO notification_destination_categories(destination_id, category, after_event_id)
SELECT id, category, COALESCE((SELECT MAX(id) FROM events), 0)
FROM notification_destinations, (SELECT 'update_succeeded' AS category UNION ALL SELECT 'update_failed');
