<div align="center">

# Vundabar

**Self-hosted, multi-user media library unifying Watch and Read.**

Films, Series, and Anime alongside Manga, Novels, Books, AO3, and Translations — with an isolated Admin Dashboard and an optional privilege-separated External API bridge.

[Quick Start](#quick-start) · [External Bridge](#external-bridge) · [Documentation](#documentation) · [Security](#security)

</div>

---

## Overview

| Surface | Stack & Role |
| :--- | :--- |
| **Server** | Linux-only Rust workspace (`Axum` · SQLite WAL · SSE · HCT palettes · `vundabar-wasm`) embedding the Web Shell in a single reproducible Nix package. |
| **Web Shell** | Zero-bundler Vanilla ES Modules + Material Design 3 with strict CSP, dynamic cover-derived palettes, adaptive layout, immersive player/readers, and IndexedDB offline cache. |
| **Admin** | Separated `/admin/*` dashboard for Libraries & Scans, Users & ACLs, Scheduled Tasks, Activity & Logs, Settings & Branding, and backups. |
| **External Bridge** | Optional 3-tier isolated API-only edge (`vundabar-external` ↔ `vundabar-internal` ↔ `vundabar-server`) for remote Bearer-key clients without exposing the Web UI or media parsers. |
| **Mobile & TV** | Native Android Jetpack Compose / Material 3 client (`mobile/`) with Leanback / Google TV D-pad support. |
| **Desktop** | *Dropped — WebUI is good enough.* |

## Quick Start

Requires `x86_64-linux`.

### Docker Compose

No host Nix installation required (multi-stage build via `Dockerfile` + `docker-compose.yml`):

```sh
cp .env.example .env
mkdir -p data cache transcode media
docker compose up -d --build
```

Open <http://127.0.0.1:8097> and finish first-run `/setup`. See [docs/docker.md](docs/docker.md) for LAN/reverse proxy, HDR/DV tone-mapping (`server-compat`), and declarative libraries.

### NixOS Module

Minimal configuration to initialize the hardened `services.vundabar` unit:

```nix
# flake.nix
{
  inputs.vundabar.url = "github:rPlakama/Vundabar";

  outputs = { nixpkgs, vundabar, ... }: {
    nixosConfigurations.myhost = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        vundabar.nixosModules.default
        ./configuration.nix
      ];
    };
  };
}
```

```nix
# configuration.nix
{
  services.vundabar = {
    enable = true;
    # port = 8097;          # binds 127.0.0.1:8097 by default (reverse proxy for TLS)
    # secureCookies = false; # set false only for plain HTTP local testing
    # libraries = [
    #   { name = "Films"; space = "watch"; kind = "films"; rootPath = "/media/films"; }
    #   { name = "Manga"; space = "read"; kind = "manga"; rootPath = "/media/manga"; }
    # ];
  };
}
```

See [docs/operator.md §3](docs/operator.md#3-nixos-module-servicesvundabar) for all options (`hwTranscode`, `libraries`, firewall, and hardening).

### Nix Dev Shell & Builds

```sh
# Developer shell (Rust, WASM, Node, media tools)
XDG_CACHE_HOME="$PWD/.nix-cache" nix develop

# Local test server against read-only fixtures (http://127.0.0.1:8097)
NIX_CONFIG='eval-cache = false' nix run .#localLibTest

# Reproducible packages
nix build .#server              # core server (embeds web/ + WASM)
nix build .#vundabar-internal   # bridge policy airlock
nix build .#vundabar-external   # bridge HTTP edge
nix build .#mobile-release      # unsigned R8 Android APK (sign via publish-mobile-release)
nix build .#wasm-assets         # client WASM bundle
```

Declarative libraries are upserted at boot and **never auto-scanned** — finish `/setup`, then trigger a scan from **Admin → Libraries & Scans**. Media library roots are strictly read-only.

## External Bridge

To let remote apps or integrations reach Vundabar without exposing port `9882` (the Web Shell, cookie sessions, AO3, metadata providers, or C/C++ parsers like `ffmpeg`, `mupdf`, `djvulibre`, and `unrar`), enable the **3-tier External Bridge**:

```text
Internet / Cloudflare Tunnel / Caddy / Nginx
  └─> /run/vundabar-external/http.sock
        └─> vundabar-external   (pure Rust · PrivateNetwork · API-only, no Web UI)
              └─> /run/vundabar-bridge/ext.sock   (SO_PEERCRED)
                    └─> vundabar-internal   (pure Rust · AF_UNIX only · policy airlock)
                          └─> /run/vundabar-server/internal.sock   (SO_PEERCRED)
                                └─> vundabar-server   (core DB & cache)
```

- **API-only:** returns `404` for `/`, HTML, JS, CSS, and cookie login. Keep the Web UI and Admin dashboard on LAN/Tailscale (or behind Cloudflare Access).
- **Scoped Bearer keys only:** clients must send an API key minted with `"allow_external": true`. Existing keys stay LAN-only by default.
- **Least privilege by default:** `allowWrites`, `allowSubprocesses`, and `allowAdmin` all default to `false` (read-only, cached/direct-play only, zero `/admin/*` access).

```nix
services.vundabar.externalBridge = {
  enable = true;
  listenMode = "unix";      # keeps PrivateNetwork = true on the edge
  proxyGroup = "caddy";     # or "nginx" / "cloudflared"
  allowWrites = false;
  allowSubprocesses = false;
  allowAdmin = false;
};
```

> **Full guide:** [External Bridge Architecture, API Keys, Caddy/Nginx & Cloudflare Tunnel → `docs/external-bridge.md`](docs/external-bridge.md)
> · [Operator Reference §18 → `docs/operator.md`](docs/operator.md#18-isolated-external-bridge-servicesvundabarexternalbridge)

## Monorepo Layout

```text
.
├── server/          # Rust workspace (types, theme, wasm, probe, metadata, ao3, bridge, server)
│   ├── crates/      # Core + vundabar-bridge-proto, vundabar-internal, vundabar-external
│   └── nix/         # NixOS module, package definitions, hardening checks
├── web/             # Zero-bundler Material Design 3 Web Shell (embedded by server)
├── mobile/          # Android Compose / Material 3 client (+ Google TV / Waydroid)
├── tests/           # Integration, security, and web unit tests + fixtures
├── scripts/         # Quality gates, WASM build, visual audit, fixtures
├── release/         # Signed Android release APK + SHA-256 + release notes
└── docs/            # Guides, architecture specs, and API reference
```

## Documentation

| Topic | Document |
| :--- | :--- |
| **Docker Compose** | [docs/docker.md](docs/docker.md) |
| **External Bridge** | [docs/external-bridge.md](docs/external-bridge.md) |
| **Cloudflare Tunnel + Pi-hole (NixOS)** | [docs/nixos-cloudflare-pihole.md](docs/nixos-cloudflare-pihole.md) |
| **Operator & Deployment** | [docs/operator.md](docs/operator.md) |
| **API Reference (`/api/v1/*`)** | [docs/api.md](docs/api.md) |
| **Web Shell & Player** | [docs/web-shell.md](docs/web-shell.md) · [docs/web-player.md](docs/web-player.md) |
| **Clients & Subprojects** | [server/README.md](server/README.md) · [web/README.md](web/README.md) · [mobile/README.md](mobile/README.md) |
| **Android on Linux (Waydroid)** | [docs/waydroid.md](docs/waydroid.md) |
| **Release Artifacts** | [release/README.md](release/README.md) |
| **Engineering Contract** | [AGENTS.md](AGENTS.md) · [TASKS.md](TASKS.md) |
| **Design & Benchmarks** | [docs/design-review.md](docs/design-review.md) · [docs/benchmarks.md](docs/benchmarks.md) |

## Security

- **Authentication:** First-run `/setup` (locked once an account exists), Argon2id passwords, `HttpOnly` `SameSite=Lax` cookie sessions with `X-CSRF-Token` enforcement on cookie mutations, and hashed scoped Bearer API keys (`read:watch`, `read:read`, `write:progress`, `admin`).
- **Isolation:** Per-library ACLs (`account_library_access`), read-only media roots enforced at both code and systemd (`ReadOnlyPaths` + `BindReadOnlyPaths`) layers, strict CSP, and SSRF-safe egress with exact authority allowlisting for operator-configured local providers.
- **Secrets:** Zeroizing `SecretString` redaction (`[redacted]`), AES-256-GCM encryption at rest for AO3 cookies and translation API keys, and mode-`0600` runtime config generation.
- **External Kill-Switch:** `DELETE /api/v1/admin/api-keys/external` revokes every external key while preserving LAN keys.

## Quality Gates

```sh
nix flake check                                   # Flake evaluation & module hardening checks
nix develop -c bash scripts/check-all.sh          # Full gate (wasm, fmt, clippy, js, test, modularity, visual)
nix develop -c bash scripts/check-all.sh --no-visual
```

## License

Vundabar is licensed under the [GNU General Public License v3.0](LICENSE).
