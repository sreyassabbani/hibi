{
  description = "Hibi, a Markdown notes app for macOS";

  inputs = {
    # The last release for Intel Macs. Following a newer one is fine on Apple silicon.
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-26.05-darwin";
    # Rune needs a newer Rust than that release has.
    rust-overlay.url = "github:oxalica/rust-overlay";
    rust-overlay.inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      systems = [
        "aarch64-darwin"
        "x86_64-darwin"
      ];
      each = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = each (
        pkgs:
        let
          shared = import ./nix/shared.nix { inherit (pkgs) lib; };
          # The version Rune asks for, whatever nixpkgs has.
          toolchain = (rust-overlay.lib.mkRustBin { } pkgs).stable."1.99.1".minimal;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = toolchain;
            rustc = toolchain;
          };
        in
        rec {
          hibi-backup = pkgs.callPackage ./nix/hibi-backup.nix { inherit shared rustPlatform; };
          hibi = pkgs.callPackage ./nix/package.nix { inherit shared rustPlatform hibi-backup; };
          default = hibi;
        }
      );

      # What `tools/install-native` enters when there is no Rust of your own.
      devShells = each (pkgs: {
        default = pkgs.mkShell {
          packages = [ (rust-overlay.lib.mkRustBin { } pkgs).stable."1.99.1".minimal ];
        };
      });

      homeModules.default = import ./nix/module.nix self;

      # The module against a stand-in for Home Manager, so that checking builds no app.
      checks = each (pkgs: {
        module = import ./nix/check.nix { inherit self pkgs; };
      });

      formatter = each (pkgs: pkgs.nixfmt);
    };
}
