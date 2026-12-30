# Nix-managed KVM Android Emulator runner factory (`android` & `google-tv`).
#
# Runs completely unprivileged from `nix run .#android` and `nix run .#google-tv`
# with zero host setup (no Waydroid, no root/sudo, no NixOS module, no binder):
#   * `android`   -> API 36 x86_64 `google_apis` phone emulator
#                    (default APK: highest `releases/vundabar-<version>.apk`)
#   * `google-tv` -> API 36 x86_64 `android-tv` real Google TV / Leanback emulator
#                    (default APK: highest `releases/vundabar-google-tv-<version>.apk`)
#
# Shared APK release-discovery, aapt2 inspection, and am start/monkey launch
# helpers come from `nix/android/apk-resolve.sh` and
# `nix/android/launch-helpers.sh` (single source of truth shared with Waydroid).
{
  pkgs,
  lib,
  phoneSdk ? null,
  tvSdk ? null,
  defaultReleasesDir ? "",
}:
let
  buildToolsVersion = "36.0.0";

  mkEmulatorSdk =
    systemImageType:
    (pkgs.androidenv.composeAndroidPackages {
      cmdLineToolsVersion = "8.0";
      platformVersions = [ "36" ];
      buildToolsVersions = [ buildToolsVersion ];
      includeEmulator = true;
      includeSystemImages = true;
      includeCmake = false;
      includeNDK = false;
      systemImageTypes = [ systemImageType ];
      abiVersions = [ "x86_64" ];
    }).androidsdk;

  resolvedPhoneSdk = if phoneSdk != null then phoneSdk else mkEmulatorSdk "google_apis";
  resolvedTvSdk = if tvSdk != null then tvSdk else mkEmulatorSdk "android-tv";

  readText = path: builtins.readFile path;
  apkResolveText = readText ../android/apk-resolve.sh;
  launchHelpersText = readText ../android/launch-helpers.sh;
  runnerText = readText ./scripts/runner.sh;

  mkEmulatorRunner =
    {
      name,
      description,
      sdk,
      mode,
      apkPrefix,
      avdName,
      systemImage,
      screenWidth,
      screenHeight,
      screenDensity,
    }:
    let
      substitutions = {
        "@ANDROID_SDK_ROOT@" = lib.escapeShellArg "${sdk}/libexec/android-sdk";
        "@BUILD_TOOLS_DIR@" = lib.escapeShellArg "${sdk}/libexec/android-sdk/build-tools/${buildToolsVersion}";
        "@EMU_MODE@" = lib.escapeShellArg mode;
        "@APK_PREFIX@" = lib.escapeShellArg apkPrefix;
        "@DEFAULT_RELEASES_DIR@" = lib.escapeShellArg defaultReleasesDir;
        "@AVD_NAME@" = lib.escapeShellArg avdName;
        "@SYSTEM_IMAGE@" = lib.escapeShellArg systemImage;
        "@SCREEN_WIDTH@" = lib.escapeShellArg screenWidth;
        "@SCREEN_HEIGHT@" = lib.escapeShellArg screenHeight;
        "@SCREEN_DENSITY@" = lib.escapeShellArg screenDensity;
        "@JAVA_HOME@" = lib.escapeShellArg "${pkgs.jdk17}";
      };
      render =
        text:
        builtins.replaceStrings (builtins.attrNames substitutions) (builtins.attrValues substitutions) text;
    in
    pkgs.writeShellApplication {
      inherit name;
      runtimeInputs = [
        pkgs.coreutils
        pkgs.gnugrep
        pkgs.jdk17
        pkgs.aapt
      ];
      text = render (apkResolveText + "\n\n" + launchHelpersText + "\n\n" + runnerText);
      meta = { inherit description; };
    };
in
{
  android = mkEmulatorRunner {
    name = "vundabar-android";
    description = "Run the latest Vundabar Android release APK in a Nix-managed KVM Android emulator";
    sdk = resolvedPhoneSdk;
    mode = "android";
    apkPrefix = "vundabar-";
    avdName = "vundabar-android-api36";
    systemImage = "system-images;android-36;google_apis;x86_64";
    screenWidth = "1080";
    screenHeight = "2400";
    screenDensity = "420";
  };

  google-tv = mkEmulatorRunner {
    name = "vundabar-google-tv";
    description = "Run the latest Vundabar Google TV release APK in a Nix-managed KVM Android TV emulator";
    sdk = resolvedTvSdk;
    mode = "google-tv";
    apkPrefix = "vundabar-google-tv-";
    avdName = "vundabar-google-tv-api36";
    systemImage = "system-images;android-36;android-tv;x86_64";
    screenWidth = "1920";
    screenHeight = "1080";
    screenDensity = "320";
  };
}
