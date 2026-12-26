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
  desktopNix,
  webVendorAssets,
}:
pkgs.mkShell {
  nativeBuildInputs =
    nativeBuildInputs
    ++ runtimeDeps
    ++ mobileNix.devShellInputs
    ++ desktopNix.devShellInputs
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

  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath desktopNix.gpuRuntimeLibs;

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
    # Stage the pinned hls.js / jassub runtime assets (Nix build output) into
    # the repo-local state directory so plain `cargo build`/`cargo test` and the
    # browser audit find them without a network fetch. The tree is replaced
    # atomically and only when the pinned asset path changes, so repeated or
    # concurrent dev-shell entries stay idempotent and quiet.
    vendor_stage="$repo_root/.nix-state/vendor"
    vendor_stamp="$repo_root/.nix-state/vendor.stamp"
    vendor_src="${webVendorAssets}/vendor"
    if [ ! -d "$vendor_stage" ] || [ "$(cat "$vendor_stamp" 2>/dev/null || true)" != "$vendor_src" ]; then
      vendor_tmp="$repo_root/.nix-state/.vendor-stage.$$"
      rm -rf "$vendor_tmp"
      mkdir -p "$vendor_tmp"
      if cp -R "${webVendorAssets}/vendor/." "$vendor_tmp/"; then
        chmod -R u+w "$vendor_tmp"
        for _ in 1 2 3 4 5 6 7 8 9 10; do
          chmod -R u+w "$vendor_stage" 2>/dev/null || true
          rm -rf "$vendor_stage" 2>/dev/null || true
          if mv -T "$vendor_tmp" "$vendor_stage" 2>/dev/null; then
            printf '%s\n' "$vendor_src" > "$vendor_stamp"
            break
          fi
          sleep 0.05
        done
      fi
      if [ -e "$vendor_tmp" ]; then
        rm -rf "$vendor_tmp"
        echo "vundabar dev shell: WARNING: could not stage vendor assets into $vendor_stage" >&2
      fi
    fi
    export VUNDABAR_VENDOR_DIR="$vendor_stage"
    echo "vundabar dev shell: $(rustc --version), $(cargo --version)"
    echo "wasm32-unknown-unknown std: $(rustc --print target-list | grep -cx wasm32-unknown-unknown) target(s)"
    if ! command -v wasm-ld >/dev/null 2>&1 && ! command -v lld >/dev/null 2>&1; then
      echo "vundabar dev shell: WARNING: wasm-ld/lld not on PATH; scripts/build-wasm.sh cannot link wasm32" >&2
    fi
  '';
}
