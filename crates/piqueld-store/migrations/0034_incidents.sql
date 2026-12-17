-- A sustained failure may qualify after newer events. Resume by announcement order.
CREATE TABLE incidents (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id INTEGER NOT NULL UNIQUE REFERENCES events(id) ON DELETE CASCADE,
    category TEXT NOT NULL
) STRICT;
INSERT INTO incidents(event_id,category)
SELECT event_id,category FROM notification_conditions WHERE notified=1 ORDER BY event_id;

ALTER TABLE history_coverage ADD COLUMN pruned_incident INTEGER NOT NULL DEFAULT 0;
ALTER TABLE history_coverage ADD COLUMN prune_generation INTEGER NOT NULL DEFAULT 0;

-- Removing an application erases its history after removing the application itself.
-- Only retention of existing applications or daemon events can interrupt a watch.
CREATE TRIGGER incident_pruned BEFORE DELETE ON events
WHEN EXISTS (SELECT 1 FROM incidents WHERE event_id=OLD.id)
 AND (OLD.scope='daemon' OR EXISTS (SELECT 1 FROM applications WHERE id=OLD.application_id))
BEGIN
    UPDATE history_coverage
    SET pruned_incident=max(pruned_incident,(SELECT sequence FROM incidents WHERE event_id=OLD.id))
    WHERE singleton=1;
END;
