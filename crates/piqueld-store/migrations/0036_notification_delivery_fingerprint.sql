-- Bind file deliveries to the receiving webhook without storing its URL.
ALTER TABLE notification_deliveries ADD COLUMN receiver_fingerprint BLOB;
