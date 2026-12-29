# Agents and MCP

To expose an existing API operation to an agent, [add a tool](#add-a-tool).
To diagnose a missing tool, trace discovery and execution separately.
An agent can see a tool without having access to every target.

## The endpoint

Start in `apps/piqueld/src/api/http/mcp`. The endpoint accepts only an
[agent credential](authorization.md#agents). Each message is an HTTP
request. The listener for resource updates keeps its response open.

## Tools are API operations

`Catalog::build` resolves the tool table against OpenAPI. A missing
operation or a permission no agent can hold leaves the tool out of the
catalog. For an entry that resolves but isn't offered to a particular
caller, check `Resolved::offered_to`.

### A tool call is an API request

Follow the inner request through the API router. This applies the same
authentication, visibility and mutation checks as an ordinary request.
The router used here predates attachment of the MCP endpoint, so a tool
can't dispatch another MCP call recursively.

### The audit trail names the tool

Look for the tool on the inner request's audit record. The outer MCP
message gets a record only on refusal. Counting both layers for each
successful call would count one change twice.

## Add a tool

1. Find the operation's `operationId` and access requirement in
   `docs/openapi-v1.json`. Check the operation with a limited account.
2. In `apps/piqueld/src/api/http/mcp/tools.rs`, add a variant, a
   `snake_case` name, the operation ID and a description to `mcp_tools!`.
   The catalog derives the arguments from the API contract. For an
   `authenticated` operation, check who sees it in `Resolved::offered_to`.
   For a read-only operation that doesn't use GET, update the
   `read_only` match in `Resolved::new`.
3. At the checkout root, run `just test --package piqueld every_tool_resolves`.
   This checks that the inputs form a self-contained schema.
4. Exercise a permitted and a hidden target in
   `apps/piqueld/tests/api_contract/mcp.rs`. Run
   `just test --package piqueld --test api_contract mcp`. Check that a
   refused tool can't reveal more than the underlying endpoint.

## OAuth

Trace the same client, redirect URI and resource from discovery to
token exchange. Start in `apps/piqueld/src/api/http/oauth` for the
listener and `apps/piqueld/src/auth/oauth` for the grant.

### Discovery

The [public MCP socket](ingress.md#webhook-mcp-and-dashboard-sockets)
and dashboard can advertise different issuers on one installation.
The resource URL must belong to the origin that issued the grant.
Check discovery through the listener the client actually uses.

For HTTPS, check that discovery advertises
`authorization_response_iss_parameter_supported` and both approval and
denial return the same `iss` as discovery's `issuer`
([RFC 9207](https://www.rfc-editor.org/rfc/rfc9207.html)). The validated
resource determines the issuer. A public HTTPS MCP endpoint still
returns `iss` when the dashboard uses HTTP. Only a plain HTTP MCP
endpoint omits `iss`.

### Authorization

The dashboard displays consent, but approval creates a limited agent.
The authorization code is bound to the client, redirect URI, resource
and PKCE verifier. A browser redirect alone doesn't establish that
the client can exchange the code.

A client metadata URL must resolve to a public address. Use
`Auth::trust_client` in a test instead of relaxing `PublicResolver`.

If the fetched document lists `token_endpoint_auth_methods_supported`,
the list must include `none` even if the client prefers another method.
Without a list, `token_endpoint_auth_method` must be `none` or absent.

### Dynamic client registration

Registration checks only the single `token_endpoint_auth_method` field
for public client authentication. It must be `none` or absent.
The `dcr.` client ID carries the registration without a database entry.
New registrations and the selected callback must omit the `iss` query
parameter. When reusing an older ID, an unused callback with `iss`
doesn't invalidate the other callbacks.
The client supplies its own name. The consent page must
distinguish that unverified name from the redirect URI receiving the code.

### Tokens

A token for one resource can't be exchanged for access through the
other listener. An OAuth access token is scoped to the MCP endpoint and
its inner tool requests. A pause keeps rotation working but refuses
tool calls. Replaying a spent code or refresh token can revoke the
agent. Check `Store::revoke_compromised` before retrying an exchange.
Manual agent tokens aren't accepted on the public MCP hostname.

## History resources

Apply visibility before paging. An incident can be announced after
its source event, so the incident cursor follows announcement order.
Event and incident cursors aren't interchangeable. Reading either
resource must leave notification delivery progress untouched.

### Subscriptions

Subscribe to store writes before the initial read or a write between
those steps can be missed. An open listener shares the HTTP stream's
[access lease](authorization.md#long-lived-connections). Check token
expiry, loss of visibility and release of the stream permit when the
client disconnects.
