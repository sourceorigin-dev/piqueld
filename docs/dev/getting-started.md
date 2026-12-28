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

Run `nix develop` at the repository root for the pinned tools, or use
the Rust toolchain and targets in `rust-toolchain.toml`. A daemon build
embeds a static health probe built for `x86_64-unknown-linux-musl`.
Building the dashboard also needs
`wasm32-unknown-unknown`. Generation needs Node.js and pnpm.

For Rust changes, `just lint` and `just check-changed` also need
`cargo-dylint`, `dylint-link` and the nightly toolchain from the
[CI setup](https://github.com/sourceorigin-dev/piqueld/blob/main/.github/workflows/ci.yml).
Install those separately from the Nix shell.

For [CLI development on macOS](../user/reference/cli.md#macos-support),
run `just validate-cli`. To work on the daemon and dashboard, follow
the [worktree quickstart](quickstart.md).

## Check a change

From the checkout root, run `just setup-typescript` once before checking
changes that reach the daemon or CLI, including edits to their dependencies.
The `just openapi-check` step needs the workspace packages even for Rust edits.

Check the whole change, including uncommitted files, since the merge
base with `origin/main`.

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
`target/nextest/<profile>/`. The local profile is `default`. CI uploads the
`ci` and `docker-ci` reports only when the corresponding job fails.
Doc and browser tests have separate runners.

Build the Nix package with `nix build`. For publishing, follow the
[release procedure](releasing.md).
