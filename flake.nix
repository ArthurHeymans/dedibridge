{
  description = "DediBridge host tools and firmware";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      ...
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ];
          };
          inherit (pkgs) lib;
          version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;
          src = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./.cargo
              ./crates
              ./tools
              ./xtask
              (lib.fileset.fileFilter (
                file:
                builtins.any file.hasExt [
                  "rs"
                  "toml"
                  "json"
                  "x"
                ]
              ) ./boards)
            ];
          };
          stable = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          # The custom CH32 target needs nightly Cargo, rust-src and rust-lld.
          nightly = pkgs.rust-bin.fromRustupToolchainFile ./boards/ch32v307/rust-toolchain.toml;
          rustPlatform =
            toolchain:
            pkgs.makeRustPlatform {
              cargo = toolchain;
              rustc = toolchain;
            };
          cargoDeps = pkgs.rustPlatform.importCargoLock {
            lockFile = ./Cargo.lock;
            outputHashes = {
              "ch32-hal-0.1.0" = "sha256-qyt+GNPChMjuL/YXzgMQKleKEblrAAz1qADm8cvxWs8=";
              "ch32-hal-0.1.0-h417" = "sha256-Xwi7xgpYNhbC5fYbsWrVJ3qvBQvcqdecYkLD/f4E6Ao=";
              "ch32-metapac-0.3.0" = "sha256-M0ik/jDadePjMrfDpGg9bx3ZuvqfOhcmcqzz4BfWw5A=";
            };
          };
          # Recent rust-src distributions include their own vendored crates.
          # Include them in Cargo's offline source replacement for -Zbuild-std.
          # Keep the directory name used by importCargoLock's relative config.
          nightlyCargoDeps = pkgs.runCommand "cargo-vendor-dir" { } ''
            mkdir -p "$out"
            cp -rs ${cargoDeps}/. "$out/"
            for crate in ${nightly}/lib/rustlib/src/rust/library/vendor/*; do
              if [ ! -e "$out/$(basename "$crate")" ]; then
                ln -s "$crate" "$out/"
              fi
            done
          '';
          meta = {
            homepage = "https://github.com/ArthurHeymans/dedibridge";
            license = with lib.licenses; [
              mit
              asl20
            ];
            platforms = systems;
          };
          firmware =
            {
              board,
              target,
              toolchain ? stable,
              profile ? "release",
              extraFlags ? [ ],
              deps ? cargoDeps,
            }:
            (rustPlatform toolchain).buildRustPackage {
              pname = "dedi-${board}";
              inherit version src meta;
              cargoDeps = deps;
              # Each board must have a separate feature graph and target.
              buildPhase = ''
                runHook preBuild
                cargo build --offline --locked --profile ${profile} -j "$NIX_BUILD_CORES" \
                  -p dedi-${board} --target ${target} ${lib.escapeShellArgs extraFlags}
                runHook postBuild
              '';
              installPhase = ''
                runHook preInstall
                mkdir -p "$out"
                cp target/${lib.removeSuffix ".json" (baseNameOf target)}/${profile}/dedi-${board} \
                  "$out/dedi-${board}.elf"
                runHook postInstall
              '';
              # Bare-metal ELFs cannot be tested or processed as host executables.
              doCheck = false;
              dontStrip = true;
              dontPatchELF = true;
              auditable = false;
            };
        in
        rec {
          dedibridgectl = (rustPlatform stable).buildRustPackage {
            pname = "dedibridgectl";
            inherit version src cargoDeps;
            cargoBuildFlags = [
              "-p"
              "dedibridgectl"
            ];
            cargoTestFlags = [
              "-p"
              "dedi-protocol"
              "-p"
              "dedi-core"
              "-p"
              "dedibridgectl"
              "-p"
              "xtask"
            ];
            meta = meta // {
              mainProgram = "dedibridgectl";
            };
          };
          rp2040 = firmware {
            board = "rp2040";
            target = "thumbv6m-none-eabi";
          };
          stm32f103 = firmware {
            board = "stm32f103";
            target = "thumbv7m-none-eabi";
            profile = "small";
          };
          ch32v307 = firmware {
            board = "ch32v307";
            target = "boards/ch32v307/riscv32imfc-unknown-none-elf.json";
            toolchain = nightly;
            deps = nightlyCargoDeps;
            extraFlags = [
              "-Zbuild-std=core"
              "-Zjson-target-spec"
            ];
          };
          ch32h417 = firmware {
            board = "ch32h417";
            target = "boards/ch32h417/riscv32imafc-unknown-none-elf.json";
            toolchain = nightly;
            deps = nightlyCargoDeps;
            extraFlags = [
              "-Zbuild-std=core"
              "-Zjson-target-spec"
            ];
          };
          firmware-bundle =
            pkgs.runCommand "dedibridge-firmware-${version}"
              {
                nativeBuildInputs = [ pkgs.elf2uf2-rs ];
              }
              ''
                mkdir -p "$out"
                cp ${rp2040}/*.elf ${stm32f103}/*.elf ${ch32v307}/*.elf ${ch32h417}/*.elf "$out/"
                elf2uf2-rs "$out/dedi-rp2040.elf" "$out/dedi-rp2040.uf2"
              '';
          default = pkgs.runCommand "dedibridge-${version}" { } ''
            mkdir -p "$out/bin" "$out/share/dedibridge"
            ln -s ${dedibridgectl}/bin/dedibridgectl "$out/bin/"
            ln -s ${firmware-bundle}/* "$out/share/dedibridge/"
          '';
        }
      );

      checks = forAllSystems (system: {
        inherit (self.packages.${system}) default;
      });
    };
}
