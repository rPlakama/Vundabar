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
  androidPackages = pkgs.androidenv.composeAndroidPackages {
    platformVersions = [ "37.0" ];
    buildToolsVersions = [ "36.0.0" "37.0.0" ];
    includeCmake = false;
    includeNDK = false;
  };
  androidSdk = androidPackages.androidsdk;
  androidHome = "${androidSdk}/libexec/android-sdk";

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

  mobileVersion = "0.1.3";

  mkMobilePackage =
    {
      pname,
      gradleBuildTask,
      apkRelPath,
      apkOutName,
      extraGradleFlags ? [ ],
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
        pkgs.python3
        androidPackages.platform-tools
      ];

      mitmCache = mobileMitmCache;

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
        "-Dorg.gradle.project.android.aapt2FromMavenOverride=${androidHome}/build-tools/37.0.0/aapt2"
      ] ++ extraGradleFlags;
      inherit gradleBuildTask;

      installPhase = ''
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
' "$out/${apkOutName}"
        runHook postInstall
      '';

      meta = {
        inherit description;
        platforms = [ "x86_64-linux" ];
      };
    };

  releaseVersion = mobileVersion;
in
{
  inherit androidPackages androidHome;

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
  mobile-tests = pkgs.stdenv.mkDerivation {
    pname = "vundabar-mobile-tests";
    version = mobileVersion;
    src = mobileSrc;
    nativeBuildInputs = [
      pkgs.gradle_9
      pkgs.jdk17
      pkgs.kotlin
      androidPackages.platform-tools
    ];
    mitmCache = mobileMitmCache;
    preConfigure = ''
      export HOME="$TMPDIR/home"
      export ANDROID_HOME="${androidHome}"
      export ANDROID_SDK_ROOT="$ANDROID_HOME"
      export ANDROID_USER_HOME="$TMPDIR/.android"
      export GRADLE_USER_HOME="$TMPDIR/gradle"
      mkdir -p "$HOME" "$ANDROID_USER_HOME" "$GRADLE_USER_HOME"
      printf 'sdk.dir=%s\n' "$ANDROID_HOME" > local.properties
      sed -i 's/-Xmx4096m/-Xmx2g/' gradle.properties
    '';
    gradleFlags = [
      "-Dorg.gradle.java.home=${pkgs.jdk17}"
      "-Dorg.gradle.project.android.aapt2FromMavenOverride=${androidHome}/build-tools/37.0.0/aapt2"
    ];
    gradleBuildTask = ":app:testDebugUnitTest";
    installPhase = ''
      runHook preInstall
      mkdir -p "$out"
      cp -r app/build/test-results/testDebugUnitTest "$out/test-results"
      runHook postInstall
    '';
    meta = {
      description = "Vundabar Android client JVM unit tests";
      platforms = [ "x86_64-linux" ];
    };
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
        export JAVA_HOME="''${JAVA_HOME:-${pkgs.jdk17}}"
        export PATH="${androidHome}/build-tools/37.0.0:${pkgs.jdk17}/bin:$PATH"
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
