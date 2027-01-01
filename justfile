set positional-arguments

# CI's quick checks for only what changed; `validate` runs everything.
default: check-changed

# Every local check CI runs, without modifying files.
validate: fmt-check lint-ci ts-check ts-audit standard lint check test doc doc-test audit unused openapi-check check-wasm test-playwright docs

build:
    @cargo build --workspace --locked

# Native CLI validation on Linux and macOS.
validate-cli:
    @cargo clippy --locked --package piquelctl --package piqueld-client --package piqueld-core --all-targets --all-features -- -D warnings
    @cargo nextest run --locked --package piquelctl --package piqueld-client --package piqueld-core
    @cargo test --locked --doc --package piqueld-client --package piqueld-core

build-cli:
    @cargo build --release --locked --package piquelctl

[private]
build-cli-dev:
    @cargo build --locked --package piquelctl

run *ARGS:
    @cargo run --locked --package piquelctl -- "$@"

daemon *ARGS:
    @cargo run --locked --package piqueld --bin piqueld -- "$@"

fmt:
    @cargo fmt --all

# Checks formatting without modifying sources; `fmt` applies it.
fmt-check:
    @cargo fmt --all -- --check

# Lints the GitHub workflows and the shell scripts.
lint-ci:
    @actionlint
    @shellcheck scripts/*.sh apps/piqueld/selinux/*.sh apps/site/install.sh

# Clippy, warnings denied: workspace, wasm32, each crate alone; then Dylint, workspace and wasm32.
lint *ARGS:
    #!/usr/bin/env bash
    set -euo pipefail
    packages=() wasm=false
    parse() {
        while (( $# > 0 )); do
            case $1 in
                --package=*) packages+=("${1#--package=}") ;;
                --package | -p) packages+=("${2:?$1 needs a crate}"); shift ;;
                *) echo "lint takes only --package <crate> arguments, not $1" >&2; exit 2 ;;
            esac
            shift
        done
    }
    parse "$@"
    if (( ${#packages[@]} == 0 )); then
        together=(--workspace) wasm=true
    else
        together=("${packages[@]/#/--package=}")
        for package in "${packages[@]}"; do
            case $package in piqueld-ui | piqueld-client) wasm=true ;; esac
        done
    fi
    cargo clippy --locked "${together[@]}" --all-targets --all-features -- -D warnings
    if $wasm; then
        cargo clippy --locked --target wasm32-unknown-unknown --package piqueld-ui --package piqueld-client -- -D warnings
    fi
    cargo xtask standard lint-crates "$@"
    export CARGO_NET_GIT_FETCH_WITH_CLI=true DYLINT_RUSTFLAGS='-D warnings'
    cargo dylint --all -- --locked "${together[@]}" --all-targets --all-features
    if $wasm; then
        cargo dylint --all -- --locked --target wasm32-unknown-unknown --package piqueld-ui --package piqueld-client
    fi

check:
    @cargo check --locked --workspace --all-targets

# Compiles the browser transport, which no host-target recipe reaches.
check-wasm:
    @rustup target add wasm32-unknown-unknown
    @cargo check --locked --package piqueld-client --all-targets --target wasm32-unknown-unknown

# Runs the transport tests in a headless browser (needs a WebDriver).
test-wasm:
    @rustup target add wasm32-unknown-unknown
    @WASM_BINDGEN_TEST_ONLY_WEB=1 CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner cargo test --locked --package piqueld-client --lib --target wasm32-unknown-unknown

# Runs nextest; ARGS, such as `--package piquelctl`, replace `--workspace`.
test *ARGS='--workspace':
    @cargo nextest run --locked --all-features "$@"

# ARGS, such as `--package piqueld-core`, replace `--workspace`.
doc-test *ARGS='--workspace':
    @cargo test --locked --doc --all-features "$@"

# Runs `test` under coverage, reporting to target/llvm-cov/html.
coverage *ARGS:
    @cargo xtask coverage "$@"

# Advisories, licenses, bans and sources (deny.toml).
audit:
    @cargo deny check

# Dependencies a crate declares but never names.
unused:
    @cargo machete

# Rustdoc, private items included, which public ones may link to; ARGS replace `--workspace`.
doc *ARGS='--workspace':
    @RUSTDOCFLAGS='-D warnings -A rustdoc::private_intra_doc_links' cargo doc --locked --no-deps --all-features --document-private-items "$@"

# Checks the generated artifacts against freshly generated ones.
openapi-check:
    @cargo run --locked --package piqueld --example generate_openapi -- --check
    @cargo run --locked --package piquelctl --example cli_reference -- --check

# The published crates on `rust-version`'s Rust, through rustup, not Nix's cargo.
msrv:
    @cargo xtask standard msrv

# The engineering standard's rules; `cargo xtask standard rules` lists them.
standard:
    @cargo xtask standard

# CI's quick checks for what changed since the merge base with origin/main, or
# the branch given.
check-changed *ARGS:
    @cargo xtask check-changed "$@"

# Publishes the crates to crates.io, with the prebuilt dashboard the published
# daemon embeds; see docs/dev/releasing.md. ARGS go on to `cargo publish`,
# such as `--dry-run`.
publish *ARGS:
    @cargo xtask publish "$@"

# Builds the static release archive the install script installs, and its
# checksums, into target/dist; see docs/dev/releasing.md. Needs musl-gcc.
dist:
    @cargo xtask dist

# Releases a version from the latest main, by default the next minor one, such
# as `just release 0.2.1`, from its version pull request to its tag; see
# docs/dev/releasing.md. `--dry-run` packages the crates and prints the rest.
release *ARGS:
    @cargo xtask release "$@"

nightly:
    @gh workflow run release-checks.yml --ref main -f nightly=true

# Type-checks the dashboard and client for wasm32.
ui-check:
    @cargo check --locked --target wasm32-unknown-unknown --package piqueld-client --package piqueld-ui

# Release daemon and CLI with the dashboard embedded.
build-embedded:
    @cargo build --release --package piqueld --package piquelctl --bin piqueld --bin piquelctl --features embedded-ui --locked

daemon-embedded *ARGS:
    @cargo run --locked --package piqueld --bin piqueld --features embedded-ui -- "$@"

# Isolated development instance for this worktree (docs/dev/development.md).
dev *ARGS:
    @cargo xtask dev "$@"

# Prepares a new worktree; T3 Code runs it (t3.json).
setup-worktree:
    #!/usr/bin/env bash
    set -euo pipefail
    # Worktrees are often created together: build on half the CPUs unless
    # `build.jobs` is set (`config get` is unstable, hence RUSTC_BOOTSTRAP).
    if ! RUSTC_BOOTSTRAP=1 cargo -Zunstable-options config get build.jobs >/dev/null 2>&1; then
        export CARGO_BUILD_JOBS="$(( ($(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null || echo 1) + 1) / 2 ))"
    fi
    just dev config
    if [[ $(uname -s) == Darwin ]]; then
        nice -n 10 just build-cli-dev
    else
        nice -n 10 just build
    fi

# piquelctl from this worktree, connected to its development instance.
ctl *ARGS:
    @cargo xtask dev ctl "$@"

# Generates the OpenAPI document, client, schemas, references and manual pages.
generate:
    @cargo run --locked --package piqueld --example generate_openapi
    @cargo run --locked --package piquelctl --example cli_reference

# Builds the documentation book and checks its links offline.
docs:
    @cargo xtask standard docs

nix-check:
    @nix flake check --no-build --all-systems --no-allow-import-from-derivation

# Serves the documentation book on localhost, rebuilding it on every change.
docs-serve *ARGS:
    @mdbook serve "$@"

# Docker integration tests on a throwaway engine; see `docker-test --help`.
docker-test *ARGS:
    @cargo xtask docker-test "$@"

setup-typescript:
    @pnpm install --frozen-lockfile --ignore-scripts

ts-check: setup-typescript
    @pnpm check
    @just client-pack

client-pack:
    @node packages/piqueld-client/release/pack.ts

ts-fmt: setup-typescript
    @pnpm fmt

ts-audit:
    @pnpm audit --audit-level=moderate

[doc("Update the TypeScript lockfile after editing package manifests.")]
ts-install:
    @pnpm install --ignore-scripts

[doc("Pin a dependency in a TypeScript package, e.g. just ts-add mobile <dependency>.")]
ts-add package dependency:
    @pnpm --filter "@piqueld/$1" --fail-if-no-match add --save-exact --ignore-scripts "$2"

[doc("Build and run the iOS app. See just mobile for subcommands.")]
mod mobile 'apps/piqueld-mobile/mobile.just'

# Development-only setup: pinned JS packages and a containerized browser.
setup-playwright: setup-typescript
    @docker pull "mcr.microsoft.com/playwright:v$(node -p 'require("./tests/playwright/package.json").devDependencies["@playwright/test"]')-noble"

test-playwright *ARGS: build-playwright
    @cargo xtask playwright "$@"

# Regenerates the dashboard screenshots in docs/images and apps/site.
docs-screenshots *ARGS: build-playwright
    @cargo xtask playwright --config screenshots.config.ts "$@"

[private]
build-playwright: build-cli-dev
    @cargo build --locked --package piqueld --features embedded-ui --example browser_fixture
    @pnpm --dir tests/playwright typecheck

settle-worktree:
    #!/usr/bin/env bash
    set -euo pipefail
    [[ -f .git ]] || exit 0
    git_dir=$(git rev-parse --absolute-git-dir)
    common=$(git rev-parse --path-format=absolute --git-common-dir)
    [[ "$git_dir" != "$common" ]] || exit 0
    just dev stop
    command -v flock >/dev/null || exit 0
    for dir in target target-ui target-probe; do
        tag="$dir/CACHEDIR.TAG"
        [[ ! -L "$dir" && -f "$tag" && ! -L "$tag" ]] || continue
        grep -q '^Signature: 8a477f597d28d172789f06886806bc55' "$tag" || continue
        tracked=$(git ls-files -- "$dir")
        [[ -z "$tracked" ]] || continue
        for lock in "$dir"/*/.cargo-lock "$dir"/*/*/.cargo-lock; do
            profile=${lock%/*}
            [[ -f "$lock" && ! -L "$lock" && ! -L "$profile" && ! -L "${profile%/*}" ]] || continue
            (
                flock -n 9 || exit 0
                if [[ -e "$profile/.cargo-build-lock" ]]; then
                    [[ -f "$profile/.cargo-build-lock" && ! -L "$profile/.cargo-build-lock" ]] || exit 0
                    exec 8<"$profile/.cargo-build-lock"
                    flock -n 8 || exit 0
                fi
                rm -rf -- "$profile"/{.fingerprint,build,deps,examples,incremental}
            ) 9<"$lock"
        done
    done
