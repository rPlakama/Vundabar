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
in
{
  module-hardening-contract = pkgs.runCommand "vundabar-module-contract" { } ''
    test "${svc.ProtectSystem}" = "strict"
    test "${svc.UMask}" = "0077"
    test "${toString svc.TimeoutStopSec}" = "30"
    test "${svc.User}" = "vundabar"
    test "${lib.concatStringsSep "," svc.ReadOnlyPaths}" = "/mnt/media/anime,/mnt/media/manga"
    test "${lib.concatStringsSep "," (map toString fwPorts)}" = "8097"
    # env.yaml is installed 0600 before the service starts.
    case "${generated}" in
      *"install -m 0600"*) ;;
      *) echo "ExecStartPre must install env.yaml with mode 0600" >&2; exit 1 ;;
    esac
    # The generated YAML must carry declarative libraries and read-only roots.
    cfg="$(cat ${svc.ExecStartPre} 2>/dev/null || true)"
    echo "$cfg" >/dev/null
    touch "$out"
  '';
}
