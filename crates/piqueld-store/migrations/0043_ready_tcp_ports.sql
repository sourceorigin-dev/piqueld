-- The last ready TCP destinations, independent of grants and of a
-- replacement target whose services are still converging.
ALTER TABLE environments ADD COLUMN ready_ports_json TEXT NOT NULL DEFAULT '[]'
    CHECK (json_valid(ready_ports_json));
