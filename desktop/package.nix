# Nix packaging for Vundabar Desktop Linux (Musika headless-core + GPUI lineage).
#
# Builds two binaries from `desktop/`:
#   - `vundabar-desktop`    lean headless core daemon + launcher (no GPU/display libs in wrapper)
#   - `vundabar-desktop-ui` disposable GPUI window child (Wayland/X11/Vulkan wrapper)
#
# Also installs and validates `vundabar-desktop.desktop` plus the full hicolor
# icon ladder (scalable SVG + 16..512 PNG via `rsvg-convert`).
{
  pkgs,
  lib,
}:
let
  version = (lib.importTOML ./Cargo.toml).package.version;

  # App-scoped typeface exposed via XDG_DATA_DIRS (never installed system-wide).
  fonts = [ pkgs.overused-grotesk ];
  fontDataDirs = lib.makeSearchPath "share" fonts;

  gpuRuntimeLibs = with pkgs; [
    wayland
    libxkbcommon
    libx11
    libxcursor
    libxrandr
    libxi
    libxcb
    fontconfig
    freetype
    libglvnd
    vulkan-loader
  ];

  # Clean source allowlist: includes `desktop/`, the shared workspace crates
  # (`server/crates/vundabar-types` + `vundabar-theme`), and `web/favicon.svg`.
  desktopSrc =
    let
      root = ../.;
      allowFiles = [
        "server/Cargo.toml"
        "web/favicon.svg"
      ];
      allowTrees = [
        "desktop"
        "server/crates"
      ];
      excludedPrefixes = [
        "desktop/target"
        "server/target"
        "server/crates/vundabar-wasm/pkg"
      ];
      underTree =
        rel: builtins.any (tree: rel == tree || lib.hasPrefix (tree + "/") rel) allowTrees;
      excluded = rel: builtins.any (p: rel == p || lib.hasPrefix (p + "/") rel) excludedPrefixes;
    in
    lib.cleanSourceWith {
      src = root;
      filter =
        path: type:
        let
          rel = lib.removePrefix (toString root + "/") (toString path);
        in
        !excluded rel
        && (
          (type == "directory" && (underTree rel || builtins.elem rel [ "server" "web" ]))
          || (type == "regular" && (builtins.elem rel allowFiles || underTree rel))
        );
    };

  desktop = pkgs.rustPlatform.buildRustPackage {
    pname = "vundabar-desktop";
    inherit version;

    src = desktopSrc;
    cargoLock.lockFile = ./Cargo.lock;
    cargoRoot = "desktop";
    buildAndTestSubdir = "desktop";

    doCheck = false;

    nativeBuildInputs = [
      pkgs.pkg-config
      pkgs.makeWrapper
      pkgs.librsvg
      pkgs.desktop-file-utils
    ];

    buildInputs =
      [
        pkgs.openssl
        pkgs.sqlite
      ]
      ++ gpuRuntimeLibs;

    SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";

    # Keep GPU/Wayland runtime paths isolated to the disposable GPUI child so
    # the headless core daemon never inherits display stack paths.
    postInstall = ''
      wrapProgram "$out/bin/vundabar-desktop" \
        --prefix XDG_DATA_DIRS : "${fontDataDirs}" \
        --set-default SSL_CERT_FILE "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt"

      wrapProgram "$out/bin/vundabar-desktop-ui" \
        --prefix XDG_DATA_DIRS : "${fontDataDirs}" \
        --prefix LD_LIBRARY_PATH : "${lib.makeLibraryPath gpuRuntimeLibs}" \
        --set-default SSL_CERT_FILE "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt"

      src_root="$PWD"
      if [ ! -f "$src_root/desktop/vundabar-desktop.desktop" ] && [ -f "$src_root/../desktop/vundabar-desktop.desktop" ]; then
        src_root="$src_root/.."
      fi
      install -Dm644 "$src_root/desktop/vundabar-desktop.desktop" \
        "$out/share/applications/vundabar-desktop.desktop"
      ${pkgs.desktop-file-utils}/bin/desktop-file-validate \
        "$out/share/applications/vundabar-desktop.desktop"

      install -Dm644 "$src_root/web/favicon.svg" \
        "$out/share/icons/hicolor/scalable/apps/vundabar-desktop.svg"
      for size in 16 24 32 48 64 128 256 512; do
        install -d "$out/share/icons/hicolor/''${size}x''${size}/apps"
        ${pkgs.librsvg}/bin/rsvg-convert -w "$size" -h "$size" \
          "$src_root/web/favicon.svg" \
          -o "$out/share/icons/hicolor/''${size}x''${size}/apps/vundabar-desktop.png"
      done
    '';

    meta = {
      description = "Vundabar Linux Desktop client (headless core daemon + disposable GPUI window)";
      mainProgram = "vundabar-desktop";
      platforms = [ "x86_64-linux" ];
    };
  };
in
{
  inherit desktop gpuRuntimeLibs fontDataDirs;
  devShellInputs = gpuRuntimeLibs ++ [
    pkgs.librsvg
    pkgs.desktop-file-utils
  ];
}
