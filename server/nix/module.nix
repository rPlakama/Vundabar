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
  eb = cfg.externalBridge;
  isUnixIngress = eb.listenMode == "unix";
  yamlFormat = pkgs.formats.yaml { };

  formattedHost =
    if lib.hasInfix ":" cfg.host && !(lib.hasPrefix "[" cfg.host) then
      "[${cfg.host}]"
    else
      cfg.host;
  effectiveBind =
    if cfg.bind != null then cfg.bind else "${formattedHost}:${toString cfg.port}";
  effectivePort =
    if cfg.bind != null then
      lib.toInt (lib.last (lib.splitString ":" cfg.bind))
    else
      cfg.port;

  ao3Config = {
    base_url = cfg.ao3.baseUrl;
    rate_limit_rpm = cfg.ao3.rateLimitRpm;
  }
  // lib.optionalAttrs (cfg.ao3.flaresolverrUrl != null) {
    flaresolverr_url = cfg.ao3.flaresolverrUrl;
  };

  baseConfig = {
    server = {
      bind_addr = effectiveBind;
    }
    // lib.optionalAttrs eb.enable {
      internal_rpc_socket = eb.internalRpcSocket;
      internal_rpc_allow_subprocesses = eb.allowSubprocesses;
      internal_rpc_allow_admin = eb.allowAdmin;
    };
    storage = {
      data_dir = cfg.dataDir;
      cache_dir = cfg.cacheDir;
      transcode_dir = cfg.transcodeDir;
      fsync_interval_secs = cfg.fsyncIntervalSecs;
    };
    security = {
      secure_cookies = cfg.secureCookies;
      allow_private_provider_endpoints = cfg.allowPrivateProviderEndpoints;
    };
    search_index_budget_mib = cfg.searchIndexBudgetMib;
    hw_transcode = cfg.hwTranscode;
    declarative_libraries = map (l: {
      name = l.name;
      space = l.space;
      kind = l.kind;
      root_path = l.rootPath;
      options = (lib.optionalAttrs l.autoMatchMetadata { auto_match_metadata = true; }) // l.options;
    }) cfg.libraries;
    imperative_libraries = cfg.imperativeLibraries;
    ao3 = ao3Config;
  };

  generatedConfig = yamlFormat.generate "vundabar-env.yaml" (
    lib.recursiveUpdate baseConfig cfg.extraSettings
  );

  allReadOnlyRoots = lib.unique (cfg.libraryRoots ++ map (l: l.rootPath) cfg.libraries);
  needsDri = cfg.hwTranscode == "vaapi" || cfg.hwTranscode == "qsv";
  watchKinds = [
    "films"
    "series"
    "anime"
  ];
  readKinds = [
    "manga"
    "novels"
    "books"
  ];
  invalidLibraryKinds = builtins.filter (
    l:
    (l.space == "watch" && !(builtins.elem l.kind watchKinds))
    || (l.space == "read" && !(builtins.elem l.kind readKinds))
  ) cfg.libraries;

  # Wrapper scripts resolve peer numeric UIDs dynamically from NSS at start time
  # so SO_PEERCRED works cleanly without hardcoded UID numbers.
  coreStartScript = pkgs.writeShellScript "vundabar-server-start" ''
    set -euo pipefail
    ${lib.optionalString eb.enable ''
      export VUNDABAR_INTERNAL_RPC_PEER_UID="$(${pkgs.coreutils}/bin/id -u ${lib.escapeShellArg eb.userInternal})"
    ''}
    exec ${lib.getExe cfg.package}
  '';

  internalStartScript = pkgs.writeShellScript "vundabar-internal-start" ''
    set -euo pipefail
    export VUNDABAR_EXTERNAL_PEER_UID="$(${pkgs.coreutils}/bin/id -u ${lib.escapeShellArg eb.userExternal})"
    exec ${lib.getExe eb.internalPackage}
  '';

  internalBridgeEnv = {
    VUNDABAR_EXT_SOCKET = eb.extSocket;
    VUNDABAR_INTERNAL_RPC_SOCKET = eb.internalRpcSocket;
    VUNDABAR_ALLOW_WRITES = if eb.allowWrites then "true" else "false";
    VUNDABAR_ALLOW_SUBPROCESSES = if eb.allowSubprocesses then "true" else "false";
    VUNDABAR_ALLOW_ADMIN = if eb.allowAdmin then "true" else "false";
    VUNDABAR_JSON_RPM = toString eb.rateLimitRpm;
    VUNDABAR_MEDIA_RPM = toString eb.mediaRateLimitRpm;
    VUNDABAR_LOG = cfg.logLevel;
  };

  internalBridgeConfig = yamlFormat.generate "vundabar-internal.yaml" {
    ext_socket = eb.extSocket;
    internal_rpc_socket = eb.internalRpcSocket;
    allow_writes = eb.allowWrites;
    allow_subprocesses = eb.allowSubprocesses;
    allow_admin = eb.allowAdmin;
    json_rpm = eb.rateLimitRpm;
    media_rpm = eb.mediaRateLimitRpm;
    max_streams_per_account = eb.maxStreamsPerAccount;
    max_streams_global = eb.maxConcurrentStreams;
  };

  externalBridgeConfig = yamlFormat.generate "vundabar-external.yaml" (
    {
      listen_mode = eb.listenMode;
      ext_socket = eb.extSocket;
      rate_limit_rpm = eb.rateLimitRpm;
      allow_admin = eb.allowAdmin;
    }
    // lib.optionalAttrs isUnixIngress {
      http_socket = eb.httpSocket;
    }
    // lib.optionalAttrs (!isUnixIngress) {
      bind_addr = eb.bindAddr;
    }
  );

  lanAndTailscaleDeny = [
    "192.168.0.0/16"
    "10.0.0.0/8"
    "172.16.0.0/12"
    "100.64.0.0/10"
    "fe80::/10"
    "fc00::/7"
  ];
in
{
  options.services.vundabar = {
    enable = lib.mkEnableOption "Vundabar self-hosted Watch + Read media library";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.vundabar-server;
      defaultText = lib.literalExpression "self.packages.\${pkgs.stdenv.hostPlatform.system}.vundabar-server";
      description = "Vundabar server package.";
    };

    user = lib.mkOption {
      type = lib.types.str;
      default = "vundabar";
      description = "System user under which the Vundabar service runs.";
    };

    group = lib.mkOption {
      type = lib.types.str;
      default = "vundabar";
      description = "Primary group under which the Vundabar service runs.";
    };

    extraGroups = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "media" ];
      description = ''
        Additional groups for the Vundabar service user (for example to grant
        read-only access to shared media directories). `render` and `video` are
        added automatically when `hwTranscode` is `"vaapi"` or `"qsv"`.
      '';
    };

    host = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1";
      example = "0.0.0.0";
      description = ''
        IP address or host interface the Vundabar server binds to. Ignored when
        `bind` is explicitly set.
      '';
    };

    port = lib.mkOption {
      type = lib.types.port;
      default = 8097;
      description = ''
        TCP port the Vundabar server listens on. Ignored when `bind` is
        explicitly set.
      '';
    };

    bind = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      example = "127.0.0.1:8097";
      description = ''
        Optional explicit `host:port` bind address override. When unset (`null`),
        the bind address is constructed from `host` and `port`.
      '';
    };

    openFirewall = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Open the configured Vundabar TCP port in the NixOS firewall.";
    };

    dataDir = lib.mkOption {
      type = lib.types.str;
      default = "/var/lib/vundabar";
      description = "Directory storing `library.db`, `media.db`, `env.yaml`, `ao3.key`, and backups.";
    };

    cacheDir = lib.mkOption {
      type = lib.types.str;
      default = "/var/cache/vundabar";
      description = "Directory storing artwork, pages, chapters, subtitles, fonts, trickplay, and translation caches.";
    };

    transcodeDir = lib.mkOption {
      type = lib.types.str;
      default = "/var/cache/vundabar/transcode";
      description = "Directory storing per-session temporary HLS transcode segments.";
    };

    fsyncIntervalSecs = lib.mkOption {
      type = lib.types.ints.between 0 3600;
      default = 20;
      description = "Batched SQLite WAL fsync interval in seconds (0–3600).";
    };

    searchIndexBudgetMib = lib.mkOption {
      type = lib.types.ints.between 8 1024;
      default = 64;
      description = "In-memory nucleo fuzzy search index budget in MiB (8–1024).";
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
      description = "DRI render device exposed to the service when `hwTranscode` is `vaapi` or `qsv`.";
    };

    secureCookies = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Mark session cookies Secure (keep enabled behind HTTPS).";
    };

    allowPrivateProviderEndpoints = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Allow explicitly configured provider endpoints (such as a local Ollama,
        LibreTranslate, or AO3 instance) to resolve to private/loopback
        addresses. Untrusted metadata/artwork URLs always remain strict.
      '';
    };

    ao3 = {
      baseUrl = lib.mkOption {
        type = lib.types.str;
        default = "https://archiveofourown.org";
        description = "Base URL for the passive, rate-governed AO3 client.";
      };

      rateLimitRpm = lib.mkOption {
        type = lib.types.ints.between 1 120;
        default = 20;
        description = "Maximum AO3 requests per minute (1–120).";
      };

      flaresolverrUrl = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = null;
        example = "http://127.0.0.1:8191/v1";
        description = "Optional FlareSolverr-compatible endpoint for AO3 challenge solving.";
      };
    };

    logLevel = lib.mkOption {
      type = lib.types.str;
      default = "info";
      example = "vundabar_server=debug,info";
      description = "`tracing_subscriber::EnvFilter` directive passed via `VUNDABAR_LOG`.";
    };

    probeConcurrency = lib.mkOption {
      type = lib.types.nullOr (lib.types.ints.between 1 64);
      default = null;
      description = "Optional Watch scanner `ffprobe` concurrency override (`VUNDABAR_PROBE_CONCURRENCY`, 1–64).";
    };

    startupTrace = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Emit cold-start phase timings to stderr (`VUNDABAR_STARTUP_TRACE=1`).";
    };

    environmentFile = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      description = "Optional systemd `EnvironmentFile` for secret `VUNDABAR_*` overrides (e.g. sops-nix or agenix).";
    };

    extraEnvironment = lib.mkOption {
      type = lib.types.attrsOf lib.types.str;
      default = { };
      description = "Additional environment variables passed to `vundabar-server`.";
    };

    extraSettings = lib.mkOption {
      type = lib.types.attrsOf lib.types.anything;
      default = { };
      description = "Additional YAML settings recursively merged into the generated `env.yaml`.";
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
            autoMatchMetadata = lib.mkOption {
              type = lib.types.bool;
              default = false;
              description = "Enable automatic metadata matching (`options.auto_match_metadata`) for this library.";
            };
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

    externalBridge = {
      enable = lib.mkEnableOption "isolated 3-tier external API bridge (vundabar-external <-> vundabar-internal <-> vundabar-server)";

      internalPackage = lib.mkOption {
        type = lib.types.package;
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.vundabar-internal;
        defaultText = lib.literalExpression "self.packages.\${pkgs.stdenv.hostPlatform.system}.vundabar-internal";
        description = "Pure-Rust vundabar-internal policy airlock package.";
      };

      externalPackage = lib.mkOption {
        type = lib.types.package;
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.vundabar-external;
        defaultText = lib.literalExpression "self.packages.\${pkgs.stdenv.hostPlatform.system}.vundabar-external";
        description = "Pure-Rust vundabar-external HTTP edge package.";
      };

      userInternal = lib.mkOption {
        type = lib.types.str;
        default = "vundabar-int";
        description = "Dedicated system user for vundabar-internal.";
      };

      userExternal = lib.mkOption {
        type = lib.types.str;
        default = "vundabar-ext";
        description = "Dedicated system user for vundabar-external.";
      };

      intRpcGroup = lib.mkOption {
        type = lib.types.str;
        default = "vundabar-int-rpc";
        description = "Socket group shared between vundabar-server and vundabar-internal.";
      };

      extRpcGroup = lib.mkOption {
        type = lib.types.str;
        default = "vundabar-ext-rpc";
        description = "Socket group shared between vundabar-internal and vundabar-external.";
      };

      internalRpcSocket = lib.mkOption {
        type = lib.types.str;
        default = "/run/vundabar-server/internal.sock";
        description = "Unix domain socket path for vundabar-server internal RPC.";
      };

      extSocket = lib.mkOption {
        type = lib.types.str;
        default = "/run/vundabar-bridge/ext.sock";
        description = "Unix domain socket path between vundabar-external and vundabar-internal.";
      };

      listenMode = lib.mkOption {
        type = lib.types.enum [
          "unix"
          "tcp"
        ];
        default = "unix";
        description = "Ingress listener mode for vundabar-external (`unix` keeps PrivateNetwork=true).";
      };

      httpSocket = lib.mkOption {
        type = lib.types.str;
        default = "/run/vundabar-external/http.sock";
        description = "Unix domain socket path for reverse-proxy ingress when listenMode = \"unix\".";
      };

      bindAddr = lib.mkOption {
        type = lib.types.str;
        default = "127.0.0.1:8098";
        description = "TCP bind address when listenMode = \"tcp\".";
      };

      proxyGroup = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = null;
        example = "nginx";
        description = "Optional reverse-proxy group granted access to /run/vundabar-external/http.sock.";
      };

      allowWrites = lib.mkOption {
        type = lib.types.bool;
        default = false;
        description = "Allow progress/favorite/bookmark/collection sync writes across the external bridge.";
      };

      allowSubprocesses = lib.mkOption {
        type = lib.types.bool;
        default = false;
        description = "Allow internal RPC transcoding (HLS remux/encode + session control) and cache misses to spawn ffmpeg/unrar/mutool/ddjvu (false = cache/direct-play only).";
      };

      allowAdmin = lib.mkOption {
        type = lib.types.bool;
        default = false;
        description = "Allow opted-in admin API keys (allow_external = true + admin scope) to invoke /api/v1/admin/* over the external bridge.";
      };

      rateLimitRpm = lib.mkOption {
        type = lib.types.ints.between 1 20000;
        default = 120;
        description = "Per-account/IP JSON request rate limit per minute.";
      };

      mediaRateLimitRpm = lib.mkOption {
        type = lib.types.ints.between 1 20000;
        default = 300;
        description = "Per-account media/page request rate limit per minute.";
      };

      maxConcurrentStreams = lib.mkOption {
        type = lib.types.ints.between 1 256;
        default = 16;
        description = "Global cap on concurrent external media streams.";
      };

      maxStreamsPerAccount = lib.mkOption {
        type = lib.types.ints.between 1 64;
        default = 4;
        description = "Per-account cap on concurrent external media streams.";
      };

      allowLoopback = lib.mkOption {
        type = lib.types.bool;
        default = true;
        description = "Allow loopback traffic on vundabar.service while denying RFC1918 LAN and Tailscale 100.64.0.0/10.";
      };
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = invalidLibraryKinds == [ ];
        message = "services.vundabar.libraries: kind must match space (watch: films|series|anime; read: manga|novels|books). Invalid: ${
          lib.concatMapStringsSep ", " (l: "${l.name} (${l.space}/${l.kind})") invalidLibraryKinds
        }";
      }
    ];

    networking.firewall.allowedTCPPorts = lib.mkIf cfg.openFirewall [ effectivePort ];

    users.users.${cfg.user} = lib.mkIf (cfg.user == "vundabar") {
      isSystemUser = true;
      group = cfg.group;
      extraGroups = lib.unique (
        cfg.extraGroups
        ++ lib.optionals eb.enable [ eb.intRpcGroup ]
        ++ lib.optionals needsDri [
          "render"
          "video"
        ]
      );
    };
    users.groups.${cfg.group} = lib.mkIf (cfg.group == "vundabar") { };

    users.users.${eb.userInternal} = lib.mkIf eb.enable {
      isSystemUser = true;
      group = eb.intRpcGroup;
      extraGroups = [ eb.extRpcGroup ];
    };
    users.users.${eb.userExternal} = lib.mkIf eb.enable {
      isSystemUser = true;
      group = eb.extRpcGroup;
      extraGroups = lib.optionals (eb.proxyGroup != null) [ eb.proxyGroup ];
    };
    users.groups.${eb.intRpcGroup} = lib.mkIf eb.enable { };
    users.groups.${eb.extRpcGroup} = lib.mkIf eb.enable { };

    systemd.tmpfiles.rules = [
      "d '${cfg.dataDir}' 0700 ${cfg.user} ${cfg.group} -"
      "d '${cfg.cacheDir}' 0750 ${cfg.user} ${cfg.group} -"
      "d '${cfg.transcodeDir}' 0750 ${cfg.user} ${cfg.group} -"
    ]
    ++ lib.optionals eb.enable [
      # Setgid runtime dirs ensure created Unix sockets inherit the exact RPC group.
      "d /run/vundabar-server 2750 ${cfg.user} ${eb.intRpcGroup} -"
      "d /run/vundabar-bridge 2750 ${eb.userInternal} ${eb.extRpcGroup} -"
      "d /run/vundabar-external 2750 ${eb.userExternal} ${
        if eb.proxyGroup != null then eb.proxyGroup else eb.extRpcGroup
      } -"
    ];

    systemd.services.vundabar = {
      description = "Vundabar self-hosted Watch + Read media library";
      after = [ "network-online.target" ];
      wants = [ "network-online.target" ];
      wantedBy = [ "multi-user.target" ];

      environment = {
        VUNDABAR_CONFIG = "${cfg.dataDir}/env.yaml";
        VUNDABAR_LOG = cfg.logLevel;
        # Cap glibc malloc arenas to limit RSS fragmentation across Tokio/Rayon workers.
        MALLOC_ARENA_MAX = "2";
      }
      // lib.optionalAttrs (cfg.probeConcurrency != null) {
        VUNDABAR_PROBE_CONCURRENCY = toString cfg.probeConcurrency;
      }
      // lib.optionalAttrs cfg.startupTrace {
        VUNDABAR_STARTUP_TRACE = "1";
      }
      // cfg.extraEnvironment;

      serviceConfig = {
        User = cfg.user;
        Group = cfg.group;
        UMask = "0077";
        ExecStartPre = "${pkgs.coreutils}/bin/install -m 0600 ${generatedConfig} ${cfg.dataDir}/env.yaml";
        ExecStart = "${coreStartScript}";
        Restart = "on-failure";
        RestartSec = "5s";
        TimeoutStopSec = "30";

        # Hardening.
        ProtectSystem = "strict";
        ProtectHome = true;
        PrivateTmp = true;
        NoNewPrivileges = true;
        LockPersonality = true;
        CapabilityBoundingSet = "";
        MemoryDenyWriteExecute = true;
        ProtectKernelTunables = true;
        ProtectKernelModules = true;
        ProtectKernelLogs = true;
        ProtectControlGroups = true;
        RestrictNamespaces = true;
        RestrictSUIDSGID = true;
        SystemCallFilter = [
          "@system-service"
          "~@privileged"
        ];
        IPAddressDeny = lanAndTailscaleDeny;
        IPAddressAllow = lib.optionals eb.allowLoopback [ "localhost" ];
        RestrictAddressFamilies = [
          "AF_UNIX"
          "AF_INET"
          "AF_INET6"
        ];
        ReadWritePaths = [
          cfg.dataDir
          cfg.cacheDir
          cfg.transcodeDir
        ]
        ++ lib.optionals eb.enable [ "/run/vundabar-server" ];
        ReadOnlyPaths = allReadOnlyRoots;
        PrivateDevices = !needsDri;
        DeviceAllow = lib.optionals needsDri [
          "${cfg.renderDevice} rw"
        ];
        # Library roots are strictly read-only; the service may only write
        # under its state/cache/transcode directories.
        BindReadOnlyPaths = allReadOnlyRoots;
      }
      // lib.optionalAttrs (cfg.environmentFile != null) {
        EnvironmentFile = cfg.environmentFile;
      };
    };

    systemd.services.vundabar-internal = lib.mkIf eb.enable {
      description = "Vundabar isolated external bridge policy airlock (AF_UNIX only)";
      after = [ "vundabar.service" ];
      requires = [ "vundabar.service" ];
      wantedBy = [ "multi-user.target" ];

      environment = internalBridgeEnv // {
        VUNDABAR_INTERNAL_CONFIG = internalBridgeConfig;
      };

      serviceConfig = {
        User = eb.userInternal;
        Group = eb.intRpcGroup;
        UMask = "0007";
        ExecStart = "${internalStartScript}";
        Restart = "on-failure";
        RestartSec = "3s";
        TimeoutStopSec = "15";

        # Maximum kernel/network isolation: zero IP stack, zero disk state.
        # Keep the host user namespace so SO_PEERCRED resolves vundabar-external's
        # real numeric UID instead of overflowuid (65534).
        PrivateNetwork = true;
        RestrictAddressFamilies = [ "AF_UNIX" ];
        PrivateDevices = true;
        CapabilityBoundingSet = "";
        MemoryDenyWriteExecute = true;
        ProtectSystem = "strict";
        ProtectHome = true;
        PrivateTmp = true;
        ProtectKernelTunables = true;
        ProtectKernelModules = true;
        ProtectKernelLogs = true;
        ProtectControlGroups = true;
        RestrictNamespaces = true;
        RestrictSUIDSGID = true;
        NoNewPrivileges = true;
        LockPersonality = true;
        SystemCallFilter = [
          "@system-service"
          "~@privileged"
          "~@resources"
        ];
        ReadWritePaths = [ "/run/vundabar-bridge" ];
        ReadOnlyPaths = [ ];
      };
    };

    systemd.services.vundabar-external = lib.mkIf eb.enable {
      description = "Vundabar isolated external bridge HTTP edge (pure Rust)";
      after = [ "vundabar-internal.service" ];
      requires = [ "vundabar-internal.service" ];
      wantedBy = [ "multi-user.target" ];

      environment = {
        VUNDABAR_EXTERNAL_CONFIG = externalBridgeConfig;
        VUNDABAR_LOG = cfg.logLevel;
      };

      serviceConfig = {
        User = eb.userExternal;
        Group = eb.extRpcGroup;
        SupplementaryGroups = lib.optionals (eb.proxyGroup != null) [ eb.proxyGroup ];
        UMask = "0007";
        ExecStart = "${lib.getExe eb.externalPackage}";
        Restart = "on-failure";
        RestartSec = "3s";
        TimeoutStopSec = "15";

        # Stateless, diskless, secret-less edge process.
        PrivateNetwork = isUnixIngress;
        RestrictAddressFamilies =
          if isUnixIngress then
            [ "AF_UNIX" ]
          else
            [
              "AF_UNIX"
              "AF_INET"
              "AF_INET6"
            ];
        IPAddressDeny = lib.optionals (!isUnixIngress) [ "any" ];
        PrivateUsers = true;
        PrivateDevices = true;
        CapabilityBoundingSet = "";
        MemoryDenyWriteExecute = true;
        ProtectSystem = "strict";
        ProtectHome = true;
        PrivateTmp = true;
        ProtectKernelTunables = true;
        ProtectKernelModules = true;
        ProtectKernelLogs = true;
        ProtectControlGroups = true;
        RestrictNamespaces = true;
        RestrictSUIDSGID = true;
        NoNewPrivileges = true;
        LockPersonality = true;
        SystemCallFilter = [
          "@system-service"
          "~@privileged"
          "~@resources"
        ];
        ReadWritePaths = [ "/run/vundabar-external" ];
        ReadOnlyPaths = [ ];
      };
    };
  };
}
