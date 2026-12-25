# NixOS integration for running the Vundabar Android client under Waydroid
# (`nixosModules.waydroid`, options under `vundabar.waydroid`).
#
# This module is a thin glue layer on top of nixpkgs' `virtualisation.waydroid`:
# it turns Waydroid on and installs the same runner derivations that the flake
# exposes as `nix run .#waydroid`, `.#waydroid-mobile` and `.#waydroid-tv`.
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
  defaultMobile = self.packages.${system}.mobile;
  flakePackages = self.packages.${system};
  # Prefer the exact derivations exposed as flake apps/packages so that
  # `nix run .#waydroid-mobile` and the system profile run identical binaries.
  # Only when `mobilePackage` is overridden do we build runner variants with
  # the consumer's nixpkgs and the overridden APK.
  flakeRunnersAvailable =
    flakePackages ? waydroid && flakePackages ? waydroid-mobile && flakePackages ? waydroid-tv;
  customRunners = import ./runners.nix {
    inherit pkgs lib;
    mobilePackage = cfg.mobilePackage;
    waydroidPackage = config.virtualisation.waydroid.package;
  };
  runners =
    if cfg.mobilePackage == defaultMobile && flakeRunnersAvailable then
      {
        inherit (flakePackages) waydroid waydroid-mobile waydroid-tv;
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

    mobilePackage = lib.mkOption {
      type = lib.types.package;
      default = defaultMobile;
      defaultText = lib.literalExpression "self.packages.${pkgs.stdenv.hostPlatform.system}.mobile";
      description = ''
        Android client package whose `vundabar-mobile.apk` is installed by default
        by `vundabar-waydroid-mobile` and `vundabar-waydroid-tv`. Defaults to
        `packages.<system>.mobile` (the debug APK, package id
        `dev.vundabar.mobile.debug`). The release APK
        (`packages.<system>.mobile-release`, package id `dev.vundabar.mobile`) can
        be installed with `--apk PATH` or by overriding this option; overriding
        rebuilds the runner derivations with the consumer's nixpkgs so the baked
        default APK matches.
      '';
    };

    installRunners = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Add `vundabar-waydroid`, `vundabar-waydroid-mobile`, `vundabar-waydroid-tv`
        and `android-tools` (adb) to `environment.systemPackages`. The runner
        binaries are prefixed with `vundabar-` so they never collide with the
        `waydroid` CLI, which `virtualisation.waydroid` installs itself (from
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
      runners.waydroid-mobile
      runners.waydroid-tv
      pkgs.android-tools
    ];
  };
}
