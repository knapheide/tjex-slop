# Home-manager module for tjex. The flake passes itself as `self`, for the
# default package.
self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.tjex;
  toml = pkgs.formats.toml { };
in
{
  options.programs.tjex = {
    enable = lib.mkEnableOption "tjex, the Tabular Json EXplorer";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.tjex;
      defaultText = lib.literalExpression "tjex.packages.\${pkgs.stdenv.hostPlatform.system}.tjex";
      description = "The tjex package to use.";
    };

    linkModule = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Link tjex's jq module to {file}`~/.jq/tjex.jq`, so that plain jq can
        `include "tjex"`. Needs {file}`~/.jq` to be a directory.
      '';
    };

    settings = lib.mkOption {
      inherit (toml) type;
      default = { };
      example = lib.literalExpression ''
        {
          copy_command = "wl-copy 2> /dev/null";
          start_at_prompt = true;
          bindings.global."C-x" = "quit";
        }
      '';
      description = ''
        Configuration written to {file}`$XDG_CONFIG_HOME/tjex/config.toml`.
        If empty, no file is written, and tjex creates its commented example
        configuration, which lists all options and key bindings, on first run.
      '';
    };

    functions = lib.mkOption {
      type = lib.types.lines;
      default = "";
      example = "def total(f): map(f) | add;";
      description = ''
        Custom jq functions for use in the prompt, written to
        {file}`$XDG_CONFIG_HOME/tjex/functions.jq`. If empty, no file is
        written.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];

    home.file.".jq/tjex.jq" = lib.mkIf cfg.linkModule {
      source = "${cfg.package}/share/tjex/tjex.jq";
    };

    xdg.configFile."tjex/config.toml" = lib.mkIf (cfg.settings != { }) {
      source = toml.generate "tjex-config.toml" cfg.settings;
    };

    xdg.configFile."tjex/functions.jq" = lib.mkIf (cfg.functions != "") {
      source = pkgs.writeText "tjex-functions.jq" cfg.functions;
    };
  };
}
