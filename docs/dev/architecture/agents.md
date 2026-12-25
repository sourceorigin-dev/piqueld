# Agents and MCP

Follow a tool call through the same permission checks as the HTTP API.
An agent has its own credential, limited to the
[grants an agent can hold](authorization.md#agents).

1. [The endpoint](#the-endpoint) authenticates the agent.
2. [The tool definition](#tools-are-api-operations) names the API operation
   and determines its input schema.
3. [The inner request](#a-tool-call-is-an-api-request) runs through the API.
   Follow its [audit record](#the-audit-trail-names-the-tool) to identify
   the calling tool.

To expose an existing operation, [add a tool](#add-a-tool). To diagnose
an open subscription, start with [history resources](#history-resources).

## The endpoint

The daemon serves MCP at `POST /api/v1/mcp`, over stateless Streamable HTTP:
each JSON-RPC message is one request. Ordinary calls return JSON.
A `subscriptions/listen` response stays open as a server-sent event stream.
The handler, `api::http::mcp::serve`, is an ordinary API route registered
with `authenticated!`, so authentication, the tailnet binding check and the
audit middleware run before it, as for any route. It refuses every
credential but an agent's with 403 `agent_required`, then hands the request
to `rmcp`'s `StreamableHttpService`.

piqueld already checks the request's `Host` and `Origin` (see the browser
policy and `Auth::cross_site`), so `rmcp`'s own checks are turned off.

On `initialize`, the endpoint records the MCP client's name and version on
the agent's credential. `CredentialView` shows them as `client_name` and
`client_version`.

## OAuth

MCP clients such as claude.ai sign agents in with OAuth 2.1: the
authorization code flow with PKCE `S256`, for public clients that identify
themselves with a Client ID Metadata Document, or register themselves
(RFC 7591).

### Discovery

A 401 from the endpoint carries
`WWW-Authenticate: Bearer resource_metadata="<URL>"`, added by the
`oauth::challenge` layer (`api/http/oauth/mod.rs`). That URL,
`/.well-known/oauth-protected-resource/api/v1/mcp`, serves the endpoint's
protected resource metadata (RFC 9728), as does
`/.well-known/oauth-protected-resource`; `/.well-known/oauth-authorization-server`
serves the authorization server metadata (RFC 8414). They,
`/oauth/authorize`, `/oauth/token` and `/oauth/register` sit outside `/api`,
so authentication and the `OpenAPI` document skip them, like `/health`.

The documents name the `Issuer`, the origin the request came through:
`https://<ingress.mcp_hostname>` on the MCP socket, whose router attaches it
as an extension, and `auth.public_url` on every other listener. `resource` is
the endpoint's URL on that origin, and `authorization_servers` lists the
issuer. The MCP socket serves only `MCP_HOST_PATHS`; see
[ingress](ingress.md#webhook-mcp-and-dashboard-sockets).

### Authorization

1. `GET /oauth/authorize` (`oauth::endpoints::authorize`) parses the request
   into an `auth::oauth::AuthorizationRequest`, for the resource of its own
   origin, and answers 303 to the dashboard's consent page,
   `/dashboard/oauth/authorize`, on the website, with the normalized
   parameters.
2. The consent page (`OAuthConsentPage` in the dashboard's `browser/auth.rs`)
   posts them to `POST /api/v1/auth/oauth/client`, which fetches the client's
   metadata document (`auth::oauth::Clients`) and checks it lists the
   redirect URI. Like approving, it takes only an account signed in with its
   full access (`Auth::oauth_client`), so agents and API tokens can't make
   the daemon fetch documents.
3. **Approve** posts the parameters again, with the agent's name, lifetime
   and `AgentGrants`, to `POST /api/v1/auth/oauth/approve`.
   `Auth::approve_oauth` creates the agent through `create_bearer`, so it
   needs a fresh passkey proof and is audited like any agent, and stores in
   the same transaction its `oauth_client` and a single-use code
   (`auth_oauth_codes`): hashed, bound to the client, redirect URI, PKCE
   challenge and resource, valid 60 seconds. The browser follows the
   returned redirect URL.

`Clients` fetches a document with `reqwest`, `https` only, without redirects
or proxies, within 5 seconds and 64 KiB. Its resolver, `PublicResolver`,
refuses every private, loopback, link-local or reserved address, so a client
ID can't reach the host or the tailnet. A document's `client_id` must equal
its URL. If it lists `token_endpoint_auth_methods_supported`, the list must
include `none`, even when the client prefers another method. Without a list,
`token_endpoint_auth_method` must be `none` or absent. The document's
`redirect_uris` must list the request's URI character for character. A redirect URI
must be `https`, or `http` on `localhost`, `127.0.0.1` or `[::1]`, written
canonically; loopback ones match on any port. Documents stay cached for 10 minutes. Tests can't serve one from a
public address, so `Auth::trust_client`, behind the `fake-docker` feature,
adds one to the cache.

### Dynamic client registration

`POST /oauth/register` (`oauth::endpoints::register`) takes RFC 7591 client
metadata as JSON and answers 201 with a client ID, or 400
`invalid_redirect_uri` or `invalid_client_metadata`. `Registration::register`
accepts only a public client (`token_endpoint_auth_method` `none`, or
absent), with 1 to 8 redirect URIs under the same rules as a document's. It
ignores the grant and response types a client asks for, as RFC 7591 allows,
and answers with the ones piqueld supports: `authorization_code` and
`refresh_token`, and `code`.

Registration stores nothing. The client ID is `dcr.` followed by the
registration, `piqueld_core::auth::oauth::ClientRegistration`, as unpadded
base64url JSON: its name, trimmed and cut to 100 characters, and its
redirect URIs, at most 4 KiB in all. `ClientRegistration::new` applies the
name rules, and `ClientRegistration::parse` reads back only the exact ID
`new` gives, so a hand-made ID is held to the same rules. `ClientId::try_from`
reads it as `ClientId::Registered` and checks its redirect URIs again, so
the authorization, consent and token endpoints treat it like any client ID,
and `Clients::get` builds its `Client` without fetching anything. The ID
isn't signed: registration is open to anyone, so a forged ID is no more than
a registration. So there is nothing to throttle, cap or prune. What protects
people is the consent page, which says the client registered itself
(`OAuthClientView::registered`), so its name is unverified, and shows the
redirect URI the code goes to. `ClientRegistration::describe` names such a
client by its name instead of its ID in the dashboard, the CLI and the audit
record of its approval.

### Tokens

`POST /oauth/token` (`Auth::exchange`) takes a form, and counts against its
own bounded per-peer throttle (`Auth::throttle_oauth_token`, separate from
interactive sign-in ceremonies), past which it gets 429. It binds every lookup
to the request's origin (`Issuer`), so each origin only redeems or rotates
grants issued for its own resource; a code or refresh token the store doesn't
know for that resource is refused from a read, without the write lock or
affecting another origin's agent. An `authorization_code` grant checks its client, redirect URI, resource and
PKCE verifier, and marks a redeemed code `spent` for the agent's lifetime.
A `refresh_token` grant needs the agent's client and marks the refresh token
`spent`. A code that fails its checks, or a spent code or refresh token,
revokes the agent (`Store::revoke_compromised`), with an audit record by the
daemon, since only someone who shouldn't hold it presents it so. Both grants store a
new access token (1 hour) and refresh token (the agent's lifetime) in
`auth_oauth_tokens`, hashed, tied to the agent's credential and resource, and
return them. Any mismatch is 400 `invalid_grant`.

`Store::credential_owner` resolves an access token to its agent, while the
agent's credential is live, with its resource. `Identity::resource` carries
it, and `Issuer::admits`, called by `access::enforce`, refuses the token with
401 `token_audience_mismatch` except on the MCP endpoint of that resource and
on the requests its tools dispatch (`McpTool`). On the public MCP hostname,
whose router attaches its `Issuer`, it refuses every other credential the
same way, so agents made by hand work only on the website. Revoking or
expiring the agent ends its tokens through the same join, and deleting its
credential deletes them. Pausing it refuses its access tokens like its own
secret (401 `agent_paused`), but the token endpoint keeps rotating them, so
the client stays connected and works again once the agent is resumed. `prune_auth` removes expired codes and tokens.

## History resources

The two generic resource templates contain no application names or IDs.
Discovery and reads use `access::history`, the visibility check for the HTTP
event stream. The store applies that scope before paging. The incident
index records the notification worker's openings and recoveries in the
same transaction as the condition change, independently of deliveries.
A delayed health alert may refer to an older event, so the incident cursor
tracks announcement order. Pruning a source event also removes its
incident and advances the retention boundary. Deleting an application
removes its incidents without invalidating other applications' cursors.
An open condition can keep a row older than that boundary. A page
ending on such a row includes the current retention pass in its cursor.
If the next pass removes more rows, even below the same boundary, the
reader must start again. Reading either resource leaves the notification
cursor and outbox alone.

Incident cursors start with `i1:` and event cursors with `v1:`. The store
checks positions against the last sequence issued by SQLite. Deleting the
newest row can lower the largest retained ID without invalidating a cursor.

### Subscriptions

For MCP 2026-07-28, `rmcp` acknowledges accepted resource URIs and
correlates subsequent updates with the listen request. The server binds
the initial visibility and last issued positions to that request before
negotiation. It omits invalid filters and future positions from the
acknowledgement. An expired position still reports `history_expired`.

Each listener takes an event stream permit, subscribes to store writes
before the first read, then follows the same cursors as snapshot reads.
It shares the
HTTP event stream's pacing and access lease. For OAuth sign-ins the
lease looks up the access token by hash on each recheck. An expired
token or a change to history access ends the stream. Dropping the response
cancels the handler and releases its permit. The server saves no
subscription.

## Tools are API operations

The `mcp_tools!` table in
[`apps/piqueld/src/api/http/mcp/tools.rs`](https://github.com/sourceorigin-dev/piqueld/blob/main/apps/piqueld/src/api/http/mcp/tools.rs)
lists each tool: its name, the `operationId` it calls, and a description
written for agents. When the router is built, `Catalog::build` resolves every
entry against the `OpenAPI` document:

- its method, path template, and path and query parameters;
- its input schema: an object whose properties are those parameters, plus
  `body`, the operation's JSON request body, when it takes one. Component
  references move under the schema's own `$defs`, so it is self-contained;
- an optional `idempotency_key` argument only for operations declaring the
  `Idempotency-Key` header. Other headers stay out of the input schema;
- its hints: `GET`, `plan_application` and `plan_promotion` are read-only,
  and `DELETE` is destructive;
- its access, the operation's `x-piqueld-access`.

An entry that names a missing operation, or one that needs a permission
agents never hold, is left out of the catalog with an error logged, and the
catalog's unit test fails on it.

`tools/list` filters by the route permission, including grants that apply
only to previews. For authenticated routes, `Resolved::offered_to` also
checks which agents can read host settings or history, or plan or apply a
manifest. The API checks each call against its target.

## A tool call is an API request

A `tools/call` builds the operation's request from the arguments: path
parameters percent-encoded into the template, query parameters in the query
string, `idempotency_key` in the `Idempotency-Key` header and `body` as JSON.
It carries the outer request's `Authorization` and `Host` headers, and the
connection's extensions the layers read:
`ConnectInfo` (TCP or Unix peer), the `UnixSocket` marker, the tailnet
lookup and the `TailnetPeer`.

The request goes through the finished API router with
`tower::ServiceExt::oneshot`, every layer included: authentication,
`access::enforce`, `access::audit`, request IDs. So a tool sees and changes
exactly what the agent could through the API, and a hidden application is
the same 404. There is no second authorization path. The router a tool calls
is a clone taken before the endpoint was attached, so a tool call can never
reach the MCP endpoint again.

The tool result is the response body as text, and as structured content when
it is a JSON object. Any status but a success marks it an error.

## The audit trail names the tool

The MCP layer attaches the `McpTool` to the inner request as an extension.
`access::audit` reads it into the request's `AuditOrigin`, so each record the
request makes, in the background or with the change it commits, has a `tool`
field. Like `tailnet`, `tool` joins a record's hash only when present, so
older records keep their links. MCP messages themselves are recorded only
when refused: their tool calls are recorded as the requests they make.

## Add a tool

1. Add a line to the `mcp_tools!` table in
   `apps/piqueld/src/api/http/mcp/tools.rs`: the variant, the tool's name in
   `snake_case`, the `operationId` it calls, and what it does, for agents.
2. Run its check, which resolves every tool and checks its schema:

   ```console
   just test --package piqueld every_tool_resolves
   ```
