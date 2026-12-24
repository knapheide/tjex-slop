{
  description = "Tabular Json EXplorer: navigate json by interactively building a jq filter";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      forAllSystems = f: lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      cargoToml = lib.importTOML ./Cargo.toml;

      # Only the files cargo needs, so editing e.g. flake.nix or the CI config
      # does not trigger a rebuild.
      src = lib.fileset.toSource {
        root = ./.;
        fileset = lib.fileset.unions [
          ./Cargo.toml
          ./Cargo.lock
          ./README.md
          ./jq
          ./src
          ./tests
        ];
      };
    in
    {
      packages = forAllSystems (pkgs: {
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.tjex;
        tjex = pkgs.rustPlatform.buildRustPackage {
          pname = cargoToml.package.name;
          inherit (cargoToml.package) version;
          inherit src;
          cargoLock.lockFile = ./Cargo.lock;

          nativeBuildInputs = [ pkgs.makeWrapper ];
          nativeCheckInputs = with pkgs; [
            jq
            jaq
            gojq
          ];

          # Run the tests with every supported jq implementation, as CI does.
          # The tests write tjex's config file below $HOME.
          # The tests run with tjex's own default, jq, rather than jaq, as in CI
          # (cargo rebuilds what depends on the variable).
          preCheck = ''
            unset TJEX_DEFAULT_JQ_COMMAND
            export TJEX_REQUIRE_ALL_JQS=1
            export HOME=$(mktemp -d)
          '';

          # tjex includes its jq module from the store, instead of writing a
          # copy to ~/.local/share/tjex.
          # tjex runs jaq, unless the config sets `jq_command`.
          env = {
            TJEX_MODULE_DIR = "${placeholder "out"}/share/tjex";
            TJEX_DEFAULT_JQ_COMMAND = "jaq";
          };

          # Make jaq available, but after the user's PATH, so a jaq that is
          # already installed takes precedence.
          postInstall = ''
            install -Dm644 jq/tjex.jq $out/share/tjex/tjex.jq
            wrapProgram $out/bin/tjex --suffix PATH : ${lib.makeBinPath [ pkgs.jaq ]}
          '';

          meta = {
            inherit (cargoToml.package) description homepage;
            license = lib.licenses.mit;
            mainProgram = "tjex";
          };
        };
      });

      apps = forAllSystems (pkgs: {
        default = {
          type = "app";
          program = lib.getExe self.packages.${pkgs.stdenv.hostPlatform.system}.tjex;
        };
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ self.packages.${pkgs.stdenv.hostPlatform.system}.tjex ];
          packages = with pkgs; [
            cargo
            rustc
            clippy
            rustfmt
            rust-analyzer
            jq
            jaq
            gojq
          ];
        };
      });

      checks = forAllSystems (
        pkgs:
        let
          tjex = self.packages.${pkgs.stdenv.hostPlatform.system}.tjex;
        in
        {
          # Building the package runs `cargo test`.
          inherit tjex;

          fmt =
            pkgs.runCommand "tjex-fmt"
              {
                nativeBuildInputs = with pkgs; [
                  cargo
                  rustfmt
                ];
              }
              ''
                cd ${src}
                cargo fmt --check
                touch $out
              '';

          # The binary includes the module from the store copy installed next
          # to it, and that copy is the module the binary was built with.
          module = pkgs.runCommand "tjex-module" { } ''
            module=${tjex}/share/tjex/tjex.jq
            ${lib.getExe tjex} --print-module | cmp - $module
            grep -qF ${tjex}/share/tjex ${tjex}/bin/.tjex-wrapped
            touch $out
          '';

          # The installed tjex runs jaq by default, and the wrapper provides it.
          default-jq = pkgs.runCommand "tjex-default-jq" { } ''
            set -o pipefail
            # Without a terminal, tjex fails right after writing the example
            # config.
            export HOME=$(mktemp -d)
            unset XDG_CONFIG_HOME
            ${lib.getExe tjex} -n </dev/null >/dev/null 2>&1 || true
            grep -qF '"jq_command" = "jaq"' $HOME/.config/tjex/config.toml
            grep -qF ${lib.getBin pkgs.jaq}/bin ${tjex}/bin/tjex
            touch $out
          '';

          # Evaluate the home-manager module against stand-ins for the
          # home-manager options it sets, and make sure tjex reads the config
          # it generates.
          home-manager =
            let
              files = lib.mkOption {
                type = lib.types.attrsOf (
                  lib.types.submodule { options.source = lib.mkOption { type = lib.types.path; }; }
                );
                default = { };
              };
              eval =
                cfg:
                (lib.evalModules {
                  modules = [
                    self.homeManagerModules.default
                    {
                      options.home.packages = lib.mkOption {
                        type = lib.types.listOf lib.types.package;
                        default = [ ];
                      };
                      options.home.file = files;
                      options.xdg.configFile = files;
                      config._module.args.pkgs = pkgs;
                      config.programs.tjex = {
                        enable = true;
                      }
                      // cfg;
                    }
                  ];
                }).config;
              full = eval {
                settings = {
                  start_at_prompt = true;
                  bindings.global."C-x" = "quit";
                };
                functions = "def twice: . * 2;";
              };
              bare = eval { linkModule = false; };
              bad = eval { settings.bindings.global."C-x" = "no_such_function"; };
              configFile = c: c.xdg.configFile."tjex/config.toml".source;
            in
            assert full.home.packages == [ tjex ];
            assert full.home.file.".jq/tjex.jq".source == "${tjex}/share/tjex/tjex.jq";
            assert !(bare.home.file ? ".jq/tjex.jq");
            assert !(bare.xdg.configFile ? "tjex/config.toml");
            assert !(bare.xdg.configFile ? "tjex/functions.jq");
            pkgs.runCommand "tjex-home-manager" { } ''
              set -o pipefail
              # Run tjex with $1 as $XDG_CONFIG_HOME/tjex/config.toml and print
              # its error message. Without a terminal, tjex fails right after
              # loading the config.
              run() {
                dir=$(mktemp -d)
                mkdir -p $dir/xdg/tjex
                cp $1 $dir/xdg/tjex/config.toml
                HOME=$dir/home XDG_CONFIG_HOME=$dir/xdg ${lib.getExe tjex} -n </dev/null 2>&1 >/dev/null || true
                test ! -e $dir/home/.config/tjex/config.toml
              }
              grep -qF 'def twice: . * 2;' ${full.xdg.configFile."tjex/functions.jq".source}
              run ${configFile full} | tee /dev/stderr | grep "terminal:" >/dev/null
              run ${configFile bad} | tee /dev/stderr | grep -F 'Unknown function "no_such_function"' >/dev/null
              touch $out
            '';

          clippy = tjex.overrideAttrs (old: {
            pname = "tjex-clippy";
            nativeBuildInputs = old.nativeBuildInputs ++ [ pkgs.clippy ];
            buildPhase = ''
              runHook preBuild
              cargo clippy --offline --locked --all-targets -- -D warnings
              runHook postBuild
            '';
            doCheck = false;
            installPhase = "touch $out";
            postInstall = "";
          });
        }
      );

      homeManagerModules.default = import ./nix/home-manager.nix self;

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
