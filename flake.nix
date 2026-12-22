{
  description = "piqueld packages and development environment";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  inputs.crane.url = "github:ipetkov/crane";
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs =
    {
      self,
      nixpkgs,
      crane,
      rust-overlay,
    }:
    let
      supportedSystems = [
        "x86_64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = nixpkgs.lib.genAttrs supportedSystems;
      pkgsFor = system: nixpkgs.legacyPackages.${system}.extend (import rust-overlay);
      # The toolchain rust-toolchain.toml names, with its components and
      # targets. Its channel is `stable`, which Nix resolves to the stable
      # Rust of the locked rust-overlay, not today's as rustup does.
      toolchainFor = pkgs: pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
    in
    {
      nixosModules = {
        piqueld = { lib, pkgs, ... }: {
          imports = [ ./nix/module.nix ];
          services.piqueld.package = lib.mkDefault self.packages.${pkgs.stdenv.hostPlatform.system}.combined;
        };
        # A build machine's BuildKit daemon, and a build registry, on the
        # same machine or separate ones; not part of `default`.
        piqueld-builder = ./nix/builder-module.nix;
        piqueld-registry = ./nix/registry-module.nix;
        piquelctl = { lib, pkgs, ... }: {
          imports = [ ./nix/cli-module.nix ];
          programs.piquelctl.package = lib.mkDefault self.packages.${pkgs.stdenv.hostPlatform.system}.cli;
        };
        default =
          { config, lib, ... }:
          {
            imports = [
              self.nixosModules.piqueld
              self.nixosModules.piquelctl
            ];
            programs.piquelctl.enable = lib.mkDefault config.services.piqueld.enable;
          };
      };

      darwinModules.piquelctl = self.nixosModules.piquelctl;

      # The VM tests of the NixOS modules, which need KVM.
      checks.x86_64-linux = {
        piqueld = (pkgsFor "x86_64-linux").testers.runNixOSTest (
          import ./nix/tests/piqueld.nix { modules = [ self.nixosModules.default ]; }
        );
        piqueld-managed = (pkgsFor "x86_64-linux").testers.runNixOSTest (
          import ./nix/tests/managed.nix { modules = [ self.nixosModules.default ]; }
        );
        piqueld-builder = (pkgsFor "x86_64-linux").testers.runNixOSTest (
          import ./nix/tests/builder.nix {
            modules = [
              self.nixosModules.piqueld-builder
              self.nixosModules.piqueld-registry
            ];
          }
        );
      };

      packages = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
          lib = pkgs.lib;
          craneLib = (crane.mkLib pkgs).overrideToolchain toolchainFor;
          # Keep documentation and workflow edits out of package source hashes.
          src = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              (lib.fileset.difference ./apps ./apps/piqueld-mobile)
              ./crates
              # A workspace member, so Cargo needs it to build anything.
              ./tools/xtask
              ./examples
            ];
          };
          commonArgs = {
            inherit src;
            # The workspace version, which every crate shares.
            version = (lib.importTOML ./Cargo.toml).workspace.package.version;
            cargoVendorDir = craneLib.vendorCargoDeps { inherit src; };
            nativeBuildInputs = lib.optionals pkgs.stdenv.isLinux [
              pkgs.cmake
              pkgs.lld
              pkgs.pkg-config
              pkgs.rustPlatform.bindgenHook
            ];
            buildInputs = [ pkgs.openssl ];
            DATABASE_URL = "sqlite::memory:";
            # Rust validation runs outside Nix; package builds only produce the
            # requested binaries.
            doCheck = false;
            # The host's target; the dashboard overrides it with wasm32.
            CARGO_BUILD_TARGET = pkgs.stdenv.hostPlatform.rust.rustcTarget;
            # Keep release optimization, but avoid repeating whole-program LTO
            # for every package and test executable in native Nix builds.
            CARGO_PROFILE_RELEASE_LTO = "false";
          };
          # These artifacts feed builds, never `cargo check`. Crane's default
          # check pass compiles a separate set of metadata we don't use.
          buildDepsOnly =
            args:
            craneLib.buildDepsOnly (
              args
              // {
                buildPhaseCargoCommand = "cargoWithProfile build ${args.cargoExtraArgs}";
              }
            );
          cliDeps = buildDepsOnly (
            commonArgs
            // {
              pname = "piqueld-cli";
              cargoExtraArgs = "--locked --package piquelctl";
            }
          );
          daemonDeps = buildDepsOnly (
            commonArgs
            // {
              pname = "piqueld-daemon";
              cargoExtraArgs = "--locked --package piqueld --package piquelctl --features embedded-ui";
            }
          );
          # The workspace with only `members` real and every other member
          # replaced by crane's dummy, which depends on manifests alone. A
          # package built from it rebuilds only when those members change.
          # Named like `src` so crane unpacks both into the same build path,
          # which its dependency artifacts' fingerprints require.
          memberSources =
            members:
            pkgs.runCommand "source" { } ''
              cp -r --no-preserve=mode ${craneLib.mkDummySrc { inherit src; }} $out
              cp -r --no-preserve=mode ${
                lib.fileset.toSource {
                  root = ./.;
                  fileset = lib.fileset.unions members;
                }
              }/. $out
            '';
          # The dashboard module the daemon embeds, built on its own so its
          # dependencies stay cached and daemon-only changes don't recompile
          # it. The daemon build script reads it from PIQUELD_DASHBOARD_WASM.
          # Like the build script's nested build, it ignores the release LTO
          # override.
          dashboardArgs = removeAttrs commonArgs [ "CARGO_PROFILE_RELEASE_LTO" ] // {
            pname = "piqueld-dashboard";
            cargoExtraArgs = "--locked --package piqueld-ui";
            CARGO_BUILD_TARGET = "wasm32-unknown-unknown";
            CARGO_PROFILE = "dashboard";
          };
          dashboard = craneLib.buildPackage (
            dashboardArgs
            // {
              # Only the dashboard's own crates are real; the rest of the
              # workspace is crane's dummy, so daemon changes keep it cached.
              src = memberSources [
                # The real root manifest: members inherit its lints.
                ./Cargo.toml
                ./apps/piqueld-ui
                ./crates/piqueld-client
                ./crates/piqueld-core
                ./crates/piqueld-probe
              ];
              cargoArtifacts = buildDepsOnly dashboardArgs;
              installPhaseCommand = ''
                install -Dm644 target/wasm32-unknown-unknown/dashboard/piqueld-ui.wasm \
                  "$out/piqueld-ui.wasm"
              '';
            }
          );
          # Each binary's manual page, which `just generate` writes.
          manPages = {
            piqueld = ./man/piqueld.8;
            piquelctl = ./man/piquelctl.1;
          };
          mkPackage =
            {
              name,
              binaries,
              withUi,
              cargoArtifacts,
            }:
            let
              withDaemon = builtins.elem "piqueld" binaries;
              args =
                commonArgs
                // {
                  pname = name;
                  cargoExtraArgs =
                    "--locked "
                    + lib.concatMapStringsSep " " (binary: "--package ${binary}") binaries
                    + lib.optionalString withUi " --features embedded-ui";
                }
                # The commit the binaries report, and when it was made
                # (piqueld_core::version), which tell an installation whether
                # its channel has a newer build. A dirty tree has no revision,
                # so it gets neither. Only the packages get them, so the
                # dependency builds stay cached, but each commit rebuilds the
                # packages.
                // lib.optionalAttrs (self ? rev) {
                  PIQUELD_BUILD_COMMIT = self.rev;
                  PIQUELD_BUILD_COMMIT_TIME = toString self.lastModified;
                }
                // lib.optionalAttrs withUi { PIQUELD_DASHBOARD_WASM = "${dashboard}/piqueld-ui.wasm"; };
            in
            craneLib.buildPackage (
              args
              // {
                inherit cargoArtifacts;
                meta.mainProgram = builtins.head binaries;
                cargoBuildExtraArgs = lib.concatMapStringsSep " " (binary: "--bin ${binary}") binaries;
                nativeBuildInputs =
                  commonArgs.nativeBuildInputs
                  ++ [ pkgs.installShellFiles ]
                  ++ lib.optional withDaemon pkgs.makeWrapper;
                installPhaseCommand = ''
                  ${lib.concatMapStringsSep "\n" (
                    binary:
                    ''install -Dm755 "target/${args.CARGO_BUILD_TARGET}/release/${binary}" "$out/bin/${binary}"''
                  ) binaries}
                  ${lib.optionalString withDaemon ''
                    install -Dm644 examples/piqueld.toml \
                      "$out/share/piqueld/piqueld.example.toml"
                  ''}
                '';
                postInstall =
                  lib.concatMapStrings (binary: "installManPage ${manPages.${binary}}\n") binaries
                  + lib.optionalString withDaemon ''
                    wrapProgram "$out/bin/piqueld" --prefix PATH : ${
                      lib.makeBinPath [
                        pkgs.git
                        pkgs.docker-client
                      ]
                    }
                  ''
                  # The scripts come from running piquelctl, so only a native build makes them.
                  +
                    lib.optionalString
                      (
                        builtins.elem "piquelctl" binaries && pkgs.stdenv.buildPlatform.canExecute pkgs.stdenv.hostPlatform
                      )
                      ''
                        installShellCompletion --cmd piquelctl \
                          --bash <("$out/bin/piquelctl" completions bash) \
                          --fish <("$out/bin/piquelctl" completions fish) \
                          --zsh <("$out/bin/piquelctl" completions zsh)
                      '';
              }
            );
        in
        {
          cli = mkPackage {
            name = "piqueld-cli";
            binaries = [ "piquelctl" ];
            withUi = false;
            cargoArtifacts = cliDeps;
          };
          # The daemon depends on Linux; macOS exposes only the CLI.
          default =
            if pkgs.stdenv.isDarwin then self.packages.${system}.cli else self.packages.${system}.combined;
        }
        // lib.optionalAttrs pkgs.stdenv.isLinux {
          inherit dashboard;
          daemon = mkPackage {
            name = "piqueld-daemon";
            binaries = [ "piqueld" ];
            withUi = false;
            cargoArtifacts = daemonDeps;
          };
          combined = mkPackage {
            name = "piqueld";
            binaries = [
              "piqueld"
              "piquelctl"
            ];
            withUi = true;
            cargoArtifacts = daemonDeps;
          };
        }
      );

      devShells = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
          # `just docs`: builds the xtask, which builds the documentation
          # book and checks its links.
          docsTools = with pkgs; [
            (toolchainFor pkgs)
            git
            just
            mdbook
            lychee
          ];
        in
        {
          # Only the documentation tools, for the `docs` CI job.
          docs = pkgs.mkShell { packages = docsTools; };
          # The mobile app's Android builds: the SDK and NDK React Native
          # needs, an emulator, and JDK 17. It exists only once the Android SDK
          # licence is accepted, as docs/dev/mobile.md says, so `nix flake
          # check` works without it.
          ${if builtins.getEnv "NIXPKGS_ACCEPT_ANDROID_SDK_LICENSE" == "1" then "android" else null} =
            let
              sdk =
                (pkgs.androidenv.composeAndroidPackages {
                  platformVersions = [ "37.0" ];
                  buildToolsVersions = [
                    "37.0.0"
                    "36.0.0"
                  ];
                  ndkVersions = [ "27.1.12297006" ];
                  cmakeVersions = [ "3.22.1" ];
                  includeNDK = true;
                  includeEmulator = true;
                  includeSystemImages = true;
                  systemImageTypes = [ "google_apis" ];
                  abiVersions = [ (if pkgs.stdenv.hostPlatform.isAarch64 then "arm64-v8a" else "x86_64") ];
                  platformToolsVersion = "37.0.0";
                }).androidsdk;
              home = "${sdk}/libexec/android-sdk";
            in
            pkgs.mkShell {
              packages = with pkgs; [
                sdk
                jdk17
                just
                nodejs
                pnpm
              ];
              ANDROID_HOME = home;
              JAVA_HOME = pkgs.jdk17.home;
              # Gradle's own aapt2 is a dynamically linked download, which
              # NixOS can't run without nix-ld.
              GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${home}/build-tools/37.0.0/aapt2";
            };
          default = pkgs.mkShell {
            packages =
              with pkgs;
              docsTools
              ++ [
                # `just coverage`, with the toolchain's llvm-tools.
                cargo-llvm-cov
                cargo-nextest
                curl
                # `just lint-ci`.
                actionlint
                shellcheck
                # `just generate` and `just openapi-check`: the Playwright
                # tests' API types.
                nodejs
                pnpm
                pkg-config
                openssl
              ]
              ++ lib.optionals stdenv.isLinux [
                cargo-deny
                cargo-machete
                docker-client
                cmake
                lld
                util-linux
                # Only for `just test-wasm`'s browser test runner; the daemon
                # build script binds the dashboard without the CLI.
                wasm-bindgen-cli_0_2_126
              ];
          };
        }
      );

      formatter = forAllSystems (system: nixpkgs.legacyPackages.${system}.nixfmt);
    };
}
