# Hibi Native.app, laid out as tools/install-native makes it.
{
  lib,
  rustPlatform,
  libicns,
  imagemagick,
  rcodesign,
  shared,
  hibi-backup,
}:

rustPlatform.buildRustPackage (
  shared
  // {
    pname = "hibi";
    cargoBuildFlags = [
      "--package=hibi-native"
      "--bin=hibi-native"
    ];
    # The tests draw frames and drive Git; they run with `cargo test`.
    doCheck = false;

    nativeBuildInputs = [
      libicns
      imagemagick
      rcodesign
    ];

    postInstall = ''
      app="$out/Applications/Hibi Native.app/Contents"
      mkdir -p "$app/MacOS" "$app/Resources" icons
      mv "$out/bin/hibi-native" "$app/MacOS/"
      rmdir "$out/bin"
      cp ${hibi-backup}/bin/hibi-backup "$app/MacOS/"
      cp nix/Info.plist "$app/Info.plist"
      for size in 16 32 128 256 512 1024; do
        magick assets/icon-native.png -resize "''${size}x$size" "icons/$size.png"
      done
      png2icns "$app/Resources/HibiNative.icns" icons/*.png
    '';

    # After fixup, which strips the programs and so would break a signature.
    postFixup = ''
      rcodesign sign \
        --binary-identifier is.sreyas.hibi-native.backup:Contents/MacOS/hibi-backup \
        "$out/Applications/Hibi Native.app"
    '';

    meta = {
      description = "A Markdown notes app for macOS";
      license = lib.licenses.gpl3Only;
      platforms = lib.platforms.darwin;
    };
  }
)
