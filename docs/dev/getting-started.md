# Getting started

Choose a task in your checkout. If you're here to run your own applications,
start with [installation](../user/getting-started/install.md) instead.

| Task | Start here | Check your change |
| --- | --- | --- |
| Edit this book | [Documentation](documentation.md) | `just docs` |
| Try a deployment locally | [Worktree quickstart](quickstart.md) | `just ctl status` |
| Change a command | [CLI contracts](contract-coverage.md) | `just test --package piquelctl` |
| Change the dashboard | [Browser development](architecture/dashboard.md#development) | `just ui-check` |
| Change a wire type | [Surfaces](surfaces.md) and [TypeScript packages](typescript.md) | `just generate`, then `just openapi-check` and `just ts-check` |
| Change stored state | [Add a migration](architecture/persistence.md#adding-a-migration) | `just test --package piqueld-store` |
| Add an MCP tool | [Tool recipe](architecture/agents.md#add-a-tool) | `just test --package piqueld every_tool_resolves` |

## Set up the toolchain

Use the Rust toolchain pinned in `rust-toolchain.toml`, with its
`wasm32-unknown-unknown` and `x86_64-unknown-linux-musl` targets: daemon
builds with `embedded-ui` embed a dashboard built for the first, and every
daemon build embeds a
[health probe](architecture/docker-reconciliation.md#http-health-probe) built for the
second. Generating the checked-in files, and checking they are fresh, also
needs Node.js and pnpm with the
[TypeScript workspace's](typescript.md) packages installed
(`just setup-typescript`).
Nix is optional; `nix develop`
provides a reproducible development shell and the flake contains deployable
packages. macOS supports the CLI on Apple Silicon: use
`just validate-cli` for CLI development and `nix build .#cli` for the Apple
Silicon Nix package.
See [macOS support](../user/reference/cli.md#macos-support) for development and
connecting to a Linux daemon. `just lint` also runs the standard's Dylint
lints, which need `cargo-dylint` and `dylint-link` and their nightly; see
[recipe notes](validation.md#recipe-notes).

## Check a change

Run this from the checkout root. It includes uncommitted changes since the
merge base with `origin/main`.

```console
just check-changed
```

Read the summary for the [checks left to CI](validation.md#checking-a-change).
For a workspace-wide change, run `just setup-playwright` once and then
`just validate`. The [Docker suites](validation.md#docker-test-suites)
run separately with `just docker-test` in an isolated engine.

## Regenerate a contract

1. Run `just setup-typescript` to install the workspace packages.
2. Edit the source definition. [Module boundaries](architecture/dependency-flow.md)
   shows which crate owns each part.
3. Run `just generate` from the root and review the diff, including the
   schemas and command help.
4. Run `just openapi-check` to verify that the generated files are up to
   date, then `just ts-check` to check the TypeScript consumers. For Rust
   transport and type mappings, see the
   [client generator](https://github.com/sourceorigin-dev/piqueld/blob/main/tools/client-codegen/README.md).

## Find test reports

`just test` and `just docker-test` write JUnit XML under
`target/nextest/<profile>/`. The local profile is `default`. CI keeps the
`ci` and `docker-ci` reports as artifacts, including on failure. Doc and
browser tests have separate runners.

Build the Nix package with `nix build`. For publishing, follow the
[release procedure](releasing.md).
