# Getting started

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

Run CI's quick checks for what changed since `origin/main`:

```console
just
```

`just validate` runs most of CI's checks on the whole workspace: formatting,
lints, the TypeScript workspace's checks, the standard, compilation (for wasm32 too), tests, documentation tests,
dependency audits and unused dependencies, crate boundaries, the freshness of the checked-in generated files, the
Playwright browser tests (run `just setup-playwright` first) and the book.
Neither modifies a file. Some checks run separately, such as the browser
transport tests, the Docker test suites and the documentation screenshots;
see [automated validation](validation.md).
Regenerate the generated files in dependency order with:

```console
just generate
```

See [automated validation](validation.md) for what each check runs and the CI
jobs, [development instances](development.md) to run piqueld while you work,
and [contract coverage](contract-coverage.md) for where tests live.

Client generation is implemented in Rust with Progenitor. Ordinary Cargo builds
use the checked-in client without compiling the generator. See
[client generation](https://github.com/sourceorigin-dev/piqueld/blob/main/tools/client-codegen/README.md) for the shared contract
mappings and the handwritten requests.

The optional privileged Docker qualification uses an isolated Docker-in-Docker
daemon:

```console
just docker-test
```

Both `just test` and `just docker-test` use nextest and emit JUnit XML at
`target/nextest/<profile>/junit.xml` (`default` locally). CI selects separate
`ci` and `docker-ci` profiles, runs all selected tests even after failures,
and preserves reports as workflow artifacts when tests fail. Doc and browser checks use
separate runners and are not included in these nextest reports.

The reproducible Nix package can be built with `nix build`; use `nix develop`
for the development shell.
