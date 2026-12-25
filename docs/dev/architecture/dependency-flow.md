# Module boundaries

Follow a deployment from the client to the container. Start at the boundary
that owns the decision you're changing.

1. The dashboard and CLI send a typed request through `piqueld-client`.
   [Authentication](authentication.md) identifies the caller.
   [Authorization](authorization.md#checking-a-request) checks their grants.
2. The daemon accepts the command and records work in
   [SQLite](persistence.md). [Write transactions](authorization.md#writes-re-read-access-in-their-transaction)
   check access again.
3. [Resource planning](resource-planning.md) describes the desired state.
   [Reconciliation](docker-reconciliation.md) changes Docker and coordinates
   with [ingress](ingress.md).
4. The client follows the [operation timeline](../../user/reference/api.md#operation-timelines).
   [Observability](observability.md) covers the signals the daemon emits.

## Shared types and clients

`piqueld-core` owns manifest and resource types, application and environment
identities (`ApplicationId` for the product owning the manifest, `EnvironmentId`
for the deployable unit that runtime names derive from), pure planning and
[link](../../user/reference/manifest.md#links) resolution, environment status,
operation records, how sizes, durations, counts, relative times and operation
progress read for people (shared by the CLI and the dashboard), and shared API
requests and responses. It has no HTTP server, database, Docker, or UI
dependency. The daemon uses these contracts directly. Outside wasm32 it also
holds `BodyError`, why a size-limited HTTP response body could not be read,
which `piqueld-config`'s `unix_http` and `piqueld-docker`'s engine share, so
it uses `hyper`'s and `http-body-util`'s error types. Its `testing` feature
adds `testing::Logs`, which captures log events as text for other crates'
tests, through optional `tracing` and `tracing-subscriber` dependencies;
`piqueld-config`, `piqueld-store` and the daemon enable it only as a
development dependency.
`piqueld-client` adds HTTP transport and reexports the shared contracts for the
CLI and dashboard. `piqueld-probe` is the static HTTP health probe, depending
only on `thiserror`: `piqueld-docker`'s build script embeds its binary, and
`piqueld-core` uses its container path and arguments to validate and compile
HTTP health checks. `piqueld-generated` writes and checks the files
`just generate` produces, for the daemon's `generate_openapi` example and
`piquelctl`'s `cli_reference` example.

Endpoint bindings are generated from the daemon's OpenAPI document by
Progenitor and checked into `piqueld-client`. They reuse the core wire contracts
and share bounded TCP/Unix/browser response handling. The generator requires
`piqueld-client` to implement `ClientHooks` for the generated client. These
hooks apply authentication, timeouts and idempotency keys to requests and
notify the dashboard when it needs to sign in again. Handwritten convenience
methods unwrap envelopes, provide local validation, and cover the requests
Progenitor cannot generate: the two TOML operations, the local snapshot upload,
and the exec WebSocket. `piqueld_client::paths`, generated from the same
document, builds each operation's path, in a function named after its
operation ID as the generated client's methods are. Those requests take their
paths from it, as do the dashboard's manifest download link and its event
streams, which the browser opens itself. The generator is a
daemon example that only development builds compile; the client uses Progenitor's
small runtime support crate. See
[client generation](https://github.com/sourceorigin-dev/piqueld/blob/main/tools/client-codegen/README.md).

The [field endpoints](../../user/reference/api.md#field-endpoints) come from
one table, `piqueld_core::field_endpoints!` in `crates/piqueld-core/src/edit.rs`:
each entry names an endpoint's operation, method, path, body and the
`ApplicationEdit` it submits. The daemon's `api::http::editing` builds the
handlers, their routes and their OpenAPI entries from it, and
`piqueld-client`'s `editing` module the per-field methods and
`Client::edit_application`, which the CLI and the dashboard send every edit
through. An entry's edit is both the expression the daemon builds and the
pattern the client matches, so the compiler checks that every edit has an
endpoint. To add a field, add its edit variant and one entry, then run
`just generate`.

The daemon is split into crates that build in parallel, so a change
recompiles only the crates it touches and those above them:

| Crate | Modules | Depends on |
| --- | --- | --- |
| `piqueld-config` (`crates/piqueld-config`) | `config` (the crate root), `dns`, `directories`, `runtime_dir`, `tailscale`, `unix_http`, `unix_socket` | `piqueld-core` |
| `piqueld-store` (`crates/piqueld-store`) | `store` (the crate root), `secrets`, and the migrations | `piqueld-core` |
| `piqueld-docker` (`crates/piqueld-docker`) | `docker` (the crate root), `command`, and the embedded health probe | `piqueld-core`, `piqueld-probe` |
| `piqueld` (`apps/piqueld`) | every other module, the binary, and the embedded dashboard | all of the above |

`piqueld-config` holds the configuration file, the DNS provider accounts it
configures, which are also their API clients, and the private state and
runtime directories. `unix_socket` reaches a socket in a directory whose path
is too long for a socket address, and `unix_http` sends HTTP through one: the
daemon's ingress uses it for Caddy's admin API, and `tailscale` for
`tailscaled`'s `LocalAPI`. The dashboard node and the apps node use this
client to read status, peer identities and certificates. The daemon runs
the `tailscale` CLI to log the dashboard node in and change its Serve
configuration. Its `testing` feature adds the in-memory and
`challtestsrv` DNS providers the daemon's ingress tests use, and
`FakeLocalApi`, a stand-in `tailscaled` that serves recorded `LocalAPI`
answers.

`piqueld-store` holds the control-plane state, the mutations its acceptance
commits, and secret encryption. It holds the daemon settings as `piqueld-core`'s
`Settings`. `piqueld-config` reads the configuration file's `[settings]` table
as `piqueld-core`'s `ConfiguredSettings`, which the daemon passes to
`Store::configure_settings`, so the store doesn't depend on it. Its build script
checks its migrations with `piqueld-build`'s `migrations` checks, and the
`sqlx::query!` macros against them, and shares `piqueld-build`'s `utf8` with the
daemon's. Its `testing` feature adds `Store::open_unsynced` and fixtures the
daemon's tests share; the daemon's `fake-docker` feature enables it.

`piqueld-docker` holds the Docker boundary and `command`, which runs Git's and
Docker's commands with bounded output capture. The boundary is the reconciler's
`DockerApi`, and `Infrastructure` and `InfrastructureChanges`, which read and
change the containers, bridge networks and images ingress runs itself, outside
Swarm. It streams output into any
`command::OutputLog`, such as the daemon's `BuildLog`, so it doesn't depend
on the store, and the two build in parallel. It classifies its errors with
`DockerError::diagnostic_code`. Its build script builds the health probe with
a nested Cargo, through `piqueld-build`, which the daemon's build script
shares for the dashboard. Its `fake` feature adds the in-memory Docker
engine; the daemon's `fake-docker` feature enables it.

Inside the daemon:

| Module | Responsibility |
| --- | --- |
| `api` | HTTP decoding, authentication and per-route authorization middleware, the transport-independent service that validates commands, response composition, and error mapping |
| `auth` | Passkey ceremonies, account management with grant checks, invitations, and durable credentials |
| `application` | Runtime boundary: resolve accepted inputs during execution, observe runtime for reads, and wake reconciliation |
| `reconcile` | One async controller; resolve, observe, plan, execute, and verify |
| `repository` | The content provider, revisions shared within one deployment, checked out files and the notification interface |
| `git` | Branch listings, isolated bounded Git checkouts and local worktree snapshots |
| `github` | GitHub App installation tokens and verification of push notifications |
| `ingress` | The installation-owned Caddy gateway, certificates, and tunnel and tailnet listeners |
| `tailnet` | The daemon's own tailnet node serving the website |
| `telemetry` | Export of the daemon's own traces, metrics and logs over OTLP, to the configured endpoint and to granted environments |

The API service validates commands. One store transaction compares current
intent and revision, accepts a change or no-op, and writes its request receipt.
Explicit reconciliation requests retries. Slow image preparation runs during
operation execution while the controller maintains the active deployment.
The controller checks the latest operation before continuing runtime work and
computes each plan from a fresh observation. Shared records avoid conversion
between separate store, API, and client operation models.

`just standard` checks each crate's dependencies on every target, wasm32
included, as the `[[crate-boundaries]]` of `standard.toml` list them. `piqueld-core` depends on no server, Docker,
database, or browser framework (`axum`, `bollard`, `sqlx`, `leptos`), including
through build and development dependencies. `piqueld-client` depends on no
workspace crate but `piqueld-core` and `piqueld-probe`, so neither on the
daemon's crates nor on the CLI, dashboard or tooling, and on no Docker,
database, or browser framework, again including through build and development
dependencies. Only its native tests may use a server framework: they serve
their requests with `axum`. It also checks that the daemon's crates don't
depend on those they build alongside: `piqueld-config` depends on no Docker,
database, or browser framework, nor on the daemon or its store;
`piqueld-store` on no server, Docker, or browser framework, nor on the daemon
or its configuration, even in its tests; and `piqueld-docker` on no server,
database, or browser framework, nor on the daemon, its configuration, or its
store. Each list also names the external crates that wrap a forbidden one,
such as `utoipa-axum` for `axum`. A new dependency between the crates changes
this page and those entries together.
