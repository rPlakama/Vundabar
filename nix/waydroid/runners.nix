# Waydroid runner factory (single source of truth for the runner scripts).
#
# `flake.nix` imports this module once and exposes the resulting derivations
# both as flake apps/packages (`nix run .#waydroid`, `.#waydroid-mobile`,
# `.#waydroid-tv`) and through `nixosModules.waydroid` (systemPackages), so the
# flake and the NixOS module run the exact same scripts. The shell
# implementations live in `nix/waydroid/scripts/`; this file only assembles
# them and bakes in the build-specific defaults:
#
#   @DEFAULT_APK@        -> ${mobilePackage}/${mobileApkName} (default APK)
#   @FALLBACK_WAYDROID@  -> ${waydroidPackage}/bin/waydroid (pinned CLI used
#                           only when `waydroid` is not on PATH)
#
# Binary names are deliberately `vundabar-waydroid*` so installing the runners
# alongside nixpkgs' `waydroid` package (NixOS module systemPackages) never
# collides with the `waydroid` CLI. The flake app/package attribute names are
# `waydroid`, `waydroid-mobile` and `waydroid-tv`.
{
  pkgs,
  lib,
  mobilePackage,
  mobileApkName ? "vundabar-mobile.apk",
  waydroidPackage ? pkgs.waydroid,
}:
let
  scriptsDir = ./scripts;
  readScript = name: builtins.readFile (scriptsDir + "/${name}");
  substitutions = {
    "@DEFAULT_APK@" = lib.escapeShellArg "${mobilePackage}/${mobileApkName}";
    "@FALLBACK_WAYDROID@" = lib.escapeShellArg "${waydroidPackage}/bin/waydroid";
  };
  assemble =
    parts:
    lib.concatStringsSep "\n\n" (
      map (
        part:
        builtins.replaceStrings (builtins.attrNames substitutions) (builtins.attrValues substitutions) (
          readScript part
        )
      ) parts
    );

  # coreutils: timeout, nohup, env, mkdir, tail, tr, basename, printf/sleep.
  # aapt (aapt2): APK inspection for package/activity/Leanback auto-detection.
  # android-tools (adb): rootless launch/verification channel for mobile/TV.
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
    }:
    pkgs.writeShellApplication {
      inherit name runtimeInputs;
      text = assemble parts;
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

  # `nix run .#waydroid-mobile` -> install + launch the default Vundabar APK.
  waydroid-mobile = mkRunner {
    name = "vundabar-waydroid-mobile";
    description = "Install and launch the Vundabar Android client inside Waydroid";
    runtimeInputs = apkRuntimeInputs;
    parts = [
      "common.sh"
      "apk.sh"
      "android-shell.sh"
      "server-hint.sh"
      "runner-mobile.sh"
    ];
  };

  # `nix run .#waydroid-tv` -> 1920x1080 @ 320 dpi (960x540 dp) + Leanback launch.
  waydroid-tv = mkRunner {
    name = "vundabar-waydroid-tv";
    description = "Install and launch the Vundabar Android client in Waydroid Google TV / Leanback test mode";
    runtimeInputs = apkRuntimeInputs;
    parts = [
      "common.sh"
      "session-stop.sh"
      "apk.sh"
      "android-shell.sh"
      "server-hint.sh"
      "runner-tv.sh"
    ];
  };
}
