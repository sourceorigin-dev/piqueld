-- Replace only the constrained column so destinations keep their dependants.
ALTER TABLE notification_destinations ADD COLUMN new_kind TEXT NOT NULL
    DEFAULT 'json' CHECK (new_kind IN ('json', 'discord', 'slack'));
UPDATE notification_destinations SET new_kind = kind;
ALTER TABLE notification_destinations DROP COLUMN kind;
ALTER TABLE notification_destinations RENAME COLUMN new_kind TO kind;
