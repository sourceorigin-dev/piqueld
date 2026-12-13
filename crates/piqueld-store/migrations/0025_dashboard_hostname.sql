ALTER TABLE addresses ADD COLUMN dashboard_hostname TEXT
    CHECK (dashboard_hostname IS NULL OR public_url IS NULL);
