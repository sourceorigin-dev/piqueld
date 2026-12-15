-- Keep both replica counts with the health scan that measured them.
ALTER TABLE environment_status ADD COLUMN healthy_replicas INTEGER CHECK (healthy_replicas >= 0);
ALTER TABLE environment_status ADD COLUMN desired_replicas INTEGER CHECK (desired_replicas >= 0);
