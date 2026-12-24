# Hardened NixOS service module for Vundabar (services.vundabar).
#
# Runs the self-contained server under a dedicated unprivileged user with
# strict sandboxing: media roots are exposed read-only (`ReadOnlyPaths`),
# state/cache/transcode directories are the only writable paths, and the
# generated env.yaml is installed with mode 0600 as a pre-start step.
{ self }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.vundabar;
  yamlFormat = pkgs.formats.yaml { };

  generatedConfig = yamlFormat.generate "vundabar-env.yaml" {
    server.bind_addr = cfg.bind;
    storage = {
      data_dir = cfg.dataDir;
      cache_dir = cfg.cacheDir;
      transcode_dir = cfg.transcodeDir;
      fsync_interval_secs = cfg.fsyncIntervalSecs;
    };
    security.secure_cookies = cfg.secureCookies;
    search_index_budget_mib = cfg.searchIndexBudgetMib;
    hw_transcode = cfg.hwTranscode;
    declarative_libraries = map (l: {
      name = l.name;
      space = l.space;
      kind = l.kind;
      root_path = l.rootPath;
      options = l.options;
    }) cfg.libraries;
    imperative_libraries = cfg.imperativeLibraries;
  };

  allReadOnlyRoots = lib.unique (cfg.libraryRoots ++ map (l: l.rootPath) cfg.libraries);
  needsDri = cfg.hwTranscode == "vaapi" || cfg.hwTranscode == "qsv";
  bindPort = lib.toInt (lib.last (lib.splitString ":" cfg.bind));
in
{
  options.services.vundabar = {
    enable = lib.mkEnableOption "Vundabar self-hosted Watch + Read media library";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.vundabar-server;
      description = "Vundabar server package.";
    };

    bind = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1:8097";
      description = "TCP address the server listens on.";
    };

    openFirewall = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Open the configured Vundabar TCP port in the NixOS firewall.";
    };

    dataDir = lib.mkOption {
      type = lib.types.str;
      default = "/var/lib/vundabar";
    };

    cacheDir = lib.mkOption {
      type = lib.types.str;
      default = "/var/cache/vundabar";
    };

    transcodeDir = lib.mkOption {
      type = lib.types.str;
      default = "/var/cache/vundabar/transcode";
    };

    fsyncIntervalSecs = lib.mkOption {
      type = lib.types.ints.unsigned;
      default = 20;
      description = "Batched SQLite WAL fsync interval (seconds).";
    };

    searchIndexBudgetMib = lib.mkOption {
      type = lib.types.ints.positive;
      default = 64;
      description = "In-memory nucleo fuzzy search index budget.";
    };

    hwTranscode = lib.mkOption {
      type = lib.types.enum [
        "auto"
        "none"
        "vaapi"
        "qsv"
        "nvenc"
      ];
      default = "none";
      description = "Hardware transcode backend hint.";
    };

    renderDevice = lib.mkOption {
      type = lib.types.str;
      default = "/dev/dri/renderD128";
    };

    secureCookies = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Mark session cookies Secure (enable behind HTTPS).";
    };

    imperativeLibraries = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Allow admins to add/edit libraries from the Admin dashboard.";
    };

    libraryRoots = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Additional media root directories exposed read-only to the server.";
    };

    libraries = lib.mkOption {
      type = lib.types.listOf (
        lib.types.submodule {
          options = {
            name = lib.mkOption { type = lib.types.str; };
            space = lib.mkOption {
              type = lib.types.enum [
                "watch"
                "read"
              ];
            };
            kind = lib.mkOption {
              type = lib.types.enum [
                "films"
                "series"
                "anime"
                "manga"
                "novels"
                "books"
              ];
            };
            rootPath = lib.mkOption { type = lib.types.str; };
            options = lib.mkOption {
              type = lib.types.attrsOf lib.types.anything;
              default = { };
            };
          };
        }
      );
      default = [ ];
      description = "Declarative libraries upserted at boot (never auto-scanned).";
    };
  };

  config = lib.mkIf cfg.enable {
    networking.firewall.allowedTCPPorts = lib.mkIf cfg.openFirewall [ bindPort ];

    users.users.vundabar = {
      isSystemUser = true;
      group = "vundabar";
      extraGroups = lib.optionals needsDri [
        "render"
        "video"
      ];
    };
    users.groups.vundabar = { };

    systemd.tmpfiles.rules = [
      "d '${cfg.dataDir}' 0700 vundabar vundabar -"
      "d '${cfg.cacheDir}' 0750 vundabar vundabar -"
      "d '${cfg.transcodeDir}' 0750 vundabar vundabar -"
    ];

    systemd.services.vundabar = {
      description = "Vundabar self-hosted Watch + Read media library";
      after = [ "network-online.target" ];
      wants = [ "network-online.target" ];
      wantedBy = [ "multi-user.target" ];

      serviceConfig = {
        User = "vundabar";
        Group = "vundabar";
        UMask = "0077";
        ExecStartPre = "${pkgs.coreutils}/bin/install -m 0600 -o vundabar -g vundabar ${generatedConfig} ${cfg.dataDir}/env.yaml";
        ExecStart = "${lib.getExe cfg.package}";
        Environment = [
          "VUNDABAR_CONFIG=${cfg.dataDir}/env.yaml"
        ];
        Restart = "on-failure";
        RestartSec = "5s";
        TimeoutStopSec = "30";

        # Hardening.
        ProtectSystem = "strict";
        ProtectHome = true;
        PrivateTmp = true;
        NoNewPrivileges = true;
        LockPersonality = true;
        RestrictAddressFamilies = [
          "AF_UNIX"
          "AF_INET"
          "AF_INET6"
        ];
        ReadWritePaths = [
          cfg.dataDir
          cfg.cacheDir
          cfg.transcodeDir
        ];
        ReadOnlyPaths = allReadOnlyRoots;
        PrivateDevices = !needsDri;
        DeviceAllow = lib.optionals needsDri [
          "${cfg.renderDevice} rw"
        ];
        # Library roots are strictly read-only; the service may only write
        # under its state/cache/transcode directories.
        BindPaths = lib.optionals (allReadOnlyRoots != [ ]) (map (p: "${p}:${p}:ro") allReadOnlyRoots);
      };
    };
  };
}
