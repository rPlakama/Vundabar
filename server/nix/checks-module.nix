# Fast pure-eval NixOS module contract checks for Vundabar.
# `nix flake check` evaluates these without building a full system.
{
  pkgs,
  lib,
  evalModule,
}:
let
  sampleCfg = evalModule {
    enable = true;
    openFirewall = true;
    bind = "127.0.0.1:8097";
    hwTranscode = "vaapi";
    libraries = [
      {
        name = "Anime";
        space = "watch";
        kind = "anime";
        rootPath = "/mnt/media/anime";
      }
      {
        name = "Manga";
        space = "read";
        kind = "manga";
        rootPath = "/mnt/media/manga";
      }
    ];
  };
  svc = sampleCfg.systemd.services.vundabar.serviceConfig;
  fwPorts = sampleCfg.networking.firewall.allowedTCPPorts;
  generated = svc.ExecStartPre;

  customCfg = evalModule {
    enable = true;
    host = "0.0.0.0";
    port = 9091;
    openFirewall = true;
    extraGroups = [ "media" ];
    allowPrivateProviderEndpoints = true;
    logLevel = "vundabar_server=debug";
    probeConcurrency = 8;
    startupTrace = true;
    ao3 = {
      baseUrl = "https://ao3.example.test";
      rateLimitRpm = 10;
      flaresolverrUrl = "http://127.0.0.1:8191/v1";
    };
    extraEnvironment.VUNDABAR_FFPROBE = "/usr/bin/ffprobe";
  };
  customSvc = customCfg.systemd.services.vundabar;
  customFwPorts = customCfg.networking.firewall.allowedTCPPorts;
  customUserGroups = customCfg.users.users.vundabar.extraGroups;

  bridgeCfg = evalModule {
    enable = true;
    externalBridge = {
      enable = true;
      proxyGroup = "nginx";
    };
  };
  bridgeCore = bridgeCfg.systemd.services.vundabar.serviceConfig;
  bridgeInt = bridgeCfg.systemd.services.vundabar-internal.serviceConfig;
  bridgeExt = bridgeCfg.systemd.services.vundabar-external.serviceConfig;
in
{
  module-hardening-contract = pkgs.runCommand "vundabar-module-contract" { } ''
    test "${svc.ProtectSystem}" = "strict"
    test "${svc.UMask}" = "0077"
    test "${toString svc.TimeoutStopSec}" = "30"
    test "${svc.User}" = "vundabar"
    test "${lib.concatStringsSep "," svc.ReadOnlyPaths}" = "/mnt/media/anime,/mnt/media/manga"
    test "${lib.concatStringsSep "," svc.BindReadOnlyPaths}" = "/mnt/media/anime,/mnt/media/manga"
    test "${toString (svc ? BindPaths)}" = ""
    test "${lib.concatStringsSep "," (map toString fwPorts)}" = "8097"
    # env.yaml is installed 0600 before the service starts without chown
    # (SystemCallFilter excludes @privileged/@chown, which would trigger SIGSYS).
    case "${generated}" in
      *"install -m 0600"*) ;;
      *) echo "ExecStartPre must install env.yaml with mode 0600" >&2; exit 1 ;;
    esac
    case "${generated}" in
      *" -o "*|*" -g "*) echo "ExecStartPre must not pass -o/-g (SIGSYS under ~@privileged)" >&2; exit 1 ;;
    esac

    # Custom host/port, firewall, groups, and environment options.
    test "${lib.concatStringsSep "," (map toString customFwPorts)}" = "9091"
    test "${lib.concatStringsSep "," customUserGroups}" = "media"
    test "${customSvc.environment.VUNDABAR_LOG}" = "vundabar_server=debug"
    test "${customSvc.environment.VUNDABAR_PROBE_CONCURRENCY}" = "8"
    test "${customSvc.environment.VUNDABAR_STARTUP_TRACE}" = "1"
    test "${customSvc.environment.VUNDABAR_FFPROBE}" = "/usr/bin/ffprobe"

    # Extract generated YAML store path from ExecStartPre and verify contents.
    yaml_path="$(printf '%s' ${lib.escapeShellArg customSvc.serviceConfig.ExecStartPre} | awk '{print $(NF-1)}')"
    grep -Eq "bind_addr: [\"']?0\.0\.0\.0:9091[\"']?" "$yaml_path"
    grep -Eq "allow_private_provider_endpoints: true" "$yaml_path"
    grep -Eq "base_url: [\"']?https://ao3\.example\.test[\"']?" "$yaml_path"
    grep -Eq "rate_limit_rpm: 10" "$yaml_path"
    grep -Eq "flaresolverr_url: [\"']?http://127\.0\.0\.1:8191/v1[\"']?" "$yaml_path"

    # External bridge 3-tier isolation invariants.
    case "${lib.concatStringsSep "," bridgeCore.IPAddressDeny}" in
      *"192.168.0.0/16"* ) ;;
      *) echo "vundabar.service must deny RFC1918 192.168.0.0/16" >&2; exit 1 ;;
    esac
    case "${lib.concatStringsSep "," bridgeCore.IPAddressDeny}" in
      *"100.64.0.0/10"* ) ;;
      *) echo "vundabar.service must deny Tailscale 100.64.0.0/10" >&2; exit 1 ;;
    esac
    test "${lib.boolToString bridgeInt.PrivateNetwork}" = "true"
    test "${toString (bridgeInt ? PrivateUsers)}" = ""
    test "${lib.concatStringsSep "," bridgeInt.RestrictAddressFamilies}" = "AF_UNIX"
    test "${bridgeInt.CapabilityBoundingSet}" = ""
    test "${lib.boolToString bridgeInt.MemoryDenyWriteExecute}" = "true"
    test "${lib.concatStringsSep "," bridgeInt.ReadWritePaths}" = "/run/vundabar-bridge"
    test "${lib.boolToString bridgeExt.PrivateNetwork}" = "true"
    test "${bridgeExt.Group}" = "vundabar-ext-rpc"
    test "${lib.concatStringsSep "," bridgeExt.SupplementaryGroups}" = "nginx"
    test "${lib.concatStringsSep "," bridgeExt.RestrictAddressFamilies}" = "AF_UNIX"
    test "${bridgeExt.CapabilityBoundingSet}" = ""
    test "${lib.boolToString bridgeExt.MemoryDenyWriteExecute}" = "true"
    test "${lib.concatStringsSep "," bridgeExt.ReadWritePaths}" = "/run/vundabar-external"
    touch "$out"
  '';
}
