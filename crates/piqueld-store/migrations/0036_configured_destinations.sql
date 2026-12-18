-- Destinations the configuration file declares are stored beside those set
-- through the API, as `configured` rows. A configured destination takes the
-- place of a stored one of the same name, which is kept and receives again
-- once the file no longer declares it. SQLite can't drop the UNIQUE
-- constraint on `name`, so the table is rebuilt, now STRICT, keeping every
-- row. Dropping the old table deletes the categories and applications that
-- reference it and detaches deliveries, so they are copied aside and
-- restored.

CREATE TABLE notification_destinations_new (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    -- 1 when the configuration file declares it.
    configured INTEGER NOT NULL DEFAULT 0 CHECK (configured IN (0, 1)),
    kind TEXT NOT NULL CHECK (kind IN ('json', 'discord', 'slack')),
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    all_applications INTEGER NOT NULL CHECK (all_applications IN (0, 1)),
    previews INTEGER NOT NULL CHECK (previews IN (0, 1)),
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    UNIQUE (name, configured)
) STRICT;

INSERT INTO notification_destinations_new(id,name,kind,enabled,nonce,ciphertext,all_applications,previews,created_at_ms,updated_at_ms)
SELECT id,name,kind,enabled,nonce,ciphertext,all_applications,previews,created_at_ms,updated_at_ms
FROM notification_destinations;

CREATE TEMP TABLE kept_destination_categories (
    destination_id TEXT NOT NULL,
    category TEXT NOT NULL,
    message TEXT,
    after_event_id INTEGER NOT NULL
) STRICT;
INSERT INTO kept_destination_categories
SELECT destination_id, category, message, after_event_id FROM notification_destination_categories;
CREATE TEMP TABLE kept_destination_applications (
    destination_id TEXT NOT NULL,
    application_id TEXT NOT NULL
) STRICT;
INSERT INTO kept_destination_applications
SELECT destination_id, application_id FROM notification_destination_applications;
CREATE TEMP TABLE kept_delivery_destinations (
    delivery_id TEXT NOT NULL,
    destination_id TEXT NOT NULL
) STRICT;
INSERT INTO kept_delivery_destinations
SELECT id, destination_id FROM notification_deliveries WHERE destination_id IS NOT NULL;

DROP VIEW notification_audience;
DROP TABLE notification_destinations;
ALTER TABLE notification_destinations_new RENAME TO notification_destinations;

INSERT INTO notification_destination_categories(destination_id, category, message, after_event_id)
SELECT destination_id, category, message, after_event_id FROM kept_destination_categories;
INSERT INTO notification_destination_applications(destination_id, application_id)
SELECT destination_id, application_id FROM kept_destination_applications;
UPDATE notification_deliveries SET destination_id = (
    SELECT k.destination_id FROM kept_delivery_destinations k
    WHERE k.delivery_id = notification_deliveries.id)
WHERE id IN (SELECT delivery_id FROM kept_delivery_destinations);

DROP TABLE kept_destination_categories;
DROP TABLE kept_destination_applications;
DROP TABLE kept_delivery_destinations;

CREATE VIEW notification_audience AS
SELECT d.id AS destination_id, e.id AS event_id
FROM notification_destinations d JOIN events e
WHERE e.scope = 'daemon' OR (
    (d.all_applications = 1 OR EXISTS (
        SELECT 1 FROM notification_destination_applications a
        WHERE a.destination_id = d.id AND a.application_id = e.application_id))
    AND (d.previews = 1 OR NOT EXISTS (
        SELECT 1 FROM environments v WHERE v.id = e.environment_id AND v.kind = 'preview'))
);

-- The destinations notifications are sent to: enabled, and not one set
-- through the API that a configured destination of the same name replaces.
CREATE VIEW notification_receivers AS
SELECT d.id FROM notification_destinations d
WHERE d.enabled = 1 AND (d.configured = 1 OR NOT EXISTS (
    SELECT 1 FROM notification_destinations c WHERE c.name = d.name AND c.configured = 1));
