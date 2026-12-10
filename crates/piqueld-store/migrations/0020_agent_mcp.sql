-- Agents call the API through the MCP endpoint. Audit records name the MCP
-- tool behind a request, and agents remember the MCP client they last
-- connected with, as its `initialize` request named it.

ALTER TABLE audit_events ADD COLUMN tool TEXT;
ALTER TABLE auth_credentials ADD COLUMN client_name TEXT;
ALTER TABLE auth_credentials ADD COLUMN client_version TEXT;
