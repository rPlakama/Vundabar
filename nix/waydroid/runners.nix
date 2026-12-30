# Waydroid runner factory (single source of truth for the runner scripts).
#
# `flake.nix` imports this module once and exposes the resulting derivations
# both as flake apps/packages (`nix run .#waydroid`, `.#android`,
# `.#google-tv`) and through `nixosModules.waydroid` (systemPackages), so the
# flake and the NixOS module run the exact same scripts. The shell
# implementations live in `nix/waydroid/scripts/`; this file only assembles
# them and bakes in the build-specific defaults:
#
#   @APK_PREFIX@            -> release APK filename prefix (`vundabar-` or
#                              `vundabar-google-tv-`) resolved from `releases/`
#   @DEFAULT_RELEASES_DIR@  -> optional fallback releases directory (empty by
#                              default; runners auto-discover `<repo>/releases`)
#   @FALLBACK_WAYDROID@     -> ${waydroidPackage}/bin/waydroid (pinned CLI used
#                              only when `waydroid` is not on PATH)
#
# Binary names are deliberately `vundabar-waydroid*` so installing the runners
# alongside nixpkgs' `waydroid` package (NixOS module systemPackages) never
# collides with the `waydroid` CLI. The flake app/package attribute names are
# `waydroid`, `android` and `google-tv`.
{
  pkgs,
  lib,
  waydroidPackage ? pkgs.waydroid,
  defaultReleasesDir ? "",
}:
let
  scriptsDir = ./scripts;
  readScript =
    part:
    if builtins.isPath part then builtins.readFile part else builtins.readFile (scriptsDir + "/${part}");
  baseSubstitutions = {
    "@FALLBACK_WAYDROID@" = lib.escapeShellArg "${waydroidPackage}/bin/waydroid";
    "@DEFAULT_RELEASES_DIR@" = lib.escapeShellArg defaultReleasesDir;
  };
  assemble =
    extraSubs: parts:
    let
      substitutions = baseSubstitutions // extraSubs;
    in
    lib.concatStringsSep "\n\n" (
      map (
        part:
        builtins.replaceStrings (builtins.attrNames substitutions) (builtins.attrValues substitutions) (
          readScript part
        )
      ) parts
    );

  # coreutils: timeout, nohup, env, mkdir, tail, tr, basename, sort, printf/sleep.
  # aapt (aapt2): APK inspection for package/activity/Leanback auto-detection.
  # android-tools (adb): rootless launch/verification channel for Android/TV.
  baseRuntimeInputs = [ pkgs.coreutils ];
  apkRuntimeInputs = baseRuntimeInputs ++ [
    pkgs.aapt
    pkgs.android-tools
  ];

  mkRunner =
    {
      name,
      description,
      parts,
      runtimeInputs,
      extraSubs ? { },
    }:
    pkgs.writeShellApplication {
      inherit name runtimeInputs;
      text = assemble extraSubs parts;
      meta = { inherit description; };
    };
in
{
  # `nix run .#waydroid` -> ensure container + session, show the Android UI.
  waydroid = mkRunner {
    name = "vundabar-waydroid";
    description = "Start/inspect/stop Waydroid and open its Android UI (Vundabar test helper)";
    runtimeInputs = baseRuntimeInputs;
    parts = [
      "common.sh"
      "session-stop.sh"
      "runner-session.sh"
    ];
  };

  # `nix run .#android` -> install + launch the latest `releases/vundabar-<version>.apk`.
  android = mkRunner {
    name = "vundabar-waydroid-android";
    description = "Install and launch the latest Vundabar Android release APK inside Waydroid";
    runtimeInputs = apkRuntimeInputs;
    extraSubs = {
      "@APK_PREFIX@" = lib.escapeShellArg "vundabar-";
    };
    parts = [
      "common.sh"
      ../android/apk-resolve.sh
      ../android/launch-helpers.sh
      "apk.sh"
      "android-shell.sh"
      "server-hint.sh"
      "runner-android.sh"
    ];
  };

  # `nix run .#google-tv` -> 1920x1080 @ 320 dpi (960x540 dp) + Leanback launch
  # of the latest `releases/vundabar-google-tv-<version>.apk`.
  google-tv = mkRunner {
    name = "vundabar-waydroid-google-tv";
    description = "Install and launch the latest Vundabar Google TV release APK inside Waydroid";
    runtimeInputs = apkRuntimeInputs;
    extraSubs = {
      "@APK_PREFIX@" = lib.escapeShellArg "vundabar-google-tv-";
    };
    parts = [
      "common.sh"
      "session-stop.sh"
      ../android/apk-resolve.sh
      ../android/launch-helpers.sh
      "apk.sh"
      "android-shell.sh"
      "server-hint.sh"
      "runner-google-tv.sh"
    ];
  };
}
