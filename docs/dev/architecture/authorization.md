# Authorization

When changing access, test a request that starts **before** an
administrator revokes a grant. A read, a write and an open stream
observe that change at different points. See the [permission guide](../../user/accounts/permissions.md)
for what an account can do.

## Trace a permission change

1. Start at `documented_router` in `apps/piqueld/src/api/http/mod.rs`.
   Follow the route into its subrouter and check the guard in
   `apps/piqueld/src/api/http/access.rs`.
2. For a write, find the transaction in `crates/piqueld-store`. For a
   stream, trace the lease in `apps/piqueld/src/api/http/lease.rs`.
3. Exercise the loss of access in `apps/piqueld/tests/api_contract`.
   Run `just test --package piqueld --test api_contract` from the checkout
   root. Check the response, persisted state and audit record together.

## Grants

The account and its limited credential must both allow the action.
Compare the effective permissions in `piqueld_core::access`. Presets
populate explicit grants. Granting access to all existing IDs differs
from granting it on every application, including future ones.

## Checking a request

An operation marked `authenticated` in the OpenAPI access extension can
make further checks inside its handler. For example, applying a manifest
can create an application or change an existing one. The permission
decision depends on what the request actually does.

### What callers see

A caller allowed to read one application can still be refused another.
Test a hidden ID alongside a nonexistent one. Check counts, pagination
and nested references in addition to the items returned. Global event
checkpoints can advance over invisible events without revealing their
contents.

Also submit a manifest by name. A hidden ID looks missing, but a hidden
name takes the creation checks in `Grants::require_change`. Otherwise
a caller without `apps:create` could discover which names are taken.

### Writes re-read access in their transaction

The route check can go stale while a request waits for the writer.
Re-read the credential and grants in the transaction that changes
state. When the transaction itself changes access, follow
`commit_access_change` in `crates/piqueld-store/src/auth/access` through
commit and notification of open connections.

### Long-lived connections

A lease rechecks immediately to cover revocation between authentication
and subscription. It also checks on access changes and periodically
during the connection. Periodic checks catch credential expiry and
changes to a tailnet peer without a grant edit. An event stream can
narrow its results or end with `access_ended`.

For a terminal, distinguish refusal to start a
command from ending a session. Closing the stream can leave the command
running in the container.

## Limited credentials

A token remains limited even with installation-wide admin grants.
A CLI login that requested grants is also limited, even if they match
the account's access. Limited credentials can revoke themselves but
can't issue new credentials or set grants. Check for fresh proof in the
transaction when escalating access, even if the request passed its
initial check.

### Agents

`Permission::for_agents` restricts which permissions an agent can hold.
Those limits apply to direct API access. An agent allowed to change
and deploy an application's code can run code that reads the application's
secrets. Check that boundary when adding an [MCP tool](agents.md#add-a-tool).

### Creator grants

`apps:create` alone doesn't grant read access to a new application.
The creator can inherit kinds of access it already holds elsewhere.
Creation through a limited credential gives no lasting creator grants.

### Tailnet-bound tokens

Follow `FreshTailnet::check` in `apps/piqueld/src/api/http/auth.rs`
at request time, on command start and on lease rechecks.
A token presented through the wrong listener can't establish the
binding. A temporarily unavailable peer lookup mustn't be treated as a
successful match.

## Links act with their issuer's authority

An invitation or enrollment link can outlive the authority that issued
it. Recheck that authority at redemption. Test a valid link after
demoting its issuer as well as an expired link.

### Revocation reaches what was issued

Follow the [issuance lineage](authentication.md#issuance-lineage)
across account boundaries. Revocation checks authority over the named
credential. A cascade can reach descendants in accounts the revoker
couldn't otherwise edit.

### Lockout protection

The final state must leave an account with both a passkey and admin
access to every application. Check the result of the entire cascade.
Host operator access doesn't count toward that guarantee.

## Links between applications

These [links](../../user/reference/manifest.md#links) connect services.
Configuration and deployment permissions govern them. A report that
distinguished a missing exporter from a private export could reveal
another application's existence. Both appear unavailable to the importer.

## Telemetry receivers

Changing the installation's external collector doesn't grant an
application access to the stream. Check the environment grant and
application visibility separately. Revocation stops export before the
response. See [receiving telemetry](observability.md#receiving-telemetry-in-an-application).
