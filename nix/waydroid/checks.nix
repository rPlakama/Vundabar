# Container-free checks for the Waydroid integration, wired into
# `checks.x86_64-linux` (run by `nix flake check`).
#
# 1. waydroid-module-eval (pure eval, no build): evaluates
#    `nixosModules.waydroid` together with nixpkgs' `virtualisation.waydroid`
#    and asserts the wiring: Waydroid enabled, waydroid-container.service,
#    gbinder config, psi=1, LXC, waydroid0 trusted interface, binder/MEMFD
#    kernel-config entries, the runner + android-tools packages, and the
#    disable / installRunners=false / custom-mobilePackage branches.
#    It only forces specific config attributes (never system.build.toplevel),
#    so no kernel-config assertion is triggered and no system is built.
# 2. waydroid-runners-test: builds the runners with a stub mobile package
#    (small text file) and a stub waydroid CLI, then runs
#    tests/waydroid/run-tests.sh against them using fake waydroid/adb/
#    systemctl/sudo CLIs. This does NOT build the Android APK, does not fetch
#    or drive the real Waydroid CLI and never touches binder/containers; it
#    exercises the real runner scripts for --help/--dry-run, status/stop,
#    installation verification, launch verification/fallbacks, TV display
#    props + session restart, --restore and the Leanback intent ordering.
{
  pkgs,
  lib,
  waydroidModule,
  mobilePackage,
  testsDir,
}:
let
  system = "x86_64-linux";

  evalWaydroid =
    extra:
    (lib.nixosSystem {
      modules = [
        waydroidModule
        {
          nixpkgs.hostPlatform = system;
        }
        extra
      ];
    }).config;

  defaultCfg = evalWaydroid { };
  disabledCfg = evalWaydroid { vundabar.waydroid.enable = false; };
  noRunnersCfg = evalWaydroid { vundabar.waydroid.installRunners = false; };
  customMobileCfg = evalWaydroid { vundabar.waydroid.mobilePackage = pkgs.hello; };

  bool = b: if b then "1" else "0";
  pkgNames = cfg: map lib.getName cfg.environment.systemPackages;
  runnerNames = cfg: builtins.filter (n: lib.hasPrefix "vundabar-waydroid" n) (pkgNames cfg);
  hasPkg = cfg: name: builtins.elem name (pkgNames cfg);
  hasWaydroidCli = cfg: lib.any (p: lib.hasPrefix "waydroid" (lib.getName p)) cfg.environment.systemPackages;
  hasKernelConfig =
    pattern: builtins.any (c: lib.hasInfix pattern (c.message or "")) defaultCfg.system.requiredKernelConfig;
  containerExecStart = defaultCfg.systemd.services.waydroid-container.serviceConfig.ExecStart;
  gbinderConf = defaultCfg.environment.etc."gbinder.d/waydroid.conf".source;

  moduleEvalCheck = pkgs.runCommand "vundabar-waydroid-module-eval" { } ''
    set -eu
    check() {
      if [ "$2" != "$3" ]; then
        printf 'waydroid module check %s failed: got %s, want %s\n' "$1" "$2" "$3" >&2
        exit 1
      fi
    }
    # Waydroid itself is enabled through nixpkgs' module, including its service.
    check virtualisation.waydroid.enable "${bool defaultCfg.virtualisation.waydroid.enable}" "1"
    check container-service "${bool (defaultCfg.systemd.services ? waydroid-container)}" "1"
    check container-exec-start "${bool (lib.hasInfix "waydroid container start" containerExecStart)}" "1"
    check gbinder-conf "${bool (gbinderConf != "")}" "1"
    check kernel-param-psi "${bool (builtins.elem "psi=1" defaultCfg.boot.kernelParams)}" "1"
    check lxc "${bool defaultCfg.virtualisation.lxc.enable}" "1"
    check trusted-waydroid0 "${bool (builtins.elem "waydroid0" defaultCfg.networking.firewall.trustedInterfaces)}" "1"
    check kernel-binder-ipc "${bool (hasKernelConfig "CONFIG_ANDROID_BINDER_IPC")}" "1"
    check kernel-binderfs "${bool (hasKernelConfig "CONFIG_ANDROID_BINDERFS")}" "1"
    check kernel-memfd "${bool (hasKernelConfig "CONFIG_MEMFD_CREATE")}" "1"

    # Runner derivations + adb are installed, and the waydroid CLI comes from
    # virtualisation.waydroid. The runners keep their `vundabar-` binary names.
    check runners-installed "${lib.concatStringsSep "," (runnerNames defaultCfg)}" "vundabar-waydroid,vundabar-waydroid-mobile,vundabar-waydroid-tv"
    check android-tools "${bool (hasPkg defaultCfg "android-tools")}" "1"
    check waydroid-cli "${bool (hasWaydroidCli defaultCfg)}" "1"
    check mobile-package "${bool (defaultCfg.vundabar.waydroid.mobilePackage == mobilePackage)}" "1"

    # Disabled branch: nothing from Waydroid/Vundabar is enabled or installed.
    check disabled-virtualisation "${bool disabledCfg.virtualisation.waydroid.enable}" "0"
    check disabled-container-service "${bool (disabledCfg.systemd.services ? waydroid-container)}" "0"
    check disabled-runners "${lib.concatStringsSep "," (runnerNames disabledCfg)}" ""
    check disabled-android-tools "${bool (hasPkg disabledCfg "android-tools")}" "0"

    # installRunners = false: Waydroid stays enabled, runners/adb are not added.
    check no-runners-virtualisation "${bool noRunnersCfg.virtualisation.waydroid.enable}" "1"
    check no-runners-runners "${lib.concatStringsSep "," (runnerNames noRunnersCfg)}" ""
    check no-runners-android-tools "${bool (hasPkg noRunnersCfg "android-tools")}" "0"
    check no-runners-waydroid-cli "${bool (hasWaydroidCli noRunnersCfg)}" "1"

    # mobilePackage override is accepted and still installs the runners.
    check custom-mobile "${lib.getName customMobileCfg.vundabar.waydroid.mobilePackage}" "hello"
    check custom-mobile-runners "${lib.concatStringsSep "," (runnerNames customMobileCfg)}" "vundabar-waydroid,vundabar-waydroid-mobile,vundabar-waydroid-tv"
    touch "$out"
  '';

  # Stubs for the runner check: a tiny placeholder APK (aapt2 cannot parse it,
  # so the runners use the filename heuristic / --package override, exactly the
  # fallback path) and a placeholder waydroid CLI (the tests inject
  # tests/waydroid/fake-waydroid through VUNDABAR_WAYDROID_BIN). Neither the
  # Android client nor Waydroid itself is built for this check.
  stubMobile = pkgs.runCommand "vundabar-mobile-stub" { } ''
    mkdir -p "$out"
    printf 'not a real APK (waydroid runner test stub)\n' > "$out/vundabar-mobile.apk"
  '';
  stubWaydroid = pkgs.writeShellScriptBin "waydroid" ''
    echo "stub waydroid CLI; tests/waydroid/run-tests.sh injects VUNDABAR_WAYDROID_BIN" >&2
    exit 1
  '';
  testRunners = import ./runners.nix {
    inherit pkgs lib;
    mobilePackage = stubMobile;
    waydroidPackage = stubWaydroid;
  };

  runnerTestCheck = pkgs.runCommand "vundabar-waydroid-runners-test" {
    nativeBuildInputs = [
      pkgs.bash
      pkgs.coreutils
      pkgs.gnugrep
    ];
  } ''
    bash ${testsDir}/run-tests.sh \
      ${testRunners.waydroid}/bin/vundabar-waydroid \
      ${testRunners.waydroid-mobile}/bin/vundabar-waydroid-mobile \
      ${testRunners.waydroid-tv}/bin/vundabar-waydroid-tv
    touch "$out"
  '';
in
{
  waydroid-module-eval = moduleEvalCheck;
  waydroid-runners-test = runnerTestCheck;
}
