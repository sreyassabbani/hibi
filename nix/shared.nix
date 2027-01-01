# What both builds share. Only what cargo reads goes into the source, so a change to the docs
# rebuilds nothing.
{ lib }:

let
  fs = lib.fileset;
  # The revision of Rune in Cargo.toml, and the hash of it. A fetch that has its hash already
  # is not made again, so the two change together; `nix flake check` says when they haven't.
  runeRev = "ed58a17dbd7bb6e7e6dfa2150b431f3f9a8ea526";
in
{
  inherit runeRev;

  version = (lib.importTOML ../crates/hibi-native/Cargo.toml).package.version;

  src = fs.toSource {
    root = ../.;
    fileset = fs.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../assets
      ../crates
      ./Info.plist
    ];
  };

  cargoLock = {
    lockFile = ../Cargo.lock;
    # One hash covers every crate of the repository.
    outputHashes."rune-0.0.1" = "sha256-ZX53pljDLkbnGa7b0sWX4eWlHMbpBqvuwc9TuOiRHUc=";
  };
}
