# Nix packaging for Vundabar Desktop Linux (Tauri 2 + WebKitGTK 4.1 + native mpv).
#
# Builds a single `vundabar-desktop` binary that loads the configured Vundabar
# Server live Web UI directly for 1:1 parity, with a local connect/offline
# screen and hybrid native `mpv` JSON IPC playback.
#
# Also installs and validates `vundabar-desktop.desktop` plus the full hicolor
# icon ladder (scalable SVG + 16..512 PNG via `rsvg-convert`).
{
  pkgs,
  lib,
}:
let
  version = (lib.importTOML ./Cargo.toml).package.version;

  gpuRuntimeLibs = with pkgs; [
    webkitgtk_4_1
    gtk3
    libsoup_3
    glib-networking
    openssl
    librsvg
    cairo
    pango
    atk
    gdk-pixbuf
    wayland
    libxkbcommon
  ];

  # Clean source allowlist: includes `desktop/`, the shared `server/crates`
  # tree (for `vundabar-types`), and `web/favicon.svg`.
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
        "desktop/gen"
        "desktop/permissions"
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
      pkgs.wrapGAppsHook3
      pkgs.librsvg
      pkgs.desktop-file-utils
    ];

    buildInputs = gpuRuntimeLibs;

    gappsWrapperArgs = [
      "--prefix"
      "PATH"
      ":"
      "${lib.makeBinPath [ pkgs.mpv ]}"
      "--set-default"
      "SSL_CERT_FILE"
      "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt"
    ];

    postInstall = ''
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
      description = "Vundabar Linux Desktop client (Tauri 2 WebView + native mpv IPC)";
      mainProgram = "vundabar-desktop";
      platforms = [ "x86_64-linux" ];
    };
  };
in
{
  inherit desktop gpuRuntimeLibs;
  devShellInputs = gpuRuntimeLibs ++ [
    pkgs.wrapGAppsHook3
    pkgs.librsvg
    pkgs.desktop-file-utils
    pkgs.mpv
  ];
}
