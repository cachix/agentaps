{ pkgs, lib, ... }:
let
  environment = import ./nix/environment.nix { inherit pkgs lib; };
in
{
  packages = environment.tools ++ environment.buildInputs;
  enterShell = environment.shellHook;
  languages.rust = environment.rust // {
    enable = true;
  };
  inherit (environment) env;
}
