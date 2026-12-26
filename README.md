# Vundabar

Vundabar is a self-hosted, multi-user media library unifying **Watch** (Films, Series, Anime — inheriting `iviKwe`) and **Read** (Manga, Novels, Books, AO3 & Translations — inheriting `Luthesca`), structured around **Jellyfin**-style domain/admin separation and **Musika**-style headless-core / local-first resilience.

- **Server:** Linux-only Rust workspace (Axum + SQLite WAL + SSE + `vundabar-theme` HCT engine + `vundabar-wasm` client core + `vundabar-probe`/`vundabar-metadata`/`vundabar-ao3`), embedding the Web Shell and WASM bundle in one self-contained binary.
- **Web Shell:** zero-bundler Vanilla ES Modules + Material Design 3 (semantic tokens, cover-derived HCT palettes scoped to detail/reader/player boundaries, adaptive Drawer/Rail/Bottom-Bar chrome, Watch/Read space switcher, route-backed immersive player & readers, IndexedDB offline ledger, silent health-probe reconnect). Strict CSP; no inline scripts/styles.
- **Admin:** isolated `/admin/*` sub-shell (Overview, Libraries & Scans, Users & ACLs, Scheduled Tasks, Activity & Logs, Settings & Branding) with RBAC/ACL matrix, scoped API keys, backups and a live SSE scan/job HUD.
- **Mobile:** native Android Jetpack Compose / Material 3 client (1:1 parity target) under `mobile/`, with Google TV / Leanback support (D-pad focus, TV layout, banner) and a Waydroid runner workflow for testing the APK on Linux.

## Monorepo Layout

```text
.
├── server/          # Linux-only Rust workspace (Axum + SQLite WAL + WASM/theme crates)
│   ├── crates/      # vundabar-types/theme/wasm/probe/metadata/ao3/server
│   ├── migrations_library/   # accounts, ACLs, libraries, Watch & Read domain, tasks, activity
│   ├── migrations_media/     # artwork, palettes, archive entries, chapter/EPUB/page/subtitle/trickplay caches
│   └── nix/         # NixOS module, source allowlist, checks
├── web/             # Zero-bundler Vanilla ES Modules + Material Design 3 Web Shell (embedded by server)
├── mobile/          # Native Android Jetpack Compose / Material 3 client (1:1 parity target)
├── nix/waydroid/    # Waydroid runners + NixOS module (Mobile & Google TV test workflow)
├── tests/           # Fixtures (watch-library, read-library, security), visual audit config, web unit tests
├── scripts/         # Quality gates, WASM build, fixture generator, benchmark, visual audit
└── docs/            # Architecture, operator guide, API reference, benchmarks
```

## Documentation

- [Web Shell Design & Architecture](docs/web-shell.md)
- [Web Player Engineering Notes](docs/web-player.md)
- [Operator Guide](docs/operator.md)
- [API Reference (`/api/v1/*`)](docs/api.md)
- [Benchmarks & Performance Budgets](docs/benchmarks.md)
- [Design Review — Web & Mobile M3 sizing audit](docs/design-review.md)
- [Metadata System Review vs Luthesca](docs/metadata-review.md) · [Literature Directory Metadata Report](docs/literature-metadata-report.md)
- [Waydroid: Android Client on Linux (Mobile & Google TV)](docs/waydroid.md)
- [Server Workspace](server/README.md) · [Web Client](web/README.md) · [Mobile Client](mobile/README.md)
- [Engineering Contract (AGENTS.md)](AGENTS.md) · [Task Plan (TASKS.md)](TASKS.md)
- Internal agent contracts: [server](docs/impl-contract.md) · [web](docs/web-contract.md)

## Quick Start (Nix)

Requires `x86_64-linux` with Nix flakes. The pinned `nixpkgs` provides Rust 1.98.1 (edition 2024 + `wasm32-unknown-unknown`), `wasm-bindgen-cli` 0.2.127, `binaryen`, headless Chromium, Node.js, `ffmpeg`, `fd`, `mutool`, `ddjvu`, `unrar`, `sqlite` and `openssl`.

```sh
# Developer shell (Rust + WASM + browser audit toolchain)
XDG_CACHE_HOME="$PWD/.nix-cache" nix develop

# Local test server against the read-only moontier library + committed Read fixtures
# (writes 0600 /tmp/vundabar-local/env.yaml, serves http://127.0.0.1:8097)
NIX_CONFIG='eval-cache = false' nix run .#localLibTest

# Reproducible packages
nix build .#server          # single binary embedding web/ + WASM
nix build .#wasm-assets     # wasm-bindgen package + manifest
nix build .#mobile          # Android APK (P3; see mobile/README.md)

# Android & Google TV KVM emulators (zero host setup; runs latest releases/ APK or --apk PATH)
nix run .#android -- --dry-run            # API 36 phone emulator + latest releases/vundabar-$version.apk
nix run .#google-tv -- --dry-run          # API 36 Android TV emulator + latest releases/vundabar-google-tv-$version.apk
nix run .#waydroid -- --help              # optional Waydroid session helper (NixOS module: nixosModules.waydroid)
```

Local test notes: declarative libraries are upserted at boot but **not auto-scanned** — complete `/setup`, then use **Admin → Libraries & Scans → Scan** (or `POST /api/v1/admin/libraries/{id}/scan`). Point local runs at the committed fixtures with `VUNDABAR_LOCAL_WATCH_PATH="$PWD/tests/fixtures/watch-library"`. Library roots are strictly read-only; caches live under `data/`, `cache/` and `transcode/`. For the Waydroid client, bind the server to `0.0.0.0:8097` (`VUNDABAR_LOCAL_BIND=0.0.0.0:8097`, `secure_cookies: false` over HTTP) and point the app at the host bridge (commonly `http://192.168.240.1:8097`) — see [docs/waydroid.md](docs/waydroid.md).

## Quality Gates

```sh
# Everything: fmt, clippy, JS syntax + node tests, cargo test, modularity, WASM size, visual/WCAG audit
nix develop -c bash scripts/check-all.sh

# Fast gates (skip headless Chromium audit)
nix develop -c bash scripts/check-all.sh --no-visual

# Individual gates
scripts/check-modularity.sh        # < 800 LOC/file, zero unwrap/expect/panic, no secret leaks
scripts/build-wasm.sh              # cargo -> wasm-bindgen -> wasm-opt -Oz -> manifest
scripts/check-wasm-size.sh         # gzipped WASM < 350 KiB (measured ~87.7 KiB)
cargo test --manifest-path server/Cargo.toml --workspace
node scripts/visual-audit.mjs      # headless Chromium matrix (6 viewports, dark/light, WCAG AA)
bash scripts/bench.sh              # startup trace, moontier read-only scan, WASM size, DB sizes
```

The audit matrix covers 320×568 (WCAG reflow), 360×800 (Compact), 640×360 (Compact height), 768×1024 (Medium), 1280×800 and 1600×900 (Expanded) across Auth, Watch, Read (manga fixed-page + novel reflowable + AO3 + translations), Player, Readers, Settings and Admin routes, checking console/CSP errors, horizontal overflow, landmarks, contrast, 200% text zoom, `:focus-visible`, `<dialog>` focus trap/restore, `/` search shortcut, `prefers-reduced-motion`, and offline → online recovery. Screenshots and `summary.json` land in `.nix-state/visual-audit/` (final post-W8 run: 284 matrix route runs across 39 routes, 166 interaction runs, **10,190/10,190 checks passed**, 296 PNG screenshots; gate logs in `.nix-state/gate-logs/` — the −62 vs the V1 count are removed duplicate Watch CTAs/inline links after the design review, not skipped checks; see [docs/design-review.md](docs/design-review.md) §6.1).

Manual desktop verification (niri/Wayland Chromium on the Nix-built server, screenshots in `.nix-state/niri-evidence/`): login, Watch Home, direct-MP4 player, Read Home, reflowable novel/PDF reader and Admin overview are archived alongside the automated audit. `scripts/bench.sh` records startup/scan/WASM/DB/read-only-guard measurements in `.nix-state/benchmarks/` and `docs/benchmarks.md` — note the `moontier` sshfs scan measured **353.3 s** over the 120 s target on this workstation (all 2,032 files indexed, 0 errors, 0 writes); see [docs/benchmarks.md](docs/benchmarks.md) for the honest caveat.

## Security Model (summary)

- **Auth:** first-run `/api/v1/auth/setup` (locked once any account exists), Argon2id passwords, HTTP-only `SameSite=Lax` cookie sessions, CSRF double-submit + header enforcement on every cookie mutation, scoped Bearer API keys (`vnd_...`, hashed at rest, scopes `read:watch`, `read:read`, `write:progress`, `admin`), admin role + `admin` scope for `/api/v1/admin/*`.
- **ACL:** members only see libraries granted via `account_library_access`; every catalog/search/stream/page/artwork/subtitle/reader/progress route resolves through the shared access helpers.
- **Egress:** all untrusted external fetches go through the SSRF-safe client (manual redirects re-validated per hop, public-IP policy + DNS pinning, streaming byte caps, magic-byte MIME sniffing); operator-configured loopback endpoints (local LLM/translation/AO3 mocks) require an explicit `security.allow_private_provider_endpoints` allowlist of exact `host:port` authorities.
- **Content:** server-side HTML sanitization and an XML-preserving SVG sanitizer (camelCase attributes retained; scripts/event handlers/external hrefs stripped; `image/svg+xml; charset=utf-8` normalized before dispatch).
- **Secrets:** `SecretString` redacts to `[redacted]` and zeroizes on drop; AO3 cookies and translation API keys are encrypted (AES-256-GCM) with key material in `data_dir` mode `0600`; logs/errors/activity never include passwords, cookies, CSRF tokens or API keys.

See [docs/operator.md](docs/operator.md) and [docs/api.md](docs/api.md) for deployment, configuration, backup/restore and the complete endpoint contract.
