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
