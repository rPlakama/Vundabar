{
  description = "Vundabar — Linux-only self-hosted Watch + Read media library (server, WASM, Web Shell, Android)";

  # Binary cache for prebuilt x86_64-linux Vundabar packages.
  nixConfig = {
    extra-substituters = [ "https://rplakama.cachix.org" ];
    extra-trusted-public-keys = [
      "rplakama.cachix.org-1:NsnYNVksbNMp/i6BJY3GN7YbRovEgrfxLQpp+xgYVMU="
    ];
  };

  # Pinned to the nixos-unstable revision used by the reference projects
  # (iviKwe / Luthesca): rustc 1.98.1 supports edition 2024 and ships the
  # wasm32-unknown-unknown std, and wasm-bindgen-cli is 0.2.127.
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/151fa4e8ddfdd8dd25d945ad94ed54a13de9f6e4";

  outputs =
    { self, nixpkgs }:
    let
      system = "x86_64-linux";
      lib = nixpkgs.lib;

      pkgs = import nixpkgs {
        inherit system;
        config = {
          # `unrar` is the only nixpkgs package shipping the RAR CLI/lib
          # (unfree RARLab redistributable); allow exactly that package.
          allowUnfreePredicate =
            pkg: builtins.match "(unrar|ndk|android.*|platform.*|build-tools.*|cmdline-tools.*|sources.*|emulator.*|system-image.*|tools.*)"
              (lib.getName pkg) != null;
          android_sdk.accept_license = true;
        };
      };

      # Packaging source allowlist: keeps the local reference clones
      # (Luthesca/, ivikwe/, Musika/, jellyfin/), build outputs and Nix caches
      # out of the store copies.
      src = import ./server/nix/source.nix { root = ./.; inherit lib; };

      # `nix run .#localLibTest` settings (edit these for another test library).
      # The runner also accepts VUNDABAR_LOCAL_* environment overrides.
      localLibTestWatchPath = "/home/rplakama/Projects/moontier";
      localLibTestMangaPath = "${toString ./.}/tests/fixtures/read-library/manga";
      localLibTestNovelsPath = "${toString ./.}/tests/fixtures/read-library/novels";
      localLibTestEnvPath = "/tmp/vundabar-local/env.yaml";
      localLibTestBind = "127.0.0.1:8097";

      nativeBuildInputs = with pkgs; [
        pkg-config
        # wasm32-unknown-unknown linking: nixpkgs rustc ships no bundled
        # rust-lld, so wasm-ld/lld must be on PATH for scripts/build-wasm.sh.
        llvmPackages.lld
      ];

      buildInputs = with pkgs; [
        openssl
        sqlite
      ];

      # Runtime CLI helpers used by server pipelines (probe fallback, HLS,
      # trickplay, subtitles, PDF/DjVu/CBR page rendering). They are located
      # through PATH so a bare `cargo run` picks them up from the dev shell.
      runtimeDeps = with pkgs; [
        ffmpeg-headless
        fd
        mupdf
        djvulibre
        unrar
      ];

      # ---------------------------------------------------------------------
      # WASM client package (W1-S2): scripts/build-wasm.sh -> wasm-bindgen
      # -> wasm-opt -Oz -> gzip size gate + deterministic manifest.
      # ---------------------------------------------------------------------
      wasmAssets = pkgs.rustPlatform.buildRustPackage {
        pname = "vundabar-wasm-assets";
        version = (lib.importTOML ./server/Cargo.toml).workspace.package.version;

        inherit src;
        cargoLock.lockFile = ./server/Cargo.lock;
        cargoRoot = "server";

        nativeBuildInputs =
          (with pkgs; [
            wasm-bindgen-cli # must match the vundabar-wasm `wasm-bindgen = "=0.2.127"` pin
            binaryen # wasm-opt -Oz
            llvmPackages.lld # wasm-ld for rustc's wasm32 target
          ])
          ++ lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.gzip ];

        doCheck = false;
        buildPhase = ''
          runHook preBuild
          export WASM_PKG_DIR="$PWD/wasm-pkg"
          export CARGO_TARGET_DIR="$PWD/target"
          bash scripts/build-wasm.sh
          runHook postBuild
        '';
        installPhase = ''
          runHook preInstall
          mkdir -p "$out"
          cp -r "$PWD/wasm-pkg/." "$out/"
          runHook postInstall
        '';

        meta = {
          description = "vundabar-wasm wasm-bindgen package embedded by vundabar-server";
        };
      };

      # ---------------------------------------------------------------------
      # Pinned third-party web player runtime assets (self-hosted, zero CDN):
      #   hls.js 1.7.5  -> /vendor/hls.mjs (ESM build; client sets enableWorker=false)
      #   jassub 2.5.39 -> /vendor/jassub.es.js (esbuild-bundled client using
      #                    abslink, lfa-ponyfill, rvfc-polyfill, throughput),
      #                    /vendor/jassub-worker.js (bundled ESM module worker),
      #                    /vendor/jassub-worker-modern.js + .wasm (SIMD),
      #                    /vendor/jassub-worker-legacy.js + .wasm (non-SIMD),
      #                    /vendor/default.woff2 (fallback font).
      # jassub 1.8.x is NOT usable under our strict CSP: its classic worker
      # calls Emscripten embind `new Function`, which requires 'unsafe-eval'.
      # 2.5.39's ESM wasm glue has no eval/new Function, so it works with
      # `script-src 'self' 'wasm-unsafe-eval'` unchanged.
      # Every tarball is an immutable npm artifact pinned by its tarball
      # SHA-256 (fixed-output fetchurl); only runtime files + licenses are
      # assembled under $out/vendor/.
      # ---------------------------------------------------------------------
      hlsJsTarball = pkgs.fetchurl {
        url = "https://registry.npmjs.org/hls.js/-/hls.js-1.7.5.tgz";
        hash = "sha256-q83cdohRxF1wr7Ptremz5aIwfi2DgCMkRrDVEHPhoU4=";
      };
      jassubTarball = pkgs.fetchurl {
        url = "https://registry.npmjs.org/jassub/-/jassub-2.5.39.tgz";
        hash = "sha256-E4t0UzEvSUvzoo4LhJ8mUTpy2tA1eULovsBXpXbKgMM=";
      };
      abslinkTarball = pkgs.fetchurl {
        url = "https://registry.npmjs.org/abslink/-/abslink-1.3.1.tgz";
        hash = "sha256-c2FhxcFr1aB0iCz239wJlRD059GJS2xIBKadFsEAhXI=";
      };
      lfaPonyfillTarball = pkgs.fetchurl {
        url = "https://registry.npmjs.org/lfa-ponyfill/-/lfa-ponyfill-1.1.1.tgz";
        hash = "sha256-MIb+KbCvhk6tk9nGNvhwD5kyqUvnsYa1a76D4JAlajw=";
      };
      rvfcPolyfillTarball = pkgs.fetchurl {
        url = "https://registry.npmjs.org/rvfc-polyfill/-/rvfc-polyfill-1.0.8.tgz";
        hash = "sha256-0jYi80bP0X1cQI4cKUT/xAEcRqQU5BacEZJJcrxRQXg=";
      };
      throughputTarball = pkgs.fetchurl {
        url = "https://registry.npmjs.org/throughput/-/throughput-1.0.2.tgz";
        hash = "sha256-xS1HstNhCIwEivqhi5Tw3Qdx5dl7ucPVcoqGQW3WCik=";
      };
      webVendorAssets = pkgs.runCommand "vundabar-web-vendor-assets" {
        nativeBuildInputs = [
          pkgs.gnutar
          pkgs.gzip
          pkgs.esbuild
        ];
      } ''
        set -euo pipefail
        mkdir -p work/hls work/jassub work/node_modules "$out/vendor/licenses"

        tar -xzf ${hlsJsTarball} --strip-components=1 -C work/hls
        tar -xzf ${jassubTarball} --strip-components=1 -C work/jassub
        # npm tarballs unpack to package/; lay out node_modules for esbuild.
        mkdir -p work/node_modules/abslink work/node_modules/lfa-ponyfill \
          work/node_modules/rvfc-polyfill work/node_modules/throughput
        tar -xzf ${abslinkTarball} --strip-components=1 -C work/node_modules/abslink
        tar -xzf ${lfaPonyfillTarball} --strip-components=1 -C work/node_modules/lfa-ponyfill
        tar -xzf ${rvfcPolyfillTarball} --strip-components=1 -C work/node_modules/rvfc-polyfill
        tar -xzf ${throughputTarball} --strip-components=1 -C work/node_modules/throughput

        # Only runtime files (no source maps, tests or docs) reach the server.
        install -m 0644 work/hls/dist/hls.mjs "$out/vendor/hls.mjs"

        # Bundle jassub's browser client + module worker (inlining its four
        # bare dependencies). Neither output contains eval/new Function, so
        # both run under `script-src 'self' 'wasm-unsafe-eval'`.
        (
          cd work
          esbuild jassub/dist/jassub.js --bundle --format=esm --platform=browser \
            --target=es2022 --legal-comments=eof \
            --outfile="$out/vendor/jassub.es.js"
          esbuild jassub/dist/worker/worker.js --bundle --format=esm --platform=browser \
            --target=es2022 --legal-comments=eof \
            --outfile="$out/vendor/jassub-worker.js"
        )

        # Prebuilt Emscripten wasm loaders + binaries. `jassub-worker-legacy.js`
        # is upstream `dist/wasm/jassub-worker.js` renamed so it does not collide
        # with the bundled module worker above; each loader resolves its sibling
        # `.wasm` through import.meta.url.
        install -m 0644 work/jassub/dist/wasm/jassub-worker.js "$out/vendor/jassub-worker-legacy.js"
        install -m 0644 work/jassub/dist/wasm/jassub-worker.wasm "$out/vendor/jassub-worker.wasm"
        install -m 0644 work/jassub/dist/wasm/jassub-worker-modern.js "$out/vendor/jassub-worker-modern.js"
        install -m 0644 work/jassub/dist/wasm/jassub-worker-modern.wasm "$out/vendor/jassub-worker-modern.wasm"
        install -m 0644 work/jassub/dist/default.woff2 "$out/vendor/default.woff2"

        install -m 0644 work/hls/LICENSE "$out/vendor/licenses/hls.js-LICENSE.txt"
        install -m 0644 work/jassub/LICENSE "$out/vendor/licenses/jassub-LICENSE.txt"
        install -m 0644 work/node_modules/rvfc-polyfill/LICENSE "$out/vendor/licenses/rvfc-polyfill-LICENSE.txt"
        # The npm tarballs for abslink / lfa-ponyfill / throughput ship no
        # LICENSE file, and jassub 2.5.39 ships no COPYRIGHT bundle (unlike
        # 1.8.x); record package name/version/declared license here.
        cat > "$out/vendor/licenses/THIRD-PARTY-NOTICES.txt" <<'NOTICES'
        Third-party runtime assets bundled into Vundabar's /vendor/ tree:

        - hls.js 1.7.5 — Apache-2.0 — https://github.com/video-dev/hls.js
          (license text: hls.js-LICENSE.txt)
        - jassub 2.5.39 — MIT — https://github.com/ThaUnknown/jassub
          (license text: jassub-LICENSE.txt; upstream package.json also
          declares LGPL-2.1-or-later AND (FTL OR GPL-2.0-or-later) AND MIT
          AND MIT-Modern-Variant AND ISC AND NTP AND Zlib AND BSL-1.0 for
          the bundled libass/wasm components. The 2.5.39 npm tarball ships
          only LICENSE — no COPYRIGHT/third-party notice file.)
        - abslink 1.3.1 — Apache-2.0 — https://github.com/ThaUnknown/abslink
          (bundled into jassub.es.js via esbuild; no LICENSE file in npm tarball)
        - lfa-ponyfill 1.1.1 — MIT — https://github.com/ThaUnknown/lfa-ponyfill
          (bundled into jassub-worker.js via esbuild; no LICENSE file in npm tarball)
        - rvfc-polyfill 1.0.8 — GPL-3.0 — https://github.com/ThaUnknown/rvfc-polyfill
          (bundled into jassub.es.js via esbuild; license text: rvfc-polyfill-LICENSE.txt)
        - throughput 1.0.2 — MIT — https://github.com/ThaUnknown/throughput
          (bundled into jassub-worker.js via esbuild; no LICENSE file in npm tarball)
        NOTICES
      '';

      # ---------------------------------------------------------------------
      # Server package: one self-contained binary embedding web/ + WASM.
      #   VUNDABAR_WEB_DIR       directory served at "/"
      #   VUNDABAR_WASM_PKG_DIR  wasm-bindgen --out-dir contents served at "/wasm/"
      #   VUNDABAR_VENDOR_DIR    pinned third-party runtime assets served at "/vendor/"
      # ---------------------------------------------------------------------
      vundabar-server = pkgs.rustPlatform.buildRustPackage {
        pname = "vundabar-server";
        version = (lib.importTOML ./server/Cargo.toml).workspace.package.version;

        inherit src;

        cargoLock.lockFile = ./server/Cargo.lock;
        cargoRoot = "server";
        buildAndTestSubdir = "server/crates/vundabar-server";

        nativeBuildInputs = nativeBuildInputs ++ [ pkgs.makeWrapper ];
        inherit buildInputs;

        VUNDABAR_WEB_DIR = "${src}/web";
        VUNDABAR_WASM_PKG_DIR = "${wasmAssets}";
        VUNDABAR_VENDOR_DIR = "${webVendorAssets}/vendor";
        VUNDABAR_GIT_REV = self.shortRev or self.dirtyShortRev or "dev";

        postInstall = ''
          wrapProgram "$out/bin/vundabar-server" \
            --prefix PATH : "${lib.makeBinPath runtimeDeps}"
        '';

        doCheck = false;

        meta = {
          description = "Vundabar server (Linux-only self-hosted Watch + Read media library)";
          mainProgram = "vundabar-server";
        };
      };

      # Optional Compatibility Pack server: wraps the exact same binary with
      # `ffmpeg-full` (libplacebo + Vulkan + OpenCL + zimg + VAAPI + NVENC)
      # ahead on PATH for HDR10/HLG/Dolby Vision Profile 5 tone mapping.
      vundabar-server-compat = pkgs.runCommand "vundabar-server-compat-${vundabar-server.version}" {
        nativeBuildInputs = [ pkgs.makeWrapper ];
      } ''
        mkdir -p "$out/bin"
        makeWrapper "${vundabar-server}/bin/vundabar-server" "$out/bin/vundabar-server" \
          --prefix PATH : "${lib.makeBinPath [ pkgs.ffmpeg-full ]}"
      '';

      # Pure-Rust, zero-C-dependency policy airlock daemon (`AF_UNIX` only).
      # Intentionally omits `buildInputs` (no openssl/sqlite) and `runtimeDeps`
      # (no ffmpeg/unrar/mutool/ddjvu/fd).
      vundabar-internal = pkgs.rustPlatform.buildRustPackage {
        pname = "vundabar-internal";
        version = (lib.importTOML ./server/Cargo.toml).workspace.package.version;

        inherit src;
        cargoLock.lockFile = ./server/Cargo.lock;
        cargoRoot = "server";
        buildAndTestSubdir = "server/crates/vundabar-internal";

        doCheck = false;

        meta = {
          description = "Vundabar isolated external bridge policy airlock (pure Rust, AF_UNIX only)";
          mainProgram = "vundabar-internal";
        };
      };

      # Pure-Rust, zero-C-dependency untrusted HTTP edge bridge.
      # Intentionally omits `buildInputs` and `runtimeDeps`.
      vundabar-external = pkgs.rustPlatform.buildRustPackage {
        pname = "vundabar-external";
        version = (lib.importTOML ./server/Cargo.toml).workspace.package.version;

        inherit src;
        cargoLock.lockFile = ./server/Cargo.lock;
        cargoRoot = "server";
        buildAndTestSubdir = "server/crates/vundabar-external";

        doCheck = false;

        meta = {
          description = "Vundabar isolated external bridge HTTP edge (pure Rust, zero C deps)";
          mainProgram = "vundabar-external";
        };
      };

      # ---------------------------------------------------------------------
      # `localLibTest` app: writes a 0600 env.yaml under /tmp/vundabar-local
      # and serves on 127.0.0.1:8097 against the read-only moontier library plus
      # the committed Read fixtures. Declarative libraries are upserted at boot
      # but not auto-scanned (trigger scans from Admin -> Libraries).
      # ---------------------------------------------------------------------
      localLibTestRunner = pkgs.writeShellScriptBin "vundabar-local-lib-test" ''
        set -euo pipefail
        dir=${lib.escapeShellArg (builtins.dirOf localLibTestEnvPath)}
        config=${lib.escapeShellArg localLibTestEnvPath}
        watch_path="''${VUNDABAR_LOCAL_WATCH_PATH:-${localLibTestWatchPath}}"
        manga_path="''${VUNDABAR_LOCAL_MANGA_PATH:-${localLibTestMangaPath}}"
        novels_path="''${VUNDABAR_LOCAL_NOVELS_PATH:-${localLibTestNovelsPath}}"
        bind="''${VUNDABAR_LOCAL_BIND:-${localLibTestBind}}"
        ${pkgs.coreutils}/bin/mkdir -p "$dir" "$dir/data" "$dir/cache" "$dir/transcode"
        tmp="$(mktemp "$dir/env.yaml.XXXXXX")"
        cat >"$tmp" <<EOF
        server:
          bind_addr: "$bind"
        storage:
          data_dir: "$dir/data"
          cache_dir: "$dir/cache"
          transcode_dir: "$dir/transcode"
          fsync_interval_secs: 20
        security:
          secure_cookies: false
        search_index_budget_mib: 64
        hw_transcode: none
        declarative_libraries:
          - name: "Test Films & Series"
            space: watch
            kind: series
            root_path: "$watch_path"
            options:
              trickplay_enabled: true
          - name: "Test Manga"
            space: read
            kind: manga
            root_path: "$manga_path"
            options: {}
          - name: "Test Novels"
            space: read
            kind: novels
            root_path: "$novels_path"
            options: {}
        EOF
        ${pkgs.coreutils}/bin/install -m 0600 "$tmp" "$config"
        ${pkgs.coreutils}/bin/rm -f "$tmp"
        export VUNDABAR_CONFIG="$config"
        # Compile-time embedded in vundabar-server; exported for parity with the
        # dev shell and to keep the pinned asset closure explicit.
        export VUNDABAR_VENDOR_DIR="${webVendorAssets}/vendor"
        export PATH="${lib.makeBinPath runtimeDeps}''${PATH:+:$PATH}"
        exec ${vundabar-server}/bin/vundabar-server "$@"
      '';

      # Native Android client packaging (Jetpack Compose / M3, offline Gradle
      # builds through the pinned dependency cache).
      mobileNix = import ./mobile/package.nix { inherit pkgs lib; };

      # NixOS module is the single source of truth for module checks.
      module = import ./server/nix/module.nix { inherit self; };

      evalModule =
        extra:
        (lib.nixosSystem {
          modules = [
            module
            {
              nixpkgs.hostPlatform = system;
              services.vundabar = extra;
            }
          ];
        }).config;

      # ---------------------------------------------------------------------
      # KVM Android Emulator runners (`nix run .#android`, `.#google-tv`).
      # Zero host setup (no Waydroid, no root/sudo, no NixOS config); uses
      # pinned API 36 `google_apis` (phone) and `android-tv` (Google TV)
      # x86_64 system images directly from nixpkgs.
      # ---------------------------------------------------------------------
      emulatorRunners = import ./nix/emulator/runners.nix {
        inherit pkgs lib;
      };

      # ---------------------------------------------------------------------
      # Waydroid runners + NixOS module (optional container workflow).
      # ---------------------------------------------------------------------
      waydroidRunners = import ./nix/waydroid/runners.nix {
        inherit pkgs lib;
      };

      waydroidModule = import ./nix/waydroid/module.nix { inherit self; };

      # ---------------------------------------------------------------------
      # Cachix publisher (`nix run .#cachix-push [-- <store-path-or-.#attr>...]`).
      # Decrypts `cachix_auth_token` from the repo's sops-encrypted secrets.yaml
      # using the operator's age key and pushes built closures to `rplakama`.
      # ---------------------------------------------------------------------
      cachixPushRunner = pkgs.writeShellApplication {
        name = "vundabar-cachix-push";
        runtimeInputs = [
          pkgs.cachix
          pkgs.sops
          pkgs.nix
        ];
        text = ''
          set -euo pipefail
          secrets_file="''${VUNDABAR_SECRETS_FILE:-secrets.yaml}"
          if [[ ! -f "$secrets_file" ]]; then
            echo "error: missing encrypted secrets file: $secrets_file" >&2
            exit 1
          fi
          token="$(sops -d --extract '["cachix_auth_token"]' "$secrets_file")"
          if [[ -z "$token" ]]; then
            echo "error: empty cachix_auth_token in $secrets_file" >&2
            exit 1
          fi
          export CACHIX_AUTH_TOKEN="$token"
          if [[ "$#" -gt 0 ]]; then
            targets=("$@")
          else
            targets=( ".#server" ".#wasm-assets" )
          fi
          paths=()
          for target in "''${targets[@]}"; do
            if [[ "$target" == /nix/store/* ]]; then
              paths+=("$target")
            else
              out="$(nix build "$target" --no-link --print-out-paths)"
              paths+=("$out")
            fi
          done
          cachix push rplakama "''${paths[@]}"
        '';
      };

      # Existing hardening contract + pure-eval Waydroid module contract +
      # container/KVM-free runner tests (stub SDK/CLI; never builds the Android
      # client or downloads emulator system images).
      checks =
        (import ./server/nix/checks-module.nix { inherit pkgs lib evalModule; })
        // (import ./nix/waydroid/checks.nix {
          inherit pkgs lib;
          waydroidModule = waydroidModule;
          testsDir = ./tests/waydroid;
        })
        // (import ./nix/emulator/checks.nix {
          inherit pkgs lib;
          testsDir = ./tests/emulator;
        });

    in
    {
      packages.${system} = {
        default = vundabar-server;
        server = vundabar-server;
        server-compat = vundabar-server-compat;
        inherit wasmAssets webVendorAssets vundabar-server vundabar-server-compat vundabar-internal vundabar-external;
        # Kebab-case aliases documented in AGENTS.md/TASKS (`nix build .#wasm-assets`,
        # `nix build .#web-vendor-assets`).
        wasm-assets = wasmAssets;
        web-vendor-assets = webVendorAssets;
        localLibTest = localLibTestRunner;
        inherit (mobileNix) mobile mobile-release mobile-tests;
        mobile-rust-core = mobileNix.rustCoreJni;
        # KVM Android & Google TV emulator runners (unprivileged, zero host setup).
        inherit (emulatorRunners) android google-tv;
        # Optional Waydroid session helper (`vundabar-waydroid`).
        inherit (waydroidRunners) waydroid;
      };

      apps.${system} = {
        localLibTest = {
          type = "app";
          program = "${localLibTestRunner}/bin/vundabar-local-lib-test";
        };
        publish-mobile = {
          type = "app";
          program = "${
            mobileNix.mkPublishApp {
              name = "publish-mobile";
              pkg = mobileNix.mobile;
              apkInName = "vundabar-mobile.apk";
              variant = "debug";
            }
          }/bin/publish-mobile";
        };
        publish-mobile-release = {
          type = "app";
          program = "${
            mobileNix.mkPublishApp {
              name = "publish-mobile-release";
              pkg = mobileNix.mobile-release;
              apkInName = "vundabar-mobile-release-unsigned.apk";
              variant = "release";
              signRelease = true;
            }
            }/bin/publish-mobile-release";
        };
        android = {
          type = "app";
          program = "${emulatorRunners.android}/bin/vundabar-android";
        };
        google-tv = {
          type = "app";
          program = "${emulatorRunners.google-tv}/bin/vundabar-google-tv";
        };
        waydroid = {
          type = "app";
          program = "${waydroidRunners.waydroid}/bin/vundabar-waydroid";
        };
        cachix-push = {
          type = "app";
          program = "${cachixPushRunner}/bin/vundabar-cachix-push";
        };
      };

      nixosModules.default = module;
      nixosModules.waydroid = waydroidModule;

      checks.${system} = checks;

      devShells.${system}.default = import ./server/nix/devshell.nix {
        inherit
          pkgs
          nativeBuildInputs
          buildInputs
          runtimeDeps
          mobileNix
          webVendorAssets
          ;
      };
    };
}
