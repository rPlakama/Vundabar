# NixOS integration for running the Vundabar Android & Google TV clients under
# Waydroid (`nixosModules.waydroid`, options under `vundabar.waydroid`).
#
# This module is a thin glue layer on top of nixpkgs' `virtualisation.waydroid`:
# it turns Waydroid on and installs the same runner derivations that the flake
# exposes as `nix run .#waydroid`, `.#android` and `.#google-tv`.
# Everything kernel/container related comes from nixpkgs' module:
#   * `virtualisation.waydroid.enable = true` (the `package` option stays
#     user-configurable, including `waydroid-nftables`);
#   * `waydroid-container.service` (ExecStart = `<pkg>/bin/waydroid container start`),
#     `environment.etc."gbinder.d/waydroid.conf"`, `services.dbus.packages`,
#     `virtualisation.lxc.enable`, `networking.firewall.trustedInterfaces = [ "waydroid0" ]`,
#     `boot.kernelParams = [ "psi=1" ]` and `system.requiredKernelConfig`
#     (ANDROID_BINDER_IPC, ANDROID_BINDERFS, MEMFD_CREATE).
#
# The module does NOT touch the kernel: an incompatible kernel makes the
# `virtualisation.waydroid` assertions / `requiredKernelConfig` fail the
# system build, exactly as if the user had enabled `virtualisation.waydroid`
# directly. See docs/waydroid.md for the supported kernel setups (e.g.
# nix-cachyos-kernel or a custom config with binder_linux + PSI).
{ self }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.vundabar.waydroid;
  system = pkgs.stdenv.hostPlatform.system;
  flakePackages = self.packages.${system};
  # Prefer the exact derivations exposed as flake apps/packages so that
  # `nix run .#android` / `.#google-tv` and the system profile run identical
  # binaries. Only when `releasesDir` is overridden do we build runner variants
  # with the consumer's nixpkgs and baked fallback directory.
  flakeRunnersAvailable =
    flakePackages ? waydroid && flakePackages ? android && flakePackages ? google-tv;
  customRunners = import ./runners.nix {
    inherit pkgs lib;
    waydroidPackage = config.virtualisation.waydroid.package;
    defaultReleasesDir = if cfg.releasesDir == null then "" else cfg.releasesDir;
  };
  runners =
    if cfg.releasesDir == null && flakeRunnersAvailable then
      {
        inherit (flakePackages) waydroid android google-tv;
      }
    else
      customRunners;
in
{
  options.vundabar.waydroid = {
    enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Enable the Waydroid integration: turn on nixpkgs' `virtualisation.waydroid`
        and install the Vundabar Waydroid runners (when `installRunners` is true).
        Set to `false` to disable the whole integration (the runners are then not
        installed and `virtualisation.waydroid` is left alone).
      '';
    };

    releasesDir = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = ''
        Optional fallback directory containing `vundabar-<version>.apk` and
        `vundabar-google-tv-<version>.apk` when `vundabar-waydroid-android` or
        `vundabar-waydroid-google-tv` is run outside a repository checkout
        without `--releases-dir` or `VUNDABAR_RELEASES_DIR`. When `null`
        (default), the runners auto-discover `<repo>/releases` from `$PWD` and
        the exact flake derivations are installed.
      '';
    };

    installRunners = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Add `vundabar-waydroid`, `vundabar-waydroid-android`,
        `vundabar-waydroid-google-tv` and `android-tools` (adb) to
        `environment.systemPackages`. The runner binaries are prefixed with
        `vundabar-` so they never collide with the `waydroid` CLI, which
        `virtualisation.waydroid` installs itself (from
        `virtualisation.waydroid.package`, `waydroid` or `waydroid-nftables`).
        The runners resolve the `waydroid` CLI from PATH first and only fall back
        to their pinned copy, so the host `virtualisation.waydroid.package`
        (including an nftables build) is what they drive.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    virtualisation.waydroid.enable = true;

    environment.systemPackages = lib.optionals cfg.installRunners [
      runners.waydroid
      runners.android
      runners.google-tv
      pkgs.android-tools
    ];
  };
}
