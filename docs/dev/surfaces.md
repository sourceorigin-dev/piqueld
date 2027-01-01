# Surfaces

For each place a feature appears, follow a single example from setting
a value to reading it back, changing it and removing it. Check the
permission needed at each step. If saving and deploying are separate,
verify what a user sees between them.

For example, a service option can appear in the manifest, a dashboard
editor, a CLI command and the API. Trace it through the
[module boundaries](architecture/dependency-flow.md) and pick the
[tests for those contracts](contract-coverage.md).

A feature reaches every surface it applies to. Before handing back a feature,
walk this list and say which entries applied:

- **Dashboard**: `apps/piqueld-ui`.
- **iPhone**: For each dashboard workflow you change, record the
  [iPhone support decision](mobile-workflows.md#update-the-inventory)
  and check the same permissions in `apps/piqueld-mobile`.
- **CLI**: a `piquelctl` command.
- **Manifest**: its types in `piqueld-core`.
- **HTTP API**: the daemon's endpoint, the permission it requires
  (`docs/dev/architecture/authorization.md`), and the OpenAPI document and
  generated client.
- **Daemon configuration**: `piqueld-config`, and the NixOS module,
  `nix/module.nix` (`nix/cli-module.nix` for `piquelctl` profiles).
- **Documentation**: each surface in the user guide, and its screenshots.

`just generate` writes the OpenAPI document, the Rust client, the TypeScript
client's API types and routes, the JSON Schemas, the
manifest, configuration and command references and the manual pages in `man/`,
and `just openapi-check` fails while one is stale.

A way in needs a way out and a way to see it: create needs delete, enable
needs disable, pause needs resume, and each state shows in `piquelctl` and the
dashboard.

A refactor changes none of the surfaces: the OpenAPI document, the manifest,
the CLI's help and output, the NixOS module's options and output, and the
names and labels of what piqueld creates in Docker stay as they were.
