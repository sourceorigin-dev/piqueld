-- The public hostname GitHub webhook deliveries arrive on
-- (`ingress.webhook_hostname`), stored when set in Settings or with
-- `piquelctl addresses set-webhook`. NULL serves none. A value the
-- configuration file sets wins over the stored one, which stays unused.
ALTER TABLE addresses ADD COLUMN webhook_hostname TEXT;
