{
  description = "Agentaps desktop client and development shell";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { nixpkgs, rust-overlay, ... }:
    let
      inherit (nixpkgs) lib;
      manifest = (lib.importTOML ./Cargo.toml).package;
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forSystems =
        f:
        lib.genAttrs systems (
          system:
          let
            pkgs = nixpkgs.legacyPackages.${system};
            environment = import ./nix/environment.nix { inherit pkgs lib; };
            rustBin = rust-overlay.lib.mkRustBin { } pkgs;
            rust = rustBin.${environment.rust.channel}.${environment.rust.version}.minimal;
          in
          f pkgs environment rust
        );
    in
    {
      packages = forSystems (
        pkgs: environment: rust:
        let
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rust;
            rustc = rust;
          };
          isLinux = pkgs.stdenv.hostPlatform.isLinux;
          agentaps = rustPlatform.buildRustPackage {
            pname = manifest.name;
            inherit (manifest) version;
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./src
                ./crates
                ./assets
                ./skills
                ./themes
                ./licenses
                ./LICENSE
                ./README.md
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;

            inherit (environment) buildInputs;
            nativeBuildInputs = [
              pkgs.pkg-config
            ]
            ++ lib.optionals isLinux [
              pkgs.qt6.wrapQtAppsHook
              pkgs.wrapGAppsHook4
            ];
            nativeCheckInputs = [
              pkgs.gitMinimal
              pkgs.writableTmpDirAsHomeHook
            ]
            ++ lib.optional isLinux pkgs.dbus;
            # GPUI only records the element bounds used by UI tests with debug assertions.
            checkType = "debug";
            env.CARGO_PROFILE_TEST_DEBUG = "0";
            doInstallCheck = true;
            nativeInstallCheckInputs = [ pkgs.versionCheckHook ];

            # Keep dynamically loaded graphics libraries local to Agentaps and its theme probes.
            dontWrapQtApps = true;
            dontWrapGApps = true;
            postFixup = lib.optionalString isLinux ''
              patchelf --add-rpath "${environment.env.LD_LIBRARY_PATH}" "$out/bin/agentaps"
              wrapQtApp "$out/bin/agentaps" "''${gappsWrapperArgs[@]}" \
                --suffix XDG_DATA_DIRS : "${pkgs.mesa}/share"
            '';

            meta = {
              inherit (manifest) description;
              mainProgram = manifest.name;
              license = lib.licenses.asl20;
              homepage = manifest.metadata.packager.homepage;
            };
          };
        in
        {
          inherit agentaps;
          default = agentaps;
        }
      );

      devShells = forSystems (
        pkgs: environment: rust: {
          default = pkgs.mkShell {
            inherit (environment) buildInputs shellHook env;
            packages = environment.tools ++ [
              (rust.override {
                inherit (environment.rust) targets;
                extensions = [
                  "clippy"
                  "rustfmt"
                  "rust-analyzer"
                ];
              })
            ];
          };
        }
      );
    };
}
