export EXPO_NO_TELEMETRY := "1"

[default]
_list:
    @just --list mobile

_setup:
    @just setup-typescript

[doc("Build and run piqueld in the iOS simulator and start the development server.")]
dev: _setup
    @pnpm exec expo run:ios

[doc("Choose a connected iPhone and run a signed debug build.")]
device: _setup
    @pnpm exec expo run:ios --device

[doc("Restart the development server for an installed debug build.")]
start: _setup
    @pnpm exec expo start

[doc("Bundle the iOS JavaScript and assets without Xcode.")]
bundle: _setup
    @pnpm exec expo export --platform ios

[doc("Replace the generated Xcode project after a native configuration change.")]
prebuild: _setup
    @CI=1 pnpm exec expo prebuild --platform ios --clean

[doc("Build an unsigned iOS simulator app without launching it.")]
ios: prebuild
    #!/usr/bin/env bash
    set -euo pipefail
    xcodebuild -workspace ios/piqueld.xcworkspace -scheme piqueld -configuration Debug \
        -sdk iphonesimulator -destination 'generic/platform=iOS Simulator' \
        -derivedDataPath ios/build CODE_SIGNING_ALLOWED=NO build
    echo "Built apps/piqueld-mobile/ios/build/Build/Products/Debug-iphonesimulator/piqueld.app"

[doc("Install a standalone Release build on a connected iPhone without starting Metro.")]
release: _setup
    @revision="$(git describe --always --exclude='*' --abbrev=12 --dirty)" && \
        EXPO_PUBLIC_PIQUELD_REVISION="$revision" pnpm exec expo run:ios --configuration Release --device --no-bundler

[doc("Build the disposable daemon for mobile and simulator tests.")]
build-fixture:
    #!/usr/bin/env bash
    set -euo pipefail
    cd ../..
    if [[ $(uname -s) == Darwin ]]; then
        export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER:-rust-lld}"
        export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER="${CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER:-rust-lld}"
    fi
    cargo build --locked --package piqueld --features fake-docker --example browser_fixture

[doc("Test mobile sign-in and requests against current and released HTTPS daemons.")]
test-daemon: _setup build-fixture
    #!/usr/bin/env bash
    set -euo pipefail
    cd ../..
    release=ac4929c15c05a0d5747a81ffa6885e9251b235c9
    git cat-file -e "$release^{commit}" || { echo "Fetch v0.3.0 first with git fetch origin tag v0.3.0" >&2; exit 1; }
    source_dir="$(mktemp -d)"
    trap 'rm -rf "$source_dir"' EXIT
    git archive "$release" | tar -x -C "$source_dir"
    examples=apps/piqueld/examples
    cp "$source_dir/$examples/browser_fixture.rs" "$source_dir/$examples/mobile_legacy.rs"
    git -C "$source_dir" apply --no-index "$PWD/apps/piqueld-mobile/test/v0.3.0.patch"
    mkdir "$source_dir/$examples/browser_fixture"
    cp "$examples/browser_fixture/mobile.rs" "$source_dir/$examples/browser_fixture/"
    cargo build --locked --manifest-path "$source_dir/Cargo.toml" --target-dir "${CARGO_TARGET_DIR:-target}/mobile-0.3.0" \
        --package piqueld --example mobile_legacy
    node --test --test-timeout=90000 'apps/piqueld-mobile/test/*.integration.ts'

[doc("Test the standalone Release on a disposable iPhone simulator, optionally by XCTest class.")]
test-ios suite="": _setup
    @node test/ios/run.ts {{quote(suite)}}
