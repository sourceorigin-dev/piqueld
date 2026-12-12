-- Keep existing dedicated nodes connected when adding shared-node connections.
ALTER TABLE tailnet_node RENAME COLUMN hostname TO connection_json;
UPDATE tailnet_node SET connection_json = json_object('hostname', connection_json);
