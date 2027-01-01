# The backup engine without the app.
{
  lib,
  rustPlatform,
  shared,
}:

rustPlatform.buildRustPackage (
  shared
  // {
    pname = "hibi-backup";
    cargoBuildFlags = [
      "--package=hibi-workspace"
      "--bin=hibi-backup"
    ];
    # The tests need Git, a remote and signals; they run with `cargo test`.
    doCheck = false;

    meta = {
      description = "Commits and pushes a folder of notes, as Hibi does";
      mainProgram = "hibi-backup";
      platforms = lib.platforms.darwin;
    };
  }
)
