# Nix package for the native Android client (Jetpack Compose / Material 3).
#
# Imported by the root flake as `packages.<system>.mobile` (debug universal APK)
# and `packages.<system>.mobile-release` (unsigned R8-minified release APK), and
# exposes the Android SDK/toolchain consumed by the repository dev shell so the
# SDK version is defined once. Interface matches the Luthesca reference build
# pipeline (androidPackages/androidHome/devShellInputs/mobile/mobile-release/
# mkPublishApp); the application sources are Vundabar's own clean-room client.
{
  pkgs,
  lib,
}:
let
  buildToolsVersion = "37.0.0";

  androidPackages = pkgs.androidenv.composeAndroidPackages {
    platformVersions = [ "37.0" ];
    buildToolsVersions = [ "36.0.0" buildToolsVersion ];
    includeCmake = false;
    includeNDK = true;
    ndkVersion = "29.0.14206865";
  };
  androidSdk = androidPackages.androidsdk;
  androidHome = "${androidSdk}/libexec/android-sdk";
  ndkRoot = "${androidPackages.ndk-bundle}/libexec/android-sdk/ndk/29.0.14206865";
  ndkBin = "${ndkRoot}/toolchains/llvm/prebuilt/linux-x86_64/bin";

  # Official Rust 1.98.1 host compiler + pinned Android target stds. The
  # nixpkgs rustc is built from source and has different crate metadata, so
  # cross-linking Android uses the matching upstream toolchain instead.
  rustVersion = "1.98.1";
  rustHost = pkgs.fetchurl {
    url = "https://static.rust-lang.org/dist/2026-09-03/rustc-${rustVersion}-x86_64-unknown-linux-gnu.tar.xz";
    hash = "sha256-6XTwNrKFZfN8DzvZLd76gJvuFsBPnc8Hue2W4Fqq98Q=";
  };
  rustStds = {
    x86_64-unknown-linux-gnu = pkgs.fetchurl {
      url = "https://static.rust-lang.org/dist/2026-09-03/rust-std-${rustVersion}-x86_64-unknown-linux-gnu.tar.xz";
      hash = "sha256-+j/0UBcqFsAmlEAwIwxQaZR6+TxyjZF5lx1E5eDPtWE=";
    };
    aarch64-linux-android = pkgs.fetchurl {
      url = "https://static.rust-lang.org/dist/2026-09-03/rust-std-${rustVersion}-aarch64-linux-android.tar.xz";
      hash = "sha256-18SUm7d7AHvtGIybFbgmejIi3JucUX8F0Ymfnohft54=";
    };
    armv7-linux-androideabi = pkgs.fetchurl {
      url = "https://static.rust-lang.org/dist/2026-09-03/rust-std-${rustVersion}-armv7-linux-androideabi.tar.xz";
      hash = "sha256-M06vox8/TldGMG4gdhVmMF5eLDoMrwTlTbTnM9MDvmI=";
    };
    x86_64-linux-android = pkgs.fetchurl {
      url = "https://static.rust-lang.org/dist/2026-09-03/rust-std-${rustVersion}-x86_64-linux-android.tar.xz";
      hash = "sha256-/lH3/XNVOxl7XEvndt9oGViiP/ZbyMld0uF20URDpQY=";
    };
    i686-linux-android = pkgs.fetchurl {
      url = "https://static.rust-lang.org/dist/2026-09-03/rust-std-${rustVersion}-i686-linux-android.tar.xz";
      hash = "sha256-26PVccO1jGQ31TPkQgKuUEZXICtohysVnkYt4OyWqrc=";
    };
  };
  androidRustToolchain = pkgs.stdenv.mkDerivation {
    pname = "vundabar-android-rust-toolchain";
    version = rustVersion;
    dontUnpack = true;

    nativeBuildInputs = [ pkgs.autoPatchelfHook ];
    buildInputs = [ pkgs.stdenv.cc.cc.lib pkgs.zlib ];

    buildPhase = ''
      runHook preBuild
      mkdir -p toolchain
      tar -xf ${rustHost} -C "$TMPDIR"
      cp -a "$TMPDIR/rustc-${rustVersion}-x86_64-unknown-linux-gnu/rustc/." toolchain/
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      mkdir -p "$out"
      cp -a toolchain/. "$out/"
      mkdir -p "$out/lib/rustlib"
      ${pkgs.lib.concatStringsSep "\n" (pkgs.lib.mapAttrsToList (target: archive: ''
        mkdir -p "$TMPDIR/std-${target}"
        tar -xf ${archive} -C "$TMPDIR/std-${target}"
        std_dir=$(find "$TMPDIR/std-${target}" -type d -path "*/lib/rustlib/${target}" | head -n 1)
        test -n "$std_dir"
        mkdir -p "$out/lib/rustlib/${target}"
        cp -a "$std_dir/." "$out/lib/rustlib/${target}/"
      '') rustStds)}
      runHook postInstall
    '';
  };

  rustCoreAbis = [
    { abi = "arm64-v8a"; target = "aarch64-linux-android"; clang = "aarch64-linux-android26-clang"; ccKey = "aarch64_linux_android"; cargoKey = "AARCH64_LINUX_ANDROID"; }
    { abi = "armeabi-v7a"; target = "armv7-linux-androideabi"; clang = "armv7a-linux-androideabi26-clang"; ccKey = "armv7_linux_androideabi"; cargoKey = "ARMV7_LINUX_ANDROIDEABI"; }
    { abi = "x86_64"; target = "x86_64-linux-android"; clang = "x86_64-linux-android26-clang"; ccKey = "x86_64_linux_android"; cargoKey = "X86_64_LINUX_ANDROID"; }
    { abi = "x86"; target = "i686-linux-android"; clang = "i686-linux-android26-clang"; ccKey = "i686_linux_android"; cargoKey = "I686_LINUX_ANDROID"; }
  ];
  rustCargoVendor = pkgs.rustPlatform.importCargoLock {
    lockFile = ./rust-core/Cargo.lock;
  };
  rustCoreFor =
    spec:
    pkgs.stdenv.mkDerivation {
      pname = "vundabar-mobile-core-${spec.abi}";
      version = mobileVersion;
      src = pkgs.lib.cleanSourceWith {
        src = ./rust-core;
        filter =
          path: type:
          let
            rel = pkgs.lib.removePrefix (toString ./rust-core + "/") (toString path);
          in
          rel != "target" && !(pkgs.lib.hasPrefix "target/" rel);
      };

      nativeBuildInputs = [ androidRustToolchain pkgs.cargo ];
      dontStrip = false;

      configurePhase = ''
        runHook preConfigure
        mkdir -p .cargo
        sed "s|cargo-vendor-dir|${rustCargoVendor}|g" "${rustCargoVendor}/.cargo/config.toml" > .cargo/config.toml
        runHook postConfigure
      '';

      buildPhase = ''
        runHook preBuild
        export RUSTC=${androidRustToolchain}/bin/rustc
        export CARGO_HOME="$TMPDIR/cargo-home"
        export CARGO_TARGET_DIR="$TMPDIR/target"
        export CARGO_BUILD_JOBS="$NIX_BUILD_CORES"
        export PKG_CONFIG_ALLOW_CROSS=1
        export CARGO_TARGET_${spec.cargoKey}_LINKER="${ndkBin}/${spec.clang}"
        export CARGO_TARGET_${spec.cargoKey}_AR="${ndkBin}/llvm-ar"
        export CC_${spec.ccKey}="${ndkBin}/${spec.clang}"
        export CXX_${spec.ccKey}="${ndkBin}/${spec.clang}++"
        export AR_${spec.ccKey}="${ndkBin}/llvm-ar"
        export RANLIB_${spec.ccKey}="${ndkBin}/llvm-ranlib"
        cargo build --release --offline --locked --target ${spec.target} --manifest-path Cargo.toml
        runHook postBuild
      '';

      installPhase = ''
        mkdir -p "$out/lib"
        cp "$CARGO_TARGET_DIR/${spec.target}/release/libvundabar_mobile_core.so" "$out/lib/"
      '';
    };
  mobileCoreJni = pkgs.runCommand "vundabar-mobile-core-jni" { } ''
    mkdir -p "$out/jniLibs"
    ${pkgs.lib.concatMapStrings (spec: ''
      mkdir -p "$out/jniLibs/${spec.abi}"
      cp "${rustCoreFor spec}/lib/libvundabar_mobile_core.so" "$out/jniLibs/${spec.abi}/libvundabar_mobile_core.so"
    '') rustCoreAbis}
  '';

  mobileSrc = lib.cleanSourceWith {
    src = ./.;
    filter =
      path: type:
      let
        rel = lib.removePrefix (toString ./. + "/") (toString path);
        basename = baseNameOf rel;
      in
      !(basename == ".gradle"
        || basename == ".kotlin"
        || basename == "build"
        || basename == "target"
        || basename == "local.properties"
        || basename == "package.nix"
        || basename == "deps.json"
        || rel == "app/build"
        || lib.hasPrefix "app/build/" rel
        || rel == "rust-core/target"
        || lib.hasPrefix "rust-core/target/" rel);
  };

  # Offline Gradle dependency cache built through the nixpkgs mitm-cache proxy
  # (`gradle.fetchDeps`). `deps.json` is the pinned Gradle dependency lockfile
  # (same verified dependency set as the reference build, plus JUnit for the
  # JVM unit test task). The derivation name is kept stable so the pinned
  # artifact cache is content-addressed and reproducible; the app package
  # names remain `vundabar-mobile*`.
  mobileMitmCache = pkgs.gradle_9.fetchDeps {
    pkg = {
      pname = "luthesca-mobile";
    };
    data = lib.importJSON ./deps.json;
  };

  mobileVersion = (lib.importTOML ./rust-core/Cargo.toml).package.version;

  mkMobilePackage =
    {
      pname,
      gradleBuildTask,
      apkRelPath ? null,
      apkOutName ? null,
      extraGradleFlags ? [ ],
      installPhase ? ''
        runHook preInstall
        mkdir -p "$out"
        cp "${apkRelPath}" "$out/${apkOutName}"
        # Sanity check: the Kotlin sources must actually reach the APK DEX,
        # and the manifest must declare the launcher activity.
        python3 -c '
import sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z:
    dex = [n for n in z.namelist() if n.endswith(".dex")]
    assert dex, "APK contains no DEX!"
    blob = b"".join(z.read(d) for d in dex)
    assert b"MainActivity" in blob, "APK missing MainActivity in DEX!"
    assert b"dev/vundabar/mobile" in blob, "APK missing dev.vundabar.mobile classes!"
    nat = sorted(n for n in z.namelist() if n.endswith("libvundabar_mobile_core.so"))
    assert nat == [
        "lib/arm64-v8a/libvundabar_mobile_core.so",
        "lib/armeabi-v7a/libvundabar_mobile_core.so",
        "lib/x86/libvundabar_mobile_core.so",
        "lib/x86_64/libvundabar_mobile_core.so",
    ], f"APK missing native player ABIs: {nat}"
' "$out/${apkOutName}"
        runHook postInstall
      '',
      description,
    }:
    pkgs.stdenv.mkDerivation {
      inherit pname;
      version = mobileVersion;

      src = mobileSrc;

      nativeBuildInputs = [
        pkgs.gradle_9
        pkgs.jdk17
        pkgs.kotlin
      ]
      ++ lib.optionals (apkRelPath != null) [ pkgs.python3 ]
      ++ [
        androidPackages.platform-tools
      ];

      mitmCache = mobileMitmCache;
      VUNDABAR_JNI_LIBS = "${mobileCoreJni}/jniLibs";

      # Keep Android's per-user caches inside the build directory and point
      # Gradle at the pinned SDK; never rely on a host Android installation.
      preConfigure = ''
        export HOME="$TMPDIR/home"
        export ANDROID_HOME="${androidHome}"
        export ANDROID_SDK_ROOT="$ANDROID_HOME"
        export ANDROID_USER_HOME="$TMPDIR/.android"
        export GRADLE_USER_HOME="$TMPDIR/gradle"
        mkdir -p "$HOME" "$ANDROID_USER_HOME" "$GRADLE_USER_HOME"
        printf 'sdk.dir=%s\n' "$ANDROID_HOME" > local.properties
        # Keep the Gradle daemon heap bounded inside the sandbox.
        sed -i 's/-Xmx4096m/-Xmx2g/' gradle.properties
      '';

      gradleFlags = [
        "-Dorg.gradle.java.home=${pkgs.jdk17}"
        "-Dorg.gradle.project.android.aapt2FromMavenOverride=${androidHome}/build-tools/${buildToolsVersion}/aapt2"
      ] ++ extraGradleFlags;
      inherit gradleBuildTask installPhase;

      meta = {
        inherit description;
        platforms = [ "x86_64-linux" ];
      };
    };

  releaseVersion = mobileVersion;
in
{
  inherit androidPackages androidHome;
  rustCoreJni = mobileCoreJni;

  # Offline Gradle dependency cache (exposed for Nix diagnostics/CI checks).
  depsCache = mobileMitmCache;

  # Tools needed by `nix develop` for local `gradle :app:testDebugUnitTest`
  # and `gradle :app:assembleDebug` runs.
  devShellInputs = [
    pkgs.gradle_9
    pkgs.jdk17
    pkgs.kotlin
    pkgs.kotlin-language-server
    androidPackages.platform-tools
    androidSdk
  ];

  # Debug universal APK (`nix build .#mobile`).
  mobile = mkMobilePackage {
    pname = "vundabar-mobile";
    gradleBuildTask = ":app:assembleDebug";
    apkRelPath = "app/build/outputs/apk/debug/app-debug.apk";
    apkOutName = "vundabar-mobile.apk";
    description = "Vundabar native Android client (debug universal APK)";
  };

  # Reproducible offline JVM unit test suite (`nix build .#mobile-tests`).
  mobile-tests = mkMobilePackage {
    pname = "vundabar-mobile-tests";
    gradleBuildTask = ":app:testDebugUnitTest";
    installPhase = ''
      runHook preInstall
      mkdir -p "$out"
      cp -r app/build/test-results/testDebugUnitTest "$out/test-results"
      runHook postInstall
    '';
    description = "Vundabar Android client JVM unit tests";
  };

  # R8-minified, resource-shrunk release universal APK (`nix build .#mobile-release`).
  # The Nix build is unsigned: release signing material never enters the Nix
  # store, so the artifact is `vundabar-mobile-release-unsigned.apk`. Sign it
  # with `nix run .#publish-mobile-release` (VUNDABAR_RELEASE_* env vars) or a
  # local `gradle :app:assembleRelease` with those variables set.
  mobile-release = mkMobilePackage {
    pname = "vundabar-mobile-release";
    gradleBuildTask = ":app:assembleRelease";
    apkRelPath = "app/build/outputs/apk/release/app-release-unsigned.apk";
    apkOutName = "vundabar-mobile-release-unsigned.apk";
    extraGradleFlags = [
      "-Pandroid.enableR8.fullMode=true"
    ];
    description = "Vundabar native Android client (unsigned release R8-optimized universal APK; sign via publish-mobile-release)";
  };

  # Reproducible release export apps (`nix run .#publish-mobile` /
  # `nix run .#publish-mobile-release`). Builds the APK in Nix, copies it into
  # `releases/` with its `.sha256`, and optionally commits & pushes with
  # `--push [-m "commit message"]`.
  #
  # Release signing runs outside the sandbox with an operator-supplied keystore:
  #   VUNDABAR_RELEASE_STORE_FILE
  #   VUNDABAR_RELEASE_STORE_PASSWORD
  #   VUNDABAR_RELEASE_KEY_ALIAS
  #   VUNDABAR_RELEASE_KEY_PASSWORD (optional; defaults to store password)
  # Unsigned "release" artifacts are never published silently.
  mkPublishApp =
    {
      name,
      pkg,
      apkInName,
      variant,
      signRelease ? false,
    }:
    let
      apkName = "vundabar-mobile-v${releaseVersion}-universal-${variant}.apk";
      signSection = lib.optionalString signRelease ''
        apk_name="${apkName}"
        : "''${VUNDABAR_RELEASE_STORE_FILE:?release signing is not configured: set VUNDABAR_RELEASE_STORE_FILE, VUNDABAR_RELEASE_STORE_PASSWORD and VUNDABAR_RELEASE_KEY_ALIAS}"
        : "''${VUNDABAR_RELEASE_STORE_PASSWORD:?set VUNDABAR_RELEASE_STORE_PASSWORD}"
        : "''${VUNDABAR_RELEASE_KEY_ALIAS:?set VUNDABAR_RELEASE_KEY_ALIAS}"
        export VUNDABAR_RELEASE_KEY_PASSWORD="''${VUNDABAR_RELEASE_KEY_PASSWORD:-$VUNDABAR_RELEASE_STORE_PASSWORD}"
        export JAVA_HOME="''${JAVA_HOME:-${pkgs.jdk17}}"
        export PATH="${androidHome}/build-tools/${buildToolsVersion}:${pkgs.jdk17}/bin:$PATH"
        apksigner sign \
          --ks "$VUNDABAR_RELEASE_STORE_FILE" \
          --ks-pass "env:VUNDABAR_RELEASE_STORE_PASSWORD" \
          --ks-key-alias "$VUNDABAR_RELEASE_KEY_ALIAS" \
          --key-pass "env:VUNDABAR_RELEASE_KEY_PASSWORD" \
          --out "$out_dir/$apk_name" "$src_apk"
      '';
      copySection = lib.optionalString (!signRelease) ''
        apk_name="${apkName}"
        cp -f "$src_apk" "$out_dir/$apk_name"
      '';
    in
    pkgs.writeShellApplication {
      inherit name;
      runtimeInputs = [
        pkgs.coreutils
        pkgs.git
        pkgs.jdk17
      ];
      text = ''
        set -euo pipefail
        root="$(git rev-parse --show-toplevel)"
        out_dir="$root/releases"
        src_apk="${pkg}/${apkInName}"
        mkdir -p "$out_dir"

        do_push=0
        commit_msg=""
        while [ "$#" -gt 0 ]; do
          case "$1" in
            --push) do_push=1; shift ;;
            -m)
              [ "$#" -ge 2 ] || { echo "-m needs a commit message" >&2; exit 2; }
              commit_msg="$2"
              shift 2
              ;;
            *) echo "Unknown arg: $1" >&2; exit 2 ;;
          esac
        done

        ${signSection}${copySection}
        chmod 644 "$out_dir/$apk_name"
        (cd "$out_dir" && sha256sum "$apk_name" > "$apk_name.sha256")
        echo "Published: $out_dir/$apk_name"
        cat "$out_dir/$apk_name.sha256"

        if [ "$do_push" -eq 1 ]; then
          [ -n "$commit_msg" ] || commit_msg="chore(mobile): publish $apk_name"
          git -C "$root" add -A
          git -C "$root" commit -m "$commit_msg"
          git -C "$root" push moontier master
        fi
      '';
    };
}
