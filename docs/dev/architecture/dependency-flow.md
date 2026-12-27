# Module boundaries

Follow one deployment to find the code that owns a decision. The
request can finish well before a container starts.

1. Find the command in `apps/piquelctl/src` or search for the dashboard
   label in `apps/piqueld-ui/src/browser`. Both clients use
   `crates/piqueld-client`. Follow the operation ID in the OpenAPI
   document to the HTTP route in `apps/piqueld/src/api/http`.
2. Trace the [caller](authentication.md) and [permission check](authorization.md#checking-a-request)
   through acceptance. The [store](persistence.md) commits the deployment
   snapshot and operation. It can accept a request without contacting Docker.
3. Switch to `apps/piqueld/src/reconcile`. The [controller](docker-reconciliation.md)
   resolves sources and asks the [planner](resource-planning.md) what
   to change. The Docker adapter observes the result. [Ingress](ingress.md)
   coordinates the route change with the rollout.
4. Follow the [timeline](observability.md#timelines) back to the client.
   Use the deployment's operation ID to join the records. An OpenAPI
   operation ID names an endpoint and is shared by every call to it.

## Shared types and clients

A useful way to decide where a change belongs is to ask what it needs
to know. A decision made entirely from the manifest and an observation
belongs in `piqueld-core`. Reading Docker's representation belongs in
`piqueld-docker`. A decision that must commit atomically with another
write belongs in `piqueld-store`.

The [push relay](push-relay.md) is a separate service. It shares only the
`push` contract in `piqueld-core` with the daemon, which uses the relay's
crate in its tests alone.

For a field edit that crosses several crates, start at
`field_endpoints!` in `crates/piqueld-core/src/edit.rs`.

For a wire change, [regenerate the contract](../getting-started.md#regenerate-a-contract).
`just generate` builds the daemon with the current client, writes new
bindings, then builds the CLI reference with the updated client. If a
signature changes, fix the handwritten callers blocking that step and
rerun `just generate`. The [client generator](https://github.com/sourceorigin-dev/piqueld/blob/main/tools/client-codegen/README.md)
covers the mapping to Rust.

Run `just standard` from the checkout root to check dependency boundaries.
Each `crate-boundaries` rule in `standard.toml` specifies whether it also
covers test dependencies. For example, the client can use axum in tests.
