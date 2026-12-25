{
  description = "Vundabar — Linux-only self-hosted Watch + Read media library (server, WASM, Web Shell, Android)";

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
            pkg: builtins.match "(unrar|android.*|platform.*|build-tools.*|cmdline-tools.*|sources.*|emulator.*|tools.*)"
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
      # Server package: one self-contained binary embedding web/ + WASM.
      #   VUNDABAR_WEB_DIR       directory served at "/"
      #   VUNDABAR_WASM_PKG_DIR  wasm-bindgen --out-dir contents served at "/wasm/"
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
      # Waydroid runners + NixOS module (Mobile & Google TV client testing).
      # Runners are defined once in nix/waydroid/runners.nix and shared by the
      # flake apps/packages and nixosModules.waydroid. See docs/waydroid.md.
      # ---------------------------------------------------------------------
      waydroidRunners = import ./nix/waydroid/runners.nix {
        inherit pkgs lib;
        mobilePackage = mobileNix.mobile;
      };

      waydroidModule = import ./nix/waydroid/module.nix { inherit self; };

      # Existing hardening contract + pure-eval Waydroid module contract +
      # container-free runner tests (stub APK/CLI; never builds the Android
      # client or touches binder/Waydroid).
      checks =
        (import ./server/nix/checks-module.nix { inherit pkgs lib evalModule; })
        // (import ./nix/waydroid/checks.nix {
          inherit pkgs lib;
          waydroidModule = waydroidModule;
          mobilePackage = mobileNix.mobile;
          testsDir = ./tests/waydroid;
        });

    in
    {
      packages.${system} = {
        default = vundabar-server;
        server = vundabar-server;
        inherit wasmAssets vundabar-server;
        # Kebab-case alias documented in AGENTS.md/TASKS (`nix build .#wasm-assets`).
        wasm-assets = wasmAssets;
        localLibTest = localLibTestRunner;
        inherit (mobileNix) mobile mobile-release mobile-tests;
        # Waydroid runner derivations (binary names are `vundabar-waydroid*`
        # so they never collide with the `waydroid` CLI; the attribute names
        # mirror the flake apps below).
        inherit (waydroidRunners) waydroid waydroid-mobile waydroid-tv;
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
        waydroid = {
          type = "app";
          program = "${waydroidRunners.waydroid}/bin/vundabar-waydroid";
        };
        waydroid-mobile = {
          type = "app";
          program = "${waydroidRunners.waydroid-mobile}/bin/vundabar-waydroid-mobile";
        };
        waydroid-tv = {
          type = "app";
          program = "${waydroidRunners.waydroid-tv}/bin/vundabar-waydroid-tv";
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
          ;
      };
    };
}
