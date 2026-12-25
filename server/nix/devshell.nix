# Developer shell for Vundabar (imported by flake.nix).
#
# Everything is pinned by the flake's nixpkgs input: Rust 1.98.1 with the
# wasm32-unknown-unknown std, wasm-bindgen-cli 0.2.127, binaryen, headless
# Chromium, Node.js, ffmpeg, fd, the PDF/DjVu/CBR page-render CLIs and the
# quality-gate tooling.
{
  pkgs,
  nativeBuildInputs,
  buildInputs,
  runtimeDeps,
  mobileNix,
}:
pkgs.mkShell {
  nativeBuildInputs =
    nativeBuildInputs
    ++ runtimeDeps
    ++ mobileNix.devShellInputs
    ++ (with pkgs; [
      rustc
      cargo
      clippy
      rustfmt
      rust-analyzer
      wasm-bindgen-cli
      binaryen
      fd
      git
      chromium
      nodejs
      curl
      jq
      python3
      gzip
      coreutils
      waydroid
    ]);

  inherit buildInputs;

  RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
  SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
  CHROME_BIN = "${pkgs.chromium}/bin/chromium";
  # Android toolchain for `gradle :app:testDebugUnitTest` / `assembleDebug`
  # inside the dev shell (the APK packages build with their own offline cache).
  ANDROID_HOME = mobileNix.androidHome;
  ANDROID_SDK_ROOT = mobileNix.androidHome;
  JAVA_HOME = "${pkgs.jdk17}";

  shellHook = ''
    # Keep cargo/nix caches inside the project so sandboxed runs and read-only
    # $HOME environments work. All three directories are gitignored.
    repo_root="$(git rev-parse --show-toplevel 2>/dev/null || printf '%s' "$PWD")"
    export CARGO_HOME="''${CARGO_HOME:-$repo_root/.nix-state/cargo}"
    export XDG_CACHE_HOME="''${XDG_CACHE_HOME:-$repo_root/.nix-cache}"
    export XDG_STATE_HOME="''${XDG_STATE_HOME:-$repo_root/.nix-state}"
    mkdir -p "$CARGO_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"
    echo "vundabar dev shell: $(rustc --version), $(cargo --version)"
    echo "wasm32-unknown-unknown std: $(rustc --print target-list | grep -cx wasm32-unknown-unknown) target(s)"
    if ! command -v wasm-ld >/dev/null 2>&1 && ! command -v lld >/dev/null 2>&1; then
      echo "vundabar dev shell: WARNING: wasm-ld/lld not on PATH; scripts/build-wasm.sh cannot link wasm32" >&2
    fi
  '';
}
