-- Keep the source of a deployment when another actor retries it. Recover
-- existing sync requests from the operation actor or a retained sync event.
ALTER TABLE deployment_inputs ADD COLUMN requested_by_sync INTEGER NOT NULL DEFAULT 0
    CHECK (requested_by_sync IN (0, 1));

UPDATE deployment_inputs SET requested_by_sync = 1
WHERE operation_id IN (SELECT id FROM operations WHERE actor_system IS NOT NULL)
   OR operation_id IN (SELECT operation_id FROM events WHERE kind = 'branch_synced');
