# Cloudflare Tunnel, Pi-hole, Vundabar + External on NixOS

This guide sets up a split-horizon NixOS deployment for **Vundabar**:

- **Private (LAN + Tailscale):** Pi-hole resolves `*.example.com` to your host's LAN and Tailscale IPs; Caddy terminates wildcard TLS (Cloudflare DNS-01 ACME), restricts access to local/Tailscale CIDRs, and proxies `vundabar.example.com` to `vundabar-server` (`127.0.0.1:9882`).
- **Public (Internet):** Cloudflare Tunnel (`cloudflared`) exposes **only** `vundabar-ext.example.com` to a loopback-only Caddy listener (`127.0.0.1:8098`), which forwards requests over the Unix socket `/run/vundabar-external/http.sock` into the three-tier [External Bridge](external-bridge.md).

---

## Architecture

```mermaid
flowchart LR
  subgraph Private["LAN & Tailscale"]
    LC["Browser / Android / Desktop"] -->|"DNS"| PH["Pi-hole FTL"]
    LC -->|"HTTPS vundabar.example.com"| CL["Caddy (Wildcard TLS + IP Allowlist)"]
    CL --> VS["vundabar-server (127.0.0.1:9882)"]
  end

  subgraph Public["Internet"]
    RC["Remote Client (API Key)"] -->|"HTTPS vundabar-ext.example.com"| CF["Cloudflare Tunnel (cloudflared)"]
    CF -->|"HTTP 127.0.0.1:8098"| CE["Caddy (Loopback Bridge)"]
    CE -->|"unix:/run/vundabar-external/http.sock"| EXT["vundabar-external"]
    EXT --> INT["vundabar-internal"]
    INT --> VS
  end
```

---

## Prerequisites & Secrets

This setup uses `sops-nix` for two Cloudflare secrets (never commit plaintext values):

1. **`cloudflare/api`** — environment file read by ACME (`acme:acme`, mode `0400`) for DNS-01 wildcard certificates:
   ```ini
   CF_DNS_API_TOKEN=<token with Zone:DNS:Edit for your domain>
   ```
2. **`cloudflare/tunnel-credentials`** — the JSON credentials file produced by `cloudflared tunnel create <name>` (`root:root`, mode `0400`; systemd `LoadCredential` reads it before dropping privileges).

In the Cloudflare dashboard, point a CNAME for `vundabar-ext.<domain>` to `<tunnelID>.cfargotunnel.com` (proxied). Do **not** create a public DNS record for `vundabar.<domain>`.

---

## 1. Unified DNS & Reverse Proxy (`unified-dns.nix`)

Configures Pi-hole FTL (with ad-blocking lists, WAL DB, and a daily gravity timer), wildcard ACME certificates via Cloudflare DNS-01, and Caddy virtual hosts restricted to LAN + Tailscale CIDRs.

```nix
{
  config,
  lib,
  ...
}:
let
  cfg = config.features.unifiedDNS;
  piholeCfg = config.services.pihole-ftl;
  domain = config.core.domain;
  currentIP = config.core.ip;

  portOf = svc: if builtins.isInt svc then svc else svc.port;
  extraConfigOf = svc: if builtins.isInt svc then "" else svc.extraConfig;

  mkDnsRecords =
    ip: lib.mapAttrsToList (name: _: "${ip} ${name}.${domain}") cfg.proxyServices;

  adblockLists = [
    # Core ads, trackers & telemetry
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/pro.plus.txt";
      description = "HaGeZi Multi PRO++";
    }
    {
      url = "https://adguardteam.github.io/AdGuardSDNSFilter/Filters/filter.txt";
      description = "AdGuard DNS filter";
    }
    {
      url = "https://raw.githubusercontent.com/StevenBlack/hosts/master/alternates/fakenews-gambling/hosts";
      description = "StevenBlack Unified + Fakenews + Gambling";
    }
    {
      url = "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=hosts&showintro=0&mimetype=plaintext";
      description = "Peter Lowe's Ad and Tracking Server List";
    }
    {
      url = "https://adaway.org/hosts.txt";
      description = "AdAway Default";
    }
    {
      url = "https://raw.githubusercontent.com/anudeepND/blacklist/master/adservers.txt";
      description = "AnudeepND Adservers";
    }
    {
      url = "https://hostfiles.frogeye.fr/firstparty-trackers-hosts.txt";
      description = "Frogeye First-party trackers";
    }
    {
      url = "https://v.firebog.net/hosts/Easyprivacy.txt";
      description = "Firebog EasyPrivacy";
    }

    # Anti-malware, phishing & scams
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/fake.txt";
      description = "HaGeZi Fake";
    }
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/popupads.txt";
      description = "HaGeZi Pop-Up Ads";
    }
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/hoster.txt";
      description = "HaGeZi Badware Hoster";
    }
    {
      url = "https://malware-filter.gitlab.io/malware-filter/urlhaus-filter-domains-online.txt";
      description = "URLhaus Malicious Domains";
    }
    {
      url = "https://malware-filter.gitlab.io/malware-filter/phishing-filter-domains.txt";
      description = "Phishing Domains Blocklist";
    }
    {
      url = "https://phishing.army/download/phishing_army_blocklist_extended.txt";
      description = "Phishing Army Extended";
    }
    {
      url = "https://raw.githubusercontent.com/DandelionSprout/adfilt/master/Alternate%20versions%20Anti-Malware%20List/AntiMalwareHosts.txt";
      description = "DandelionSprout Anti-Malware";
    }
    {
      url = "https://v.firebog.net/hosts/Prigent-Malware.txt";
      description = "Firebog Prigent Malware";
    }
    {
      url = "https://v.firebog.net/hosts/Prigent-Crypto.txt";
      description = "Firebog Prigent Cryptojacking";
    }
    {
      url = "https://raw.githubusercontent.com/PolishFiltersTeam/KADhosts/master/KADhosts.txt";
      description = "KADhosts";
    }

    # Gambling
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/gambling.txt";
      description = "HaGeZi Gambling";
    }

    # Native OS / Smart TV telemetry
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/native.winoffice.txt";
      description = "HaGeZi Native - Windows & Office";
    }
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/native.apple.txt";
      description = "HaGeZi Native - Apple";
    }
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/native.samsung.txt";
      description = "HaGeZi Native - Samsung";
    }
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/native.amazon.txt";
      description = "HaGeZi Native - Amazon";
    }
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/native.xiaomi.txt";
      description = "HaGeZi Native - Xiaomi";
    }
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/native.lgwebos.txt";
      description = "HaGeZi Native - LG webOS";
    }
    {
      url = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/native.tiktok.txt";
      description = "HaGeZi Native - TikTok";
    }

    # Allowlist to reduce false positives
    {
      url = "https://raw.githubusercontent.com/anudeepND/whitelist/master/domains/whitelist.txt";
      type = "allow";
      description = "AnudeepND Whitelist";
    }
  ];
in
{
  options.features.unifiedDNS = {
    enable = lib.mkEnableOption "Unified DNS and Reverse Proxy (Pi-hole + Caddy)";

    email = lib.mkOption {
      type = lib.types.str;
      default = "";
      description = "Email for ACME/Let's Encrypt notifications";
    };

    proxyServices = lib.mkOption {
      type = lib.types.attrsOf (
        lib.types.oneOf [
          lib.types.port
          (lib.types.submodule {
            options = {
              port = lib.mkOption {
                type = lib.types.nullOr lib.types.port;
                default = null;
                description = "Local service port (null if handled via extraConfig)";
              };
              extraConfig = lib.mkOption {
                type = lib.types.lines;
                default = "";
                description = "Extra Caddy directives for this virtual host";
              };
            };
          })
        ]
      );
      default = { };
      description = "Services proxied by Caddy and registered in Pi-hole";
    };

    gateway = lib.mkOption {
      type = lib.types.str;
      default = "";
      description = "LAN gateway/router IP";
    };

    tailscaleIP = lib.mkOption {
      type = lib.types.str;
      default = "";
      description = "Tailscale IP of this host";
    };

    tailnetDomain = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Optional Tailscale MagicDNS domain (e.g. tailXXXX.ts.net) forwarded to 100.100.100.100";
    };

    allowedIPs = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [
        "192.168.1.0/24"
        "192.168.0.0/24"
        "100.64.0.0/10"
        "127.0.0.1"
      ];
      description = "Allowed IP addresses and CIDR ranges for private Caddy virtual hosts";
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = cfg.email != "";
        message = "features.unifiedDNS.email must be set";
      }
      {
        assertion = cfg.gateway != "";
        message = "features.unifiedDNS.gateway must be set";
      }
      {
        assertion = cfg.tailscaleIP != "";
        message = "features.unifiedDNS.tailscaleIP must be set";
      }
    ];

    sops.secrets."cloudflare/api" = {
      owner = "acme";
      group = "acme";
      mode = "0400";
    };

    services.tailscale.extraSetFlags = [ "--accept-dns=false" ];

    networking = {
      nameservers = [ "127.0.0.1" ];
      networkmanager.dns = "none";
      firewall.trustedInterfaces = [ "tailscale0" ];
    };

    services = {
      resolved.enable = lib.mkForce false;

      pihole-ftl = {
        enable = true;
        openFirewallDNS = true;
        openFirewallWebserver = true;
        queryLogDeleter = {
          enable = true;
          age = 30;
        };
        lists = adblockLists;
        settings = {
          dhcp.active = false;
          dns = {
            domain = {
              name = domain;
              local = false;
            };
            domainNeeded = true;
            bogusPriv = true;
            listeningMode = "ALL";
            expandHosts = true;
            CNAMEdeepInspect = true;
            # Keep ECH/ESNI intact so HTTPS-record-dependent sites keep working.
            blockESNI = false;
            blocking = {
              active = true;
              mode = "NULL";
              edns = "TEXT";
            };
            cache = {
              size = 25000;
              optimizer = 3600;
              upstreamBlockedTTL = 86400;
            };
            rateLimit = {
              count = 3000;
              interval = 60;
            };
            hosts = [
              "${cfg.gateway} gateway"
              "${currentIP} pi-hole"
              "${currentIP} ${domain}"
              "${cfg.tailscaleIP} ${domain}"
            ]
            ++ (mkDnsRecords currentIP)
            ++ (mkDnsRecords cfg.tailscaleIP);
            upstreams = [
              "1.1.1.1"
              "1.0.0.1"
              "8.8.8.8"
              "8.8.4.4"
            ];
          };
          database = {
            maxDBdays = 30;
            DBinterval = 60;
            useWAL = true;
          };
          misc = lib.mkIf (cfg.tailnetDomain != null) {
            dnsmasq_lines = [
              "server=/${cfg.tailnetDomain}/100.100.100.100"
            ];
          };
          ntp = {
            ipv4.active = false;
            ipv6.active = false;
            sync.active = false;
          };
          webserver = {
            api = {
              cli_pw = true;
              pwhash = "";
            };
            session.timeout = 43200;
          };
        };
      };

      pihole-web = {
        enable = true;
        hostName = "pi-hole.${domain}";
        ports = [ 8081 ];
      };

      caddy = {
        enable = true;
        openFirewall = true;
        email = cfg.email;
        virtualHosts = lib.mapAttrs' (
          name: svc:
          let
            port = portOf svc;
            svcExtra = extraConfigOf svc;
          in
          lib.nameValuePair "${name}.${domain}" {
            useACMEHost = domain;
            extraConfig = ''
              @denied not remote_ip ${lib.concatStringsSep " " cfg.allowedIPs}
              respond @denied 403
              encode zstd gzip
              ${lib.optionalString (port != null) "reverse_proxy 127.0.0.1:${toString port}"}
              ${svcExtra}
            '';
          }
        ) cfg.proxyServices;
      };
    };

    security.acme = {
      acceptTerms = true;
      defaults.email = cfg.email;
      certs.${domain} = {
        inherit domain;
        extraDomainNames = [ "*.${domain}" ];
        dnsProvider = "cloudflare";
        environmentFile = config.sops.secrets."cloudflare/api".path;
        dnsResolver = "1.1.1.1:53";
        group = "caddy";
        webroot = null;
      };
    };

    features.unifiedDNS.proxyServices.pi-hole = 8081;

    systemd.services.pihole-ftl-gravity = {
      description = "Update Pi-hole FTL Gravity Blocklists";
      after = [
        "network-online.target"
        "pihole-ftl.service"
      ];
      requires = [
        "network-online.target"
        "pihole-ftl.service"
      ];
      serviceConfig = {
        Type = "oneshot";
        User = piholeCfg.user;
        Group = piholeCfg.group;
        ExecStart = "${lib.getExe piholeCfg.piholePackage} -g";
        Nice = 15;
        IOSchedulingClass = "idle";
        NoNewPrivileges = true;
        PrivateTmp = true;
        PrivateDevices = true;
        ProtectSystem = "strict";
        ProtectHome = "read-only";
        ProtectControlGroups = true;
        ProtectKernelModules = true;
        ProtectKernelTunables = true;
        ReadWritePaths = [
          piholeCfg.configDirectory
          piholeCfg.stateDirectory
          piholeCfg.logDirectory
        ];
        RestrictAddressFamilies = "AF_UNIX AF_INET AF_INET6 AF_NETLINK";
        RestrictNamespaces = true;
        RestrictRealtime = true;
        RestrictSUIDSGID = true;
        MemoryDenyWriteExecute = true;
        LockPersonality = true;
      };
    };

    systemd.timers.pihole-ftl-gravity = {
      description = "Daily Pi-hole FTL Gravity Update";
      wantedBy = [ "timers.target" ];
      timerConfig = {
        OnCalendar = "*-*-* 04:00:00";
        RandomizedDelaySec = "30m";
        Persistent = true;
      };
    };
  };
}
```

> **Note:** Replace `config.core.domain` / `config.core.ip` with your own literal domain/IP if you don't define a `core` module.

---

## 2. Cloudflare Tunnel (`cloudflare-tunnel.nix`)

Maps selected subdomains through `cloudflared` to loopback services (or explicit ingress URLs) and rejects every unmatched host with `404`.

```nix
{
  config,
  lib,
  ...
}:
let
  cfg = config.features.cloudflareTunnel;

  serviceFor =
    svc:
    if builtins.isInt svc then
      "http://127.0.0.1:${toString svc}"
    else if svc.port != null then
      "http://127.0.0.1:${toString svc.port}"
    else
      svc.service;

  ingress = lib.mapAttrs' (
    name: svc:
    lib.nameValuePair "${name}.${cfg.domain}" {
      service = serviceFor svc;
    }
  ) cfg.proxyServices;
in
{
  options.features.cloudflareTunnel = {
    enable = lib.mkEnableOption "Cloudflare Tunnel (cloudflared) public exposure";

    tunnelID = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Cloudflare Tunnel UUID or name (`cloudflared tunnel list`)";
    };

    domain = lib.mkOption {
      type = lib.types.str;
      default = config.core.domain;
      description = "Base domain exposed through the tunnel";
    };

    credentialsFile = lib.mkOption {
      type = lib.types.str;
      default = config.sops.secrets."cloudflare/tunnel-credentials".path;
      defaultText = lib.literalExpression ''config.sops.secrets."cloudflare/tunnel-credentials".path'';
      description = "Path to the Cloudflare Tunnel credentials JSON";
    };

    proxyServices = lib.mkOption {
      type = lib.types.attrsOf (
        lib.types.oneOf [
          lib.types.port
          (lib.types.submodule {
            options = {
              port = lib.mkOption {
                type = lib.types.nullOr lib.types.port;
                default = null;
                description = "Local service port (null when using `service`)";
              };
              service = lib.mkOption {
                type = lib.types.nullOr lib.types.str;
                default = null;
                description = "Explicit cloudflared ingress service URL";
              };
            };
          })
        ]
      );
      default = { };
      description = "Services exposed through the Cloudflare Tunnel";
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = cfg.tunnelID != null && cfg.tunnelID != "";
        message = "features.cloudflareTunnel.tunnelID must be set";
      }
      {
        assertion = lib.all (svc: builtins.isInt svc || svc.port != null || svc.service != null) (
          builtins.attrValues cfg.proxyServices
        );
        message = "features.cloudflareTunnel.proxyServices entries must set either `port` or `service`";
      }
    ];

    sops.secrets."cloudflare/tunnel-credentials" = {
      owner = "root";
      group = "root";
      mode = "0400";
    };

    services.cloudflared = {
      enable = true;
      tunnels.${cfg.tunnelID} = {
        credentialsFile = cfg.credentialsFile;
        inherit ingress;
        default = "http_status:404";
      };
    };
  };
}
```

---

## 3. Vundabar + External Bridge (`vundabar.nix`)

Registers the private `vundabar.<domain>` host in Pi-hole/Caddy and exposes **only** the privilege-separated External Bridge through `vundabar-ext.<domain>` via Cloudflare Tunnel → Caddy loopback (`127.0.0.1:8098`) → `/run/vundabar-external/http.sock`.

```nix
{
  config,
  lib,
  inputs,
  ...
}:
let
  cfg = config.features.vundabar;
  vundabarPort = 9882;
  vundabarExternalPort = 8098;
in
{
  imports = [
    inputs.vundabar.nixosModules.default
  ];

  options.features.vundabar.enable = lib.mkEnableOption "Vundabar Library System";

  config = lib.mkIf cfg.enable {
    features = {
      unifiedDNS.proxyServices.vundabar = vundabarPort;
      cloudflareTunnel.proxyServices.vundabar-ext = vundabarExternalPort;
    };

    services = {
      # Loopback-only bridge listener for cloudflared; forwards the real client
      # IP from Cloudflare into vundabar-external's per-IP rate limiter and
      # disables response buffering for media streams (`flush_interval -1`).
      caddy.virtualHosts."http://:${toString vundabarExternalPort}" = {
        listenAddresses = [ "127.0.0.1" ];
        extraConfig = ''
          reverse_proxy unix//run/vundabar-external/http.sock {
            header_up X-Real-IP {http.request.header.CF-Connecting-IP}
            flush_interval -1
          }
        '';
      };

      vundabar = {
        enable = true;
        port = vundabarPort;
        extraGroups = [ "media" ];
        hwTranscode = "vaapi"; # or "nvenc" on NVIDIA hosts

        externalBridge = {
          enable = true;
          listenMode = "unix"; # keeps PrivateNetwork = true on vundabar-external
          proxyGroup = "caddy";
          allowWrites = false;
          allowSubprocesses = true;
          allowAdmin = false;
          rateLimitRpm = 120;
          mediaRateLimitRpm = 300;
          maxConcurrentStreams = 16;
          maxStreamsPerAccount = 4;
          allowLoopback = true;
        };

        libraries = [
          {
            name = "Series";
            space = "watch";
            kind = "series";
            rootPath = "/media/series";
            autoMatchMetadata = true;
          }
          {
            name = "Films";
            space = "watch";
            kind = "films";
            rootPath = "/media/films";
            autoMatchMetadata = true;
          }
          {
            name = "Novels";
            space = "read";
            kind = "novels";
            rootPath = "/media/literature/novels";
            autoMatchMetadata = true;
          }
          {
            name = "Manga";
            space = "read";
            kind = "manga";
            rootPath = "/media/literature/mangas";
            autoMatchMetadata = true;
          }
        ];
      };
    };
  };
}
```

> **Note:** Make sure the `vundabar` service user has read access to your library roots (for example via `extraGroups = [ "media" ]` matching your media directory group ownership). Media roots are strictly read-only.

---

## 4. Enabling Everything

```nix
features = {
  unifiedDNS = {
    enable = true;
    email = "you@example.com";
    gateway = "192.168.1.1";
    tailscaleIP = "100.x.y.z";
    tailnetDomain = "tailXXXX.ts.net"; # optional
  };

  cloudflareTunnel = {
    enable = true;
    tunnelID = "<your-tunnel-uuid>";
  };

  vundabar.enable = true;
};
```

> **Tip:** To also use local LibreTranslate, add `allowPrivateProviderEndpoints = true;` under `services.vundabar` and run `services.libretranslate` on loopback.

---

## 5. Verification

```sh
# 1. Split-horizon DNS resolves to LAN / Tailscale IPs
dig +short @127.0.0.1 vundabar.example.com

# 2. Private Web UI responds on LAN/Tailscale
curl -sS https://vundabar.example.com/api/v1/health

# 3. External Bridge returns only {"status":"ok"} on /health and 404 on /
curl -sS https://vundabar-ext.example.com/api/v1/health
curl -sS -o /dev/null -w "%{http_code}\n" https://vundabar-ext.example.com/

# 4. Services and socket are healthy
systemctl status pihole-ftl caddy cloudflared vundabar vundabar-internal vundabar-external
ls -la /run/vundabar-external/http.sock
```

See [External Bridge (`docs/external-bridge.md`)](external-bridge.md) for creating `allow_external` API keys and configuring remote clients.
