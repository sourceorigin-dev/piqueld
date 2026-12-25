# Contract coverage

Each contract's tests live in the suites below: add focused cases there when
you change its behaviour. To see which code they run, use
[`just coverage`](validation.md#test-coverage).

For example, a new manifest field can affect several contracts. Start
with validation and defaults in the manifest suite. If the field changes
what Docker should run, check the resource plan too. Exercise a real
Swarm only for behavior that depends on the engine. Follow the
[surfaces checklist](surfaces.md) for each way to set and inspect it.

| Contract | Tests |
| --- | --- |
| Manifest formats, defaults, rejection, canonical hashing | `piqueld-core/tests/manifests.rs` and manifest fixtures |
| Manifest variables: reference syntax, declarations, rendering per environment | `piqueld-core/src/manifest/template_tests/` |
| Read-only service files and repository file capture | `piqueld-core/tests/service_files.rs` |
| Git source validation and immutable resolution | `piqueld-core/tests/git_sources.rs` |
| Ownership, drift fields, cleanup gating, volume retention, and cleanup plans against reordered Engine listings with foreign resources | `piqueld-core/tests/resource_planning/` |
| Links: validation, resolution, network projection, revocation | `piqueld-core/src/links/tests.rs`, `tests/manifests.rs`, `tests/resource_planning/`, `piqueld/tests/fake_docker/environments.rs`, and `docker_integration.rs` |
| Operation transitions and failure classification | Core lifecycle tests and `piqueld/tests/fake_docker/`, by area: `controller.rs`, `rollouts.rs`, `jobs.rs` and others |
| HTTP lifecycle, preconditions, force, receipts, pagination | `piqueld/tests/api_contract/`, mainly `acceptance.rs`, `applications.rs` and `transport.rs` |
| The served OpenAPI document against its snapshot, its references, and route response statuses and media types against it | `piqueld/tests/api_contract/openapi.rs` |
| Persistence, restart recovery, migrations, transaction rollback | `piqueld/tests/persistence.rs` and `piqueld-store` unit tests |
| Transport errors, cancellation, redirects, decoding of successful responses by the typed client | `piqueld-client/tests/transports.rs`, `generated_contract.rs`, and browser transport tests |
| Data and runtime directory privacy, daemon exclusivity | `piqueld/tests/data_dir.rs`, `runtime_dir.rs`, and `daemon_exclusivity.rs` |
| CLI commands, output, exit codes, connection profiles | `piquelctl/tests/cli/`, by command group, and `profiles.rs` |
| Docker policy and complete observations | Docker adapter unit tests |
| Real Swarm health, drift repair, deletion, builds | `piqueld/tests/docker_integration.rs` through `just docker-test` |
| The fake Docker engine behaving like the real one | `piqueld/tests/support/docker_contract.rs`, run by `fake_docker/main.rs` and `docker_integration.rs` |
| Dashboard and passkey flows in a real browser | `tests/playwright` through `just test-playwright` |
