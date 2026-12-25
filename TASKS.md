# Vundabar — Master Architecture & Implementation Task List

> **Audience:** Autonomous engineering agents and contributors executing sequential and parallel implementation waves across the Vundabar monorepo (`/server`, `/web`, `/mobile`, `flake.nix`, `scripts/`, `docs/`).
>
> **Authoritative Design Specs:**
> - Web Shell & M3 Architecture: [`docs/web-shell.md`](docs/web-shell.md)
> - Monorepo Overview: [`README.md`](README.md), [`server/README.md`](server/README.md), [`web/README.md`](web/README.md), [`mobile/README.md`](mobile/README.md)

---

## Non-Negotiable Engineering Contract

Every task in this document MUST adhere to the following invariants:

1. **Clean-Room Implementation:** Local reference repositories (`Luthesca/`, `ivikwe/`, `Musika/`, `jellyfin/`) are **behavioural specifications and edge-case references only**. Never copy source code from them.
2. **Strict Internal `/inherit` Hygiene:** Search Vundabar's own codebase before writing. Define shared primitives once (wire DTOs, SQLite/WAL helpers, security header helpers, SSRF-safe HTTP client, MIME sniffer, M3 CSS tokens, adaptive shell chrome, edge-pull engine, media card primitives) and call/generalize them across Watch, Read, Admin, and Mobile with zero duplication.
3. **Linux-Only & Nix-First:** Server runtime, CI, and packaging target `x86_64-linux` exclusively (compile-error guard on non-Linux in `vundabar-server`). All dev tools, builds, and audits must run reproducibly via `flake.nix`.
4. **Performance Budgets & Safety:**
   - Never block the Tokio async runtime or Android Main Thread with synchronous disk I/O, heavy parsing, or CPU work (`spawn_blocking` / dedicated pools / `io_uring` where applicable).
   - Zero N+1 SQLite queries; use batched queries, keyset pagination, and prepared/indexed lookups across unified `library.db` + `media.db` (SQLite WAL with 20s `fsync_batcher` and clean `SIGTERM` `TRUNCATE`).
   - Compiled `vundabar-wasm` gzipped bundle strictly **`< 350 KiB`**.
   - Web fixed-page reader `OffscreenCanvas` LRU bitmap ring strictly **`< 150 MiB`**.
   - Media library roots are **strictly read-only** — scanners, probes, artwork/subtitle extractors, and transcode caches must never write, rename, or delete files inside configured library paths.
5. **Code Hygiene & Modularity:**
   - Every source file strictly **`< 800 LOC`** (`scripts/check-modularity.sh`).
   - Workspace Clippy lints: `unwrap_used = "deny"`, `todo = "deny"`, `unimplemented = "deny"`, `dbg_macro = "deny"`, `unused_result_ok = "deny"`, `allow_attributes_without_reason = "deny"`, `undocumented_unsafe_blocks = "deny"`, `multiple_unsafe_ops_per_block = "deny"`. Prefer `#[expect(..., reason = "...")]`.
   - Zero secret leaks in logs, errors, or diagnostics (passwords, cookies, CSRF tokens, API keys, encrypted AO3 sessions).
6. **Material Design 3 & WCAG 2.2 AA:**
   - Semantic M3 color roles (`--md-sys-color-*`), cover-derived dynamic M3 HCT palettes (`vundabar-theme`) scoped to item/detail/reader boundaries, tonal surface hierarchy over decorative shadows, zero glassmorphism/blur/glow on standard surfaces.
   - Semantic HTML first (`<button>`, `<a>`, `<dialog>`, `<nav>`, `<main>`), visible `:focus-visible`, `<dialog>` focus trap/restore, global `/` search shortcut (never hijacking editable inputs; no complex vi-motions or Alt-Menu), 200% text zoom, 320px reflow, and `prefers-reduced-motion`.

---

## Execution Map & Parallel Agent Tracks

```mermaid
flowchart TD
    W0["Wave 0: Nix Tooling, AGENTS.md, Unified 2-DB Schema, Auth/RBAC & SSE Bus"]
    W1["Wave 1: Shared Core (vundabar-theme HCT, Hybrid Search, M3 Web Shell Foundation)"]
    W2["Wave 2: Watch Space (Scanner, Probe, NFO/Artwork, PlaybackEngine/HLS, Trickplay, Watch UI)"]
    W3["Wave 3: Read Space (Formats, Fixed-Page & Multi-Column Readers, Stretchy Edge-Pull, AO3 & Translation)"]
    W4["Wave 4: Separated Jellyfin-Style Admin Dashboard, Operations & NixOS Deployment"]
    W5["Wave 5: Musika Offline Ledger, Security/A11y/Perf Hardening & Visual Audit"]
    W6["Wave 6: Native Android Mobile Client (/mobile) — 1:1 Web Parity"]
    W7["Wave 7: Future-Proofing Backlog (Listen/Audio Space Hook, SyncPlay/Casting)"]

    W0 --> W1
    W1 --> W2
    W1 --> W3
    W2 --> W4
    W3 --> W4
    W4 --> W5
    W5 --> W6
    W5 -. "Extension hook only" .-> W7
```

| Track Tag | Workspace Scope | Can Run In Parallel With |
| :--- | :--- | :--- |
| `[SERVER]` | `server/crates/*`, `server/migrations_*`, `server/nix/*` | `[WEB]`, `[MOBILE]` (once DTOs in `vundabar-types` are locked) |
| `[WEB]` | `web/*` | `[SERVER]`, `[MOBILE]` |
| `[MOBILE]` | `mobile/app/*`, `mobile/rust-core/*` | `[SERVER]`, `[WEB]` (starts in Wave 6 after V1 parity) |
| `[CROSS]` | `flake.nix`, `AGENTS.md`, `scripts/*`, `docs/*` | Coordinates wave gates & shared contracts |

---

## Wave 0: Foundation, Nix Tooling, Unified 2-DB Schema & Auth (P0)

> **Goal:** Establish reproducible Nix builds, quality gate scripts, unified `library.db` + `media.db` storage, security primitives, RBAC/ACL auth, and live SSE infrastructure so Waves 1–4 can fan out cleanly in parallel.

### Track `[CROSS]` — Nix, Contract & Quality Gates

- [x] **W0-C1 `[CROSS]` Author Root `AGENTS.md` Engineering Contract**
  - **Create:** `AGENTS.md`
  - **Scope:** Codify Linux-only, Nix-first, clean-room spec rule, strict internal `/inherit`, `< 800 LOC`, `< 350 KiB` WASM, `< 150 MiB` reader ring, read-only reference library rule (`/home/rplakama/Projects/moontier`), strict CSP, and standard verification commands.
  - **Acceptance:** Every invariant in this plan is captured concisely with exact `nix develop` / `scripts/check-all.sh` invocations.

- [x] **W0-C2 `[CROSS]` Initialize Nix Flake (`flake.nix`) & Source Allowlist (`server/nix/source.nix`)**
  - **Create:** `flake.nix`, `server/nix/source.nix`
  - **Scope:**
    - Pin `nixpkgs` with `rustc 1.98+` (edition 2024 + `wasm32-unknown-unknown` std), `wasm-bindgen-cli`, `binaryen`, `lld`, `pkg-config`, `openssl`, `sqlite`, `ffmpeg-headless`, `fd`, `nodejs` (for syntax & visual audit), and headless Chromium.
    - Expose `devShells.default`, `packages.wasm-assets`, `packages.server` (embedding `/web` via `VUNDABAR_WEB_DIR` and WASM via `VUNDABAR_WASM_PKG_DIR`), and `apps.localLibTest` (writes `0600` temp `env.yaml` under `/tmp/vundabar-local`, serves on `127.0.0.1:8097` against read-only test roots).
    - Exclude `.cargo/` in `server/nix/source.nix` so packaged binaries stay portable while local builds may use native CPU flags.
  - **Acceptance:** `nix flake check` and `nix develop -c cargo check --manifest-path server/Cargo.toml --workspace` succeed cleanly.

- [x] **W0-C3 `[CROSS]` Implement Automated Quality Gate Scripts (`scripts/`)**
  - **Create:** `scripts/build-wasm.sh`, `scripts/check-wasm-size.sh`, `scripts/check-modularity.sh`, `scripts/check-all.sh`
  - **Scope:**
    - `build-wasm.sh`: Builds `vundabar-wasm` for `wasm32-unknown-unknown`, runs `wasm-bindgen --target web` + `wasm-opt -Oz`.
    - `check-wasm-size.sh`: Asserts gzipped `.wasm` is strictly `< 350 KiB`.
    - `check-modularity.sh`: Fails if any tracked `.rs`, `.js`, `.css`, or `.kt` file exceeds `800 LOC`.
    - `check-all.sh`: Orchestrates `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`, `node --check` on all `/web/js/**/*.js`, `check-modularity.sh`, `build-wasm.sh`, `check-wasm-size.sh`, and optional `--no-visual` skip for `visual-audit.mjs`.
  - **Acceptance:** `nix develop -c bash scripts/check-all.sh --no-visual` exits `0` on the clean scaffold.

### Track `[SERVER]` — Core Infrastructure, Unified DB & Security Primitives

- [x] **W0-S1 `[SERVER]` Lock Core Wire DTOs in `vundabar-types`**
  - **Files:** `server/crates/vundabar-types/src/lib.rs`, `auth.rs`, `library.rs`, `events.rs`, `error.rs`
  - **Scope:** Define `serde` DTOs for `MediaSpace` (`watch`, `read`), `LibraryKind` (`films`, `series`, `anime`, `manga`, `novels`, `books`), `AccountRole` (`admin`, `member`), `ApiKeyScope`, `ScanState`, `SseEvent` (`Hello`, `ScanProgress`, `JobProgress`, `LibraryUpdated`, `Heartbeat`), and typed API error envelopes.
  - **`/inherit` Rule:** Single source of truth for both `vundabar-server` and `vundabar-wasm` (must compile on `wasm32-unknown-unknown` with zero Linux deps).
  - **Acceptance:** `cargo check -p vundabar-types --target wasm32-unknown-unknown` and unit round-trip serde tests pass.

- [x] **W0-S2 `[SERVER]` Unified 2-DB SQLite WAL Layer & `fsync_batcher`**
  - **Create:** `server/migrations_library/0001_init.sql`, `server/migrations_media/0001_init.sql`, `server/crates/vundabar-server/src/db/mod.rs`, `fsync_batcher.rs`
  - **Scope:**
    - `library.db`: `accounts`, `sessions`, `api_keys` (with scopes), `libraries` (`id`, `name`, `space`, `kind`, `root_path`, `options_json`, `declarative`), `account_library_access`, `collections`, `collection_items`, `likes`, `scheduled_tasks`, `task_runs`, `activity_log`, `server_settings`, plus Watch & Read domain table foundations.
    - `media.db`: `artwork_cache` (posters, backdrops, covers, thumbnails), `palette_cache` (HCT seeds/schemes), `archive_entries`, `chapter_cache` (zstd-compressed), `trickplay_cache`, `subtitle_cache`.
    - Configure WAL mode, foreign keys, busy timeout, `bump_write_epoch()` tracking, 20s batched `fsync_batcher`, and graceful `SIGTERM`/`SIGINT` WAL `TRUNCATE`.
  - **Acceptance:** Integration test applies both migrations to temp SQLite DBs, verifies WAL mode, foreign keys, and clean shutdown checkpoint.

- [x] **W0-S3 `[SERVER]` Configuration Loader, Declarative Libraries & Startup Tracing**
  - **Create:** `server/crates/vundabar-server/src/config.rs`, `startup_trace.rs`
  - **Scope:** Parse YAML/env config (`bind_addr`, `data_dir`, `cache_dir`, `transcode_dir`, `declarative_libraries`, `search_index_budget_mib`, `hw_transcode`), enforce `0600` secret file permissions where applicable, upsert declarative libraries on boot without auto-scanning, and emit `VUNDABAR_STARTUP_TRACE=1` phase timings to stderr (zero cost when unset; Musika behavioural pattern).
  - **Acceptance:** Unit tests cover config precedence, invalid path rejection, and zero-cost trace gating.

- [x] **W0-S4 `[SERVER]` Unified Security Headers, SSRF-Safe HTTP Client & MIME Sniffer**
  - **Create:** `server/crates/vundabar-server/src/http/headers.rs`, `server/crates/vundabar-metadata/src/http_safe.rs`
  - **Scope:**
    - Single shared response header helper setting `Content-Security-Policy` (`default-src 'self'; frame-ancestors 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'; img-src 'self' data:; media-src 'self' blob:; connect-src 'self'; object-src 'none'`), `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: same-origin`.
    - Shared SSRF-safe HTTP client with `Policy::none()` manual redirect loop (re-validating DNS/IP on every hop against private/loopback/link-local/metadata ranges), IP pinning, streaming `response.chunk()` byte cap (`MAX_IMAGE_BYTES`) before buffering, and magic-byte `sniff_image_mime()`.
  - **`/inherit` Rule:** Used by `vundabar-metadata`, `vundabar-ao3`, and all media/asset handlers — never create ad-hoc `reqwest::Client` instances for external fetches.
  - **Acceptance:** Unit tests prove redirect to `127.0.0.1` fails closed and oversized chunked streams without `Content-Length` abort immediately.

- [x] **W0-S5 `[SERVER]` Auth, RBAC, Cookie Sessions, CSRF & Enforced Scoped API Keys**
  - **Create:** `server/crates/vundabar-server/src/auth/mod.rs`, `password.rs`, `session.rs`, `csrf.rs`, `api_keys.rs`, `acl.rs`
  - **Scope:**
    - First-run `/api/v1/auth/setup` (creates initial admin, locked once an account exists).
    - Argon2id password hashing, HTTP-only `SameSite=Lax` cookie sessions, double-submit/header CSRF guard on all cookie-authenticated mutations.
    - Bearer API keys (`Authorization: Bearer vnd_...`) with hashed storage and **enforced scope checks** (`read:watch`, `read:read`, `write:progress`, `admin`) on every protected route.
    - Shared `require_library_access(account, library_id)` / `accessible_library_ids(account, space)` ACL helper enforced on every catalog, search, home, stream, and reader route.
  - **Acceptance:** Integration tests verify non-admin cannot access ungranted libraries or `/api/v1/admin/*`, CSRF rejects missing/mismatched tokens, and read-only API keys cannot mutate state.

- [x] **W0-S6 `[SERVER]` Live SSE Event Bus (`/api/v1/events`) & Embedded Asset Server**
  - **Create:** `server/crates/vundabar-server/src/events.rs`, `assets.rs`, `build.rs`
  - **Scope:**
    - Broadcast channel streaming `Hello` (server version, git rev, capabilities), `ScanProgress`, `JobProgress`, `LibraryUpdated`, and periodic heartbeats.
    - `build.rs` embeds `/web` and `vundabar-wasm` artifacts into the binary; `assets.rs` serves static files with immutable/ETag caching, strict CSP headers (via `W0-S4`), and SPA fallback to `index.html` for non-`/api/*` routes.
  - **Acceptance:** `GET /api/v1/events` emits `Hello` immediately on connect; `GET /watch/home` returns `index.html` with full security headers.

---

## Wave 1: Shared Core & Material Design 3 Web Shell Foundation (P1)

> **Goal:** Build the shared theme engine, space-scoped hybrid search, WASM client core, and the complete zero-bundler M3 Adaptive Web Shell (`/web`) with Space Switcher (`Watch` / `Read`), Auth views, and routing so Waves 2 & 3 can plug directly into it.

### Track `[SERVER]` — Shared Theme, WASM & Hybrid Search

- [x] **W1-S1 `[SERVER]` Implement `vundabar-theme` (Material 3 HCT Dynamic Palette Engine)**
  - **Files:** `server/crates/vundabar-theme/src/lib.rs`, `extract.rs`, `scheme.rs`
  - **Scope:** Pure-Rust, WASM-safe cover/poster dominant-color extraction (quantizer + scorer) and Material 3 HCT tonal scheme generator producing Dark & Light semantic role maps (`primary`, `onPrimary`, `primaryContainer`, `surfaceContainer*`, `outline`, etc.) with verified contrast ratios (`>= 4.5:1` text, `>= 3:1` UI).
  - **Acceptance:** Unit tests verify contrast ratios across light/dark schemes and compilation for both Linux and `wasm32-unknown-unknown`.

- [x] **W1-S2 `[SERVER]` Implement `vundabar-wasm` Core (Virtual Grid, Theme & Reader Geometry)**
  - **Files:** `server/crates/vundabar-wasm/src/lib.rs`, `grid.rs`, `theme.rs`, `reader_geom.rs`
  - **Scope:** Expose `wasm-bindgen` bindings for virtualized grid window math (2–6 responsive columns), `vundabar-theme` HCT token map generation, and reflowable/fixed-page reader layout geometry helpers.
  - **Acceptance:** `scripts/build-wasm.sh && scripts/check-wasm-size.sh` passes well under the `< 350 KiB` gzipped ceiling.

- [x] **W1-S3 `[SERVER]` Implement Space-Scoped Hybrid Search (`nucleo` Fuzzy + SQLite FTS5)**
  - **Create:** `server/crates/vundabar-server/src/search/mod.rs`, `nucleo_index.rs`, `fts.rs`, `query.rs`
  - **Scope:**
    - In-memory `nucleo` fuzzy catalog held to a configurable memory budget (`VUNDABAR_SEARCH_INDEX_BUDGET_MIB`, default `64 MiB`; gracefully falls back to FTS5 if exceeded; Musika behavioural spec).
    - SQLite FTS5 fallback & tag query parser supporting `@tag` (AND include), `!@tag` (exclude), and quoted multi-word tags.
    - Strictly scoped by `space` (`watch` | `read`) and `accessible_library_ids(account, space)` (`W0-S5`).
    - Endpoint: `GET /api/v1/search?space=watch|read&q=...&limit=...`.
  - **Acceptance:** Unit & integration tests verify Watch queries never return Read items, ACLs hide ungranted libraries, and `@tag` / `!@tag` filtering works accurately.

### Track `[WEB]` — Zero-Bundler M3 Adaptive Shell Foundation

- [x] **W1-W1 `[WEB]` Create SPA Entry (`web/index.html`) & Inline SVG Icon Sprite**
  - **Create:** `web/index.html`, `web/favicon.svg`
  - **Scope:** Single render-blocking `<link>` per CSS layer (no `@import` waterfall), strict CSP `<meta>` matching `W0-S4`, skip-to-content link, single inline `<svg>` `<symbol>` sprite covering Watch, Read, Admin, Player, Reader, and Shell icons, and semantic landmarks (`<header>`, `<nav>`, `<main>`, `<dialog>`).
  - **Acceptance:** Zero console errors, zero external network fetches, valid HTML5 landmarks.

- [x] **W1-W2 `[WEB]` Author Material Design 3 Web Design Tokens & Base Stylesheets**
  - **Create:** `web/css/tokens.css`, `web/css/layout.css`, `web/css/components.css`, `web/css/shell.css`, `web/css/views_shared.css`
  - **Scope:**
    - Full Dark & Light semantic M3 token sets (`data-theme="dark|light"`, `data-appearance`), typography scale, shape scale, spacing, and motion tokens with `@media (prefers-reduced-motion: reduce)`.
    - Adaptive shell layout rules: Compact (`< 600px`: Bottom Nav Bar + Modal Drawer; compact-height `< 480px` hides bottom bar), Medium (`600px–1023px`: Navigation Rail), Expanded (`>= 1024px`: Persistent Navigation Drawer + constrained prose/form max-widths).
    - Visual restraint: solid tonal surfaces, zero `backdrop-filter`/glassmorphism/glow, no nested cards, distinct `:focus-visible` outlines with `scroll-padding`, comfortable touch targets (`>= 44px` primary, `>= 24px` WCAG min).
  - **Acceptance:** Verified in headless Chromium at `320×568`, `360×800`, `640×360`, `768×1024`, `1280×800`, `1600×900` with zero horizontal overflow.

- [x] **W1-W3 `[WEB]` Core API Client, SSE Bus & WASM Loader**
  - **Create:** `web/js/core/api.js`, `web/js/core/wasm.js`, `web/js/core/theme.js`
  - **Scope:**
    - `api.js`: Fetch wrapper with CSRF header injection, typed error normalization, `sendBeacon` helper, SSE `/api/v1/events` subscriber with exponential reconnect, and server version/hello state.
    - `wasm.js`: Lazy/singleton `vundabar-wasm` initializer.
    - `theme.js`: Dark/Light/Auto persistence (`localStorage`) + scoped cover-derived HCT CSS custom property application via adopted `CSSStyleSheet` (strict CSP compliant, zero inline styles) with clean reset on route leave.
  - **Acceptance:** `node --check` passes; unit tests verify CSRF injection and clean theme scope reset.

- [x] **W1-W4 `[WEB]` History Router, Space Registry & Adaptive Shell Controller**
  - **Create:** `web/js/app.js`, `web/js/core/router.js`, `web/js/core/space_registry.js`, `web/js/core/shell.js`, `web/js/core/components.js`, `web/js/core/scan_hud.js`
  - **Scope:**
    - `space_registry.js`: Pluggable space registry pre-registering `watch` (`/watch/home`) and `read` (`/read/home`), with clean extension point for future `listen`.
    - `router.js`: History API routing, per-view disposer cleanup, `data-immersive="true"` toggle that hides shell chrome while preserving underlying shell DOM & scroll position for `/watch/play/:id` and `/read/open/:id`.
    - `shell.js`: Renders consistent destinations across Drawer/Rail/Bottom Bar, Space Switcher segmented control, contextual Primary Tabs host, `/` global search shortcut (ignoring editable elements), Account menu, and live `scan_hud.js` bound to SSE.
    - `components.js`: Reusable M3 primitives (anchored menus, `<dialog>` with focus trap & invoker focus restore, snackbars, buttons, empty/error/retry states, loading skeletons).
  - **`/inherit` Rule:** All Watch, Read, and Admin views must import modals, menus, cards, tabs, and empty/error states from `core/components.js`.
  - **Acceptance:** Pure keyboard navigation works across Space Switcher, Drawer/Rail/Bar, `/` search focus, and `<dialog>` focus restore.

- [x] **W1-W5 `[WEB]` Auth & Shared User Settings Views (`/setup`, `/login`, `/settings`, `/settings/api-keys`, `/account`)**
  - **Create:** `web/js/core/views_auth.js`, `web/js/core/views_settings.js`
  - **Scope:** First-run admin setup, sign-in with accessible form labels/errors/duplicate-submit guard, theme switcher (Dark/Light/Auto), password change, sign-out-all, active sessions list, and scoped API key creation (one-time copy) + revocation.
  - **Acceptance:** End-to-end setup → login → create/revoke scoped API key → logout flow passes without console errors.

---

## Wave 2: Watch Space — Films, Series & Anime (P1)

> **Goal:** Deliver a complete, fast Jellyfin-parity video library and playback experience inside the isolated `Watch` Space (`/watch/*`), using `iviKwe` & `jellyfin` as behavioural specs.

### Track `[SERVER]` — Watch Ingestion, Metadata, Catalog & Playback

- [x] **W2-S1 `[SERVER]` Watch Domain Schema Migration & DTOs**
  - **Create:** `server/migrations_library/0002_watch_domain.sql`, `server/crates/vundabar-types/src/watch.rs`
  - **Scope:** Tables for `watch_series`, `watch_seasons`, `watch_items` (films & episodes), `watch_media_files`, `watch_streams` (video/audio/subtitle), `watch_chapters`, `watch_attachments`, `watch_progress`, `watch_people`, `watch_genres`, `watch_studios`, `watch_tags`, `watch_segments` (intro/outro markers), plus FTS5 virtual table triggers.
  - **Acceptance:** Migration applies cleanly; DTOs compile for both Linux and `wasm32`.

- [x] **W2-S2 `[SERVER]` `vundabar-probe` Container, Stream, Chapter & Attachment Probe**
  - **Files:** `server/crates/vundabar-probe/src/lib.rs`, `ffprobe.rs`, `naming.rs`
  - **Scope:** In-process / bounded-worker MKV/MP4 container probing extracting duration, video/audio/subtitle streams (codec, language, default/forced flags, HDR metadata), chapters, and embedded MKV font attachments; deterministic Films/Series/Anime path & filename parser (`S01E02`, multi-episode, anime absolute numbering).
  - **Acceptance:** Unit tests verify path parsing and stream/chapter extraction on sample fixtures without mutating source files.

- [x] **W2-S3 `[SERVER]` Watch Incremental Scanner (`fd` Discovery + Stat-Gate + Read-Only Guard)**
  - **Create:** `server/crates/vundabar-server/src/watch/scanner.rs`
  - **Scope:** `fd`-based discovery, symlink escape guard, empty-root guard (never prune library if mount disappears), `(mtime, size)` stat-gate skip for unchanged files, incremental upsert/prune, and SSE `ScanProgress` emission (all libraries or single library).
  - **Acceptance:** Scanning the read-only `moontier` reference library completes in `< 2 minutes`, emits live SSE progress, and makes zero writes inside the library root.

- [x] **W2-S4 `[SERVER]` Watch NFO Parser, Local Artwork Pipeline & Optional Online Providers**
  - **Create:** `server/crates/vundabar-metadata/src/nfo.rs`, `artwork.rs`, `watch_providers.rs`, `server/crates/vundabar-server/src/watch/artwork_api.rs`
  - **Scope:**
    - Precedence order: Sibling NFO > Embedded probe > Path naming > Opt-in online providers (TMDB/AniList via `W0-S4` SSRF-safe client).
    - Local artwork discovery (`poster`, `backdrop`/`fanart`, `logo`, `thumb`) cached in `media.db:artwork_cache` with HCT palette extraction (`W1-S1`) stored in `media.db:palette_cache`.
    - Authenticated, ACL-checked image endpoint `GET /api/v1/watch/artwork/:item_id/:kind` with ETag & immutable caching.
  - **Acceptance:** NFO metadata & local posters render in Watch catalog; monogram fallback renders cleanly when artwork is absent.

- [x] **W2-S5 `[SERVER]` Watch Catalog, Home Shelves, Facets, Next Up & User Lists API**
  - **Create:** `server/crates/vundabar-server/src/watch/catalog.rs`, `home.rs`, `progress.rs`
  - **Scope:**
    - `GET /api/v1/watch/home`: Library tiles (ACL-filtered), **Continue Watching**, **Next Up** (next unwatched episode after last watched), and Recently Added shelves.
    - `GET /api/v1/watch/libraries/:id/items`: Keyset pagination, sort, unwatched toggle, and genre/year/studio/person/tag facet filters.
    - `GET /api/v1/watch/items/:id`, `GET /api/v1/watch/series/:id` (with seasons/episodes + similar/suggestions), `POST /api/v1/watch/items/:id/progress`, mark played/unplayed, favorites, collections, history.
  - **Acceptance:** Integration tests verify Next Up ordering, facet filtering, ACL isolation, and zero N+1 queries.

- [x] **W2-S6 `[SERVER]` Watch Playback Planner, Direct/Remux/HW-HLS Pipeline & Subtitles**
  - **Create:** `server/crates/vundabar-server/src/watch/playback/planner.rs`, `direct.rs`, `hls.rs`, `subtitles.rs`, `sessions.rs`
  - **Scope:**
    - `POST /api/v1/watch/items/:id/playback-info`: Returns media streams, chapters, intro/outro segments, negotiated tier (`DirectPlay`, `Remux`, `AudioTranscode`, `HwTranscode` / `SwTranscode`), selected audio/subtitle track IDs, subtitle URL + extracted MKV font URLs, and decision reason.
    - Direct HTTP `Range` streaming, fMP4/CMAF HLS FFmpeg session lifecycle (idle cleanup, bounded concurrency, `transcode_dir` isolation), and cached embedded subtitle extraction (WebVTT / ASS + fonts).
  - **Acceptance:** Direct play range requests return `206 Partial Content`; HLS session cleans up temp segments on stop/timeout; subtitle & font endpoints enforce ACLs and `nosniff`.

- [x] **W2-S7 `[SERVER]` Trickplay Sprite Generation & Timeline Preview API**
  - **Create:** `server/crates/vundabar-server/src/watch/trickplay.rs`
  - **Scope:** Background/scheduled generation of low-res interval sprite sheets cached in `media.db:trickplay_cache` (or `cache_dir`), served via `GET /api/v1/watch/items/:id/trickplay` (manifest + sprite sheet).
  - **Acceptance:** Scrubbing a video with generated trickplay returns sprite coordinates and cached image without touching the media root.

### Track `[WEB]` — Watch Space UI & Immersive Video Player

- [x] **W2-W1 `[WEB]` Watch Space API Module & Shared Media Card Primitives**
  - **Create:** `web/js/spaces/watch/api_watch.js`, `web/css/watch.css`
  - **Scope:** Typed Watch API client built on `core/api.js` (`W1-W3`); poster/backdrop card grid with monogram fallback, progress bar, watched badge, and favorite toggle.
  - **`/inherit` Rule:** Share horizontal shelf & virtual grid layout primitives in `views_shared.css` / `core/components.js` so Read Space reuses the same shelf chrome.
  - **Acceptance:** `node --check` passes; cards maintain stable aspect ratio with zero layout shift during image load.

- [x] **W2-W2 `[WEB]` Watch Home, Library Facets, Detail, Series & User List Views**
  - **Create:** `web/js/spaces/watch/home.js`, `library.js`, `detail.js`, `series.js`, `search.js`, `lists.js`
  - **Scope:**
    - `/watch/home`: Library tiles, Continue Watching, Next Up, Recently Added shelves.
    - `/watch/library/:id`: Contextual Primary Tabs (`Items` | `Series` | `Genres & Filters` | `Unwatched`), M3 filter chips for genre/year/studio/person/tag, sort menu, virtualized grid (`vundabar-wasm`).
    - `/watch/item/:id` & `/watch/series/:id`: Hero with scoped cover-derived HCT palette (`theme.js`), stream badges, Play/Resume CTA, mark played/unplayed, Favorite, Add to Collection, Season selector + Episode list.
    - `/watch/search`, `/watch/collections`, `/watch/likes`, `/watch/history`.
  - **Acceptance:** Full Watch browsing flow verified at Compact, Medium, and Expanded viewports with loading, empty, and error+retry states.

- [x] **W2-W3 `[WEB]` Route-Backed Immersive Video Player (`/watch/play/:id`)**
  - **Create:** `web/js/player/playback_engine.js`, `web/js/player/player_view.js`, `web/js/player/track_picker.js`, `web/css/player.css`
  - **Scope:**
    - Mounts under `data-immersive="true"` (`W1-W4`), keeping shell DOM mounted underneath for instant back/restore.
    - **Strict Invariants:** Never set native `controls` on `<video>`; single `#player-timeline` seek bar with chapter ticks + trickplay hover preview; separate `#player-volume` control; fullscreen targets `#player-stage`.
    - Controls: Play/Pause, seek ±10s, playback speed, Audio & Subtitle track picker (M3 anchored menu/sheet), Skip Intro/Segment expressive pill, Stats-for-Nerds overlay, localized scrim with opaque fallback, throttled progress sync + `sendBeacon` on exit.
    - Keyboard shortcuts (Space/K play/pause, Left/Right seek, M mute, F fullscreen, Escape exit) only when no dialog/menu is open.
  - **Acceptance:** Direct play & HLS playback switch audio/subtitle tracks cleanly, display trickplay previews, save/resume progress, and return to exact prior scroll position on Back.

---

## Wave 3: Read Space — Manga, Novels, Books, AO3 & Translation (P1)

> **Goal:** Deliver a complete, high-performance reading library and reader suite inside the isolated `Read` Space (`/read/*`), using `Luthesca` as the behavioural specification.

### Track `[SERVER]` — Formats, Metadata, AO3 & Translation

- [x] **W3-S1 `[SERVER]` Read Domain Schema Migration & DTOs**
  - **Create:** `server/migrations_library/0003_read_domain.sql`, `server/crates/vundabar-types/src/read.rs`
  - **Scope:** Tables for `read_series`, `read_works` (manga/comics/novels/books), `read_authors`, `read_tags`, `read_progress` (content-anchored: `chapter_idx`, `block_idx`, `char_offset`, `pct`, `page_idx`), `read_bookmarks`, `read_annotations`, `ao3_sessions` (encrypted), `translation_jobs`, `translation_cache`, plus FTS5 triggers.
  - **Acceptance:** Migration applies cleanly; DTOs compile for both Linux and `wasm32`.

- [x] **W3-S2 `[SERVER]` Read Incremental Scanner & Series/Volume/Chapter Ordering**
  - **Create:** `server/crates/vundabar-server/src/read/scanner.rs`, `series_order.rs`
  - **Scope:** Reuse shared `fd` discovery + stat-gate + read-only root guard patterns from `W2-S3`; classify series, volume, chapter, and extra ordering deterministically; extract cover art into `media.db:artwork_cache` + HCT palette into `media.db:palette_cache` (`W1-S1`).
  - **Acceptance:** Unit tests verify natural volume/chapter/decimal ordering (e.g. `Vol. 2 Ch. 10.5`) and read-only root safety.

- [x] **W3-S3 `[SERVER]` Fixed-Page Format Adapters & Streaming Page Manifest API**
  - **Create:** `server/crates/vundabar-server/src/read/formats/archive.rs`, `pdf_djvu.rs`, `page_manifest.rs`, `media.rs`
  - **Scope:** Support CBZ/CBR/CB7/PDF/DjVu; cache archive entry manifests in `media.db:archive_entries`; serve `GET /api/v1/read/works/:id/pages` and individual pages via random-access / `io_uring` streaming with ETag caching, ACL checks, and `nosniff` headers (`W0-S4`).
  - **Acceptance:** Random-access page serving does not decompress entire archives into RAM and never blocks the Tokio runtime.

- [x] **W3-S4 `[SERVER]` Reflowable Format Adapters, Sanitized `chapter_cache` & XML-Preserving SVG Sanitizer**
  - **Create:** `server/crates/vundabar-server/src/read/formats/reflowable.rs`, `epub_resources.rs`, `sanitize.rs`
  - **Scope:**
    - Support EPUB/FB2/MOBI/HTML/TXT/DOCX/RTF; store sanitized, zstd-compressed chapters in `media.db:chapter_cache`.
    - Normalize resource MIME once (`base_mime(mime)`) before allowlist & dispatch so `image/svg+xml; charset=utf-8` can never bypass SVG sanitization.
    - Sanitize SVG while preserving canonical camelCase XML attributes (`viewBox`, `preserveAspectRatio`, `clipPath`, `linearGradient`, `radialGradient`, `stdDeviation`) and stripping `<script>`, `on*` handlers, and external `href`s.
  - **Acceptance:** Regression tests prove `image/svg+xml; charset=utf-8` with `<script>`/`onload` is stripped while valid SVG `viewBox` renders intact.

- [x] **W3-S5 `[SERVER]` Read Catalog, Home Shelves, Neighbors, Progress & Bookmarks API**
  - **Create:** `server/crates/vundabar-server/src/read/catalog.rs`, `home.rs`, `progress.rs`, `annotations.rs`
  - **Scope:**
    - `GET /api/v1/read/home` (Library tiles, **Continue Reading**, Recently Added), `GET /api/v1/read/libraries/:id/works`, `GET /api/v1/read/works/:id`, `GET /api/v1/read/works/:id/neighbors` (`prev_work` / `next_work` for seamless multi-volume chaining), `GET /api/v1/read/series/:id`.
    - Content-anchored progress sync, bookmarks/annotations CRUD, likes, collections, history — all ACL-enforced (`W0-S5`).
  - **Acceptance:** Integration tests verify neighbor chaining order, content-anchored progress persistence, and ACL enforcement.

- [x] **W3-S6 `[SERVER]` Read External Metadata Providers & Manual Identify Queue**
  - **Create:** `server/crates/vundabar-metadata/src/read_providers.rs`, `matcher.rs`, `server/crates/vundabar-server/src/read/metadata_api.rs`
  - **Scope:** Opt-in auto-match & manual Identify across AniList, MangaDex, MangaUpdates, RanobeDB, OpenLibrary, and Hardcover using the shared SSRF-safe HTTP client (`W0-S4`), with cover caching and a review queue.
  - **Acceptance:** Mock provider tests verify matching, SSRF rejection on malicious cover URLs, and review queue approve/reject transitions.

- [x] **W3-S7 `[SERVER]` `vundabar-ao3` Passive Rate-Governed Client & NMT/LLM Translation Pipeline**
  - **Files:** `server/crates/vundabar-ao3/src/lib.rs`, `client.rs`, `parser.rs`, `session_crypto.rs`, `translate.rs`, `server/crates/vundabar-server/src/read/ao3_api.rs`
  - **Scope:**
    - Passive rate-governed AO3 parser/client (strictly via `W0-S4` SSRF-safe client), optional FlareSolverr bridge, encrypted per-account session store (zeroized key material, versioned `/api/v1/read/ao3/session/handoff` route).
    - Cached NMT/LLM translation backend (LibreTranslate, CTranslate2, Ollama, OpenAI, Gemini, Claude) with background job progress over SSE (`W0-S6`), preferences, and audit log.
  - **Acceptance:** Unit tests verify rate-governor backoff, session encryption/decryption without logging secrets, and cached translation hit/miss flow.

### Track `[WEB]` — Read Space UI, Readers & Stretchy M3 Edge-Pull

- [x] **W3-W1 `[WEB]` Read Space Catalog, Home, Detail, Series, Search & Lists Views**
  - **Create:** `web/js/spaces/read/api_read.js`, `home.js`, `library.js`, `detail.js`, `series.js`, `search.js`, `lists.js`, `web/css/read.css`
  - **Scope:**
    - `/read/home`: Library tiles, Continue Reading, Recently Added shelves (reusing `core/components.js` shelf primitives).
    - `/read/library/:id`: WASM virtualized grid, contextual Primary Tabs (`Works` | `Series` | `Tags & Filters` | `Unread`), `@tag` / `!@tag` filter chips.
    - `/read/work/:id` & `/read/series/:id`: Hero with scoped cover-derived HCT palette (`theme.js`), Read/Resume CTA, Like heart toggle, Translate action, Collections, chapter/volume list.
    - `/read/search`, `/read/collections`, `/read/likes`, `/read/history`.
  - **Acceptance:** Verified across Compact/Medium/Expanded viewports with `@tag`/`!@tag` search and HCT palette scoping.

- [x] **W3-W2 `[WEB]` Shared Stretchy M3 Expressive Edge-Pull Chapter/Volume Transition**
  - **Create:** `web/js/readers/reader_edge_pull.js`, `web/css/reader_edge_pull.css`
  - **Scope:**
    - Pure-JS state machine (`IDLE`, `PULLING`, `ARMED`, `COMMITTING`, `CANCELLING`), `0..0.12` deadzone, rubber-band curve, `>= 1.0` commit threshold with `0.85` hysteresis disarm, muted higher-resistance boundary cue (`Start` / `Finished`), and `requestAnimationFrame` damped spring.
    - Supports touch/pointer drag + desktop mouse wheel/trackpad with `220ms` edge-arrival dwell guard; honors `prefers-reduced-motion` (in-place crossfade pill) and `aria-live="polite"` announcements.
    - Backward pull lands at **END** (last page / bottom) of previous chapter/volume; forward pull lands at **START** (page 0 / top).
  - **`/inherit` Rule:** Shared identically by Fixed-Page Manga, Local Novel, and AO3 readers — zero duplicated overscroll logic.
  - **Acceptance:** Unit & browser interaction tests verify threshold arming, hysteresis disarm, RTL inversion, muted boundary cap, and reduced-motion fallback.

- [x] **W3-W3 `[WEB]` Route-Backed Fixed-Page Manga/PDF Reader (`/read/open/:id`)**
  - **Create:** `web/js/readers/reader_host.js`, `manga.js`, `manga_nav.js`, `manga_webtoon.js`, `worker.js`, `worker_ring.js`, `web/css/reader_manga.css`
  - **Scope:**
    - Mounts under `data-immersive="true"` (`W1-W4`).
    - `OffscreenCanvas` Web Worker with strict **`< 150 MiB` LRU bitmap ring**, prefetching both next and previous neighbor works.
    - Modes: Single Page (LTR/RTL), Dual-Page Spread, Continuous Webtoon; zoom/pan-aware integration with `reader_edge_pull.js` (`W3-W2`), landing on `?page=last` on backward volume pull; HUD arrows, scrubber, and `[`/`]` keyboard shortcuts remain immediate.
  - **Acceptance:** Memory stays `< 150 MiB` on large CBZ archives; backward & forward multi-volume chaining works cleanly in LTR, RTL, and Webtoon modes.

- [x] **W3-W4 `[WEB]` Route-Backed Reflowable Novel & Book Reader (`/read/open/:id`)**
  - **Create:** `web/js/readers/novel.js`, `novel_canvas.js`, `novel_measure.js`, `novel_pager.js`, `novel_chrome.js`, `novel_annotations.js`, `web/css/reader_novel.css`
  - **Scope:**
    - Native DOM **CSS Multi-Column** pagination (measuring geometry once per resize/typography change via `vundabar-wasm` helpers, translating column track on page turn) + Continuous Scroll mode.
    - Preserves native text selection (`hasSelection()` guard on drag), CJK/BiDi, tables, footnotes, highlights/bookmarks, TOC drawer, typography sheet, Original / Translated toggle, and multi-volume chaining via `/api/v1/read/works/:id/neighbors` + `reader_edge_pull.js` (`W3-W2`).
  - **Acceptance:** Zero layout thrashing on page turns; content-anchored progress restores accurately across viewport resizes and font-size changes.

- [x] **W3-W5 `[WEB]` AO3 Hub, Work Reader & Translations Views (`/read/ao3/*`, `/read/translations`)**
  - **Create:** `web/js/spaces/read/ao3_hub.js`, `ao3_filters.js`, `ao3_session.js`, `translations.js`, `web/css/ao3.css`
  - **Scope:**
    - Contextual Read Extended tabs (`Local` | `AO3` | `Translations`).
    - AO3 browse/filter/search, encrypted session handoff/status UI, work detail, and seamless opening inside the shared Novel Reader (`W3-W4`) with intra-work edge-pull.
    - `/read/translations`: Provider preferences, active SSE job progress bar, cancel/retry controls, and translation audit table.
  - **Acceptance:** Full AO3 browse → open → translate → toggle Original/Translated flow works with strict CSP and `< 800 LOC`/file.

---

## Wave 4: Separated Jellyfin-Style Admin Dashboard, Operations & NixOS (P2)

> **Goal:** Deliver complete server operations inside an isolated `/admin/*` sub-shell (never mixed with Watch/Read user spaces) and production NixOS packaging.

### Track `[SERVER]` — Admin & Operations APIs

- [x] **W4-S1 `[SERVER]` Admin Library CRUD, Path Validation & Scan Controls API**
  - **Create:** `server/crates/vundabar-server/src/admin/libraries.rs`
  - **Scope:** Admin-only `/api/v1/admin/libraries` CRUD (`space`, `kind`, `root_path`, `options_json`), read-only path validation (exists, readable directory, non-overlapping check), trigger scan-one / scan-all / cancel scan, and read-only guard for declarative libraries.
  - **Acceptance:** Non-admin receives `403`; invalid paths return structured validation errors; scans emit SSE `ScanProgress`.

- [x] **W4-S2 `[SERVER]` Admin User Management, Roles & Library ACL Matrix API**
  - **Create:** `server/crates/vundabar-server/src/admin/users.rs`
  - **Scope:** List/create/disable/delete users, reset passwords, assign roles (`admin`/`member`), manage `account_library_access` per user across Watch & Read libraries, inspect/revoke active user sessions & devices (preventing lockout of the last active admin).
  - **Acceptance:** Admin creates member, grants 1 Watch + 1 Read library, and verifies member sees strictly those libraries across Home, Search, and Playback/Reader.

- [x] **W4-S3 `[SERVER]` Scheduled Tasks, Activity Log & Backup/Restore API**
  - **Create:** `server/crates/vundabar-server/src/admin/tasks.rs`, `activity.rs`, `backup.rs`, `settings.rs`
  - **Scope:**
    - Scheduled tasks runner (periodic library scans, trickplay generation, cache cleanup) with manual trigger, cancel, and persisted run history in `library.db:task_runs`.
    - Paginated `activity_log` (scans, auth/security events, metadata refreshes, admin mutations) with retention pruning.
    - Online SQLite `VACUUM INTO` backup/export for `library.db` + settings, and admin-guarded restore validation; safe server branding/config editing.
  - **Acceptance:** Admin triggers and cancels a scheduled task, verifies persisted activity entry, and tests backup export/restore on a temp instance.

### Track `[WEB]` — Isolated Admin Dashboard Sub-Shell

- [x] **W4-W1 `[WEB]` Isolated `/admin/*` Sub-Shell & Primary Tab Bar**
  - **Create:** `web/js/admin/admin_shell.js`, `web/js/admin/api_admin.js`, `web/css/admin.css`
  - **Scope:** Dedicated RBAC-guarded admin shell with explicit "Back to Media" exit link and M3 Primary Tabs: `Overview` | `Libraries & Scans` | `Users & ACLs` | `Scheduled Tasks` | `Activity & Logs` | `Settings & Branding`.
  - **Acceptance:** Non-admin navigating to `/admin/*` is redirected cleanly; admin tabs never leak into Watch/Read navigation.

- [x] **W4-W2 `[WEB]` Admin Overview, Libraries, Users/ACLs, Tasks, Activity & Settings Views**
  - **Create:** `web/js/admin/overview.js`, `libraries.js`, `users.js`, `tasks.js`, `activity.js`, `settings.js`
  - **Scope:**
    - `Overview`: Server health, version/git rev, active scans/jobs, storage & DB stats, active sessions/devices.
    - `Libraries & Scans`: Add/edit/delete libraries (Watch & Read), path validation feedback, Scan One / Scan All buttons with live SSE progress.
    - `Users & ACLs`: User table, create/reset-password dialogs, per-library checkbox ACL matrix grouped by Space.
    - `Scheduled Tasks`, `Activity & Logs` (paginated filterable table), `Settings & Branding` + Backup/Restore controls.
  - **Acceptance:** Every admin dialog traps/restores focus, guards duplicate submits, and passes `< 800 LOC`/file.

### Track `[CROSS]` — NixOS Module & Operator Docs

- [x] **W4-C1 `[CROSS]` NixOS Systemd Module & Operator / API Documentation**
  - **Create:** `server/nix/module.nix`, `docs/operator.md`, `docs/api.md`
  - **Scope:** Hardened NixOS `services.vundabar` module (`DynamicUser` / dedicated user, `ReadOnlyPaths` for media roots, `ReadWritePaths` for state/cache/transcode, declarative library options, `flake.nix` `nixosModules.default`); complete operator guide & `/api/v1/*` contract docs.
  - **Acceptance:** NixOS module evaluates cleanly via `nix flake check` (or module eval test) with strict sandboxing options.

---

## Wave 5: Musika Local-First Resilience, Hardening & Quality Gates (P2)

> **Goal:** Add Musika-inspired offline resilience, complete security/performance hardening, and verify the entire Web Shell visually and interactively across all viewports.

### Track `[WEB]` — Local-First Offline Ledger & Silent Health Resilience

- [x] **W5-W1 `[WEB]` IndexedDB Local-First Offline & Cache Ledger (`offline_ledger.js`)**
  - **Create:** `web/js/core/offline_ledger.js`
  - **Scope:**
    - Two-tier IndexedDB ledger (Musika behavioural spec): explicit `permanent` offline saves (downloaded chapters/works/manifests) vs. purgeable reading/playback cache with quota enforcement.
    - Offline progress mutation queue that buffers watch/reading progress while disconnected and replays idempotently on reconnect.
    - Per-space "Downloaded" filter/ordering chip so offline users can browse cached items seamlessly.
  - **Acceptance:** Going offline in DevTools allows opening previously cached chapters/pages and queues progress updates without errors.

- [x] **W5-W2 `[WEB]` Silent Server-Health Probe & Non-Blocking Offline Mode**
  - **Files:** `web/js/core/api.js`, `web/js/core/shell.js`
  - **Scope:** Combine SSE disconnect detection with a lightweight 5s `/api/v1/health` probe when offline; display a calm **Offline** status chip in the Top App Bar and automatically switch surfaces to the local cached catalog; restore full online catalog and replay queued progress on the first successful ping **without noisy toast spam**.
  - **Acceptance:** Stopping and restarting `vundabar-server` transitions smoothly Online → Offline → Online with queued progress synced and zero toast spam.

### Track `[CROSS]` — Security, Performance & Visual/A11y Verification

- [x] **W5-C1 `[CROSS]` Security & Privacy Regression Suite**
  - **Create:** `server/crates/vundabar-server/tests/security_suite.rs`
  - **Scope:** Automated tests for RBAC/ACL isolation across Watch & Read, API-key scope enforcement, CSRF rejection, SSRF redirect blocking, EPUB SVG XSS sanitization, security headers on HTML/media/asset routes, symlink traversal blocking, and secret-free log assertions.
  - **Acceptance:** `cargo test --workspace` passes 100% of security regression tests.

- [x] **W5-C2 `[CROSS]` Headless Chromium Visual, Reflow & WCAG 2.2 AA Audit (`scripts/visual-audit.mjs`)**
  - **Create:** `scripts/visual-audit.mjs`
  - **Scope:** Launch `vundabar-server` against a test fixture and audit all core routes (Auth, Watch Home/Library/Detail/Player, Read Home/Library/Detail/Manga/Novel/AO3, Admin tabs) across:
    - Viewports: `320×568` (WCAG reflow), `360×800` (Compact), `640×360` (Compact height), `768×1024` (Medium), `1280×800` & `1600×900` (Expanded).
    - Checks: Zero console/CSP errors, zero broken custom elements/SVGs, Dark & Light contrast, 200% text zoom, `:focus-visible` & focus-not-obscured, `<dialog>` focus trap/restore, `/` search shortcut, `prefers-reduced-motion`, loading/empty/error/offline states.
  - **Acceptance:** `nix develop -c bash scripts/check-all.sh` (including `visual-audit.mjs`) exits `0` with archived audit screenshots.

- [x] **W5-C3 `[CROSS]` Performance & Scan Throughput Benchmark**
  - **Scope:** Measure cold startup (`VUNDABAR_STARTUP_TRACE=1`), `moontier` read-only scan/probe time (`< 2 min` target), WASM gzip size (`< 350 KiB`), fixed-page worker memory (`< 150 MiB`), and smooth 2–6 column virtual scrolling; record results in `docs/benchmarks.md`.
  - **Acceptance:** All performance budgets verified and documented.
  - **Status (2026-12-24):** harness + results in `docs/benchmarks.md` (`.nix-state/benchmarks/report*.json`). Measured: cold startup **58.2 ms**; WASM gzip **87,717 B = 24.5%** of the 350 KiB budget; fixed-page ring **128 MiB** (< 150 MiB; 10/10 unit tests); grid **2–6** columns; Read fixture scans 629 / 422 ms (11 works, 0 errors); read-only guard **0 writes**. **The `moontier` `<2 min` target was NOT met on this workstation's sshfs mount under load:** P4-chunked 379.4 s, P16 streaming 390.8 s, P24 streaming **353.3 s** (2,032/2,032 files, 2,032 items, 0 errors, 0 writes). Per-file `ffprobe` latency over the 1.5 TiB sshfs mount + host load 17–30 is the bottleneck; a tuned `-probesize`/`-analyzeduration` experiment gave only ~6% and dropped stream metadata, so it was not shipped. Expected `<120 s` on local NVMe or a quiet link; recorded honestly as FAIL in `docs/benchmarks.md`.

---

## Wave 6: Native Android Mobile Client (`/mobile`) — 1:1 Parity (P3)

> **Goal:** Build the native Android Jetpack Compose / Material 3 client in `/mobile` after Server + Web V1 contracts stabilize, achieving near 1:1 feature and visual parity with `/web`.

### Track `[MOBILE]` — Android Foundation, Watch & Read Parity

- [x] **W6-M1 `[MOBILE]` Gradle Scaffold, Offline Nix APK Build & Core Architecture**
  - **Create:** `mobile/package.nix`, `mobile/deps.json`, `mobile/app/build.gradle.kts`, `mobile/app/src/main/java/dev/vundabar/mobile/core/*`, `di/*`
  - **Scope:**
    - Reproducible offline Nix APK derivation (`gradle.fetchDeps` / `mitmCache`) wired into `flake.nix` as `packages.mobile`.
    - Hilt DI, Retrofit/OkHttp/SSE client against `/api/v1/*`, encrypted `ServerCredentialsStore` (Android Keystore) supporting Cookie & Bearer API key auth, `compose-stability.conf`, `@Immutable`/`@Stable` + `ImmutableList` hygiene.
    - Optional `mobile/rust-core/` JNI crate if needed for shared cache/parser acceleration.
  - **Acceptance:** `nix build .#mobile` and `gradle :app:testDebugUnitTest :app:assembleDebug` succeed reproducibly offline.

- [x] **W6-M2 `[MOBILE]` M3 Adaptive Shell, Space Switcher & Dynamic Cover Theming**
  - **Create:** `mobile/app/src/main/java/dev/vundabar/mobile/ui/theme/*`, `ui/navigation/*`, `ui/components/*`
  - **Scope:** Adaptive M3 Navigation Bar / Rail / Drawer matching Web's destination order, top-level **Watch / Read Space Switcher**, dynamic cover HCT palettes (`material-kolor`), `>= 48dp` touch targets, Coil 3 downsampled thumbnail cache, and shared Connect/Settings/API-key screens.
  - **Acceptance:** Phone portrait, phone landscape (compact height), and tablet expanded layouts preserve navigation state on rotation/resize.

- [x] **W6-M3 `[MOBILE]` Mobile Watch Space & Media3/ExoPlayer Video Player**
  - **Create:** `mobile/app/src/main/java/dev/vundabar/mobile/feature/watch/*`
  - **Scope:** Isolated Watch Home (Library Tiles, Continue Watching, Next Up, Recently Added), Library with facets & Paging 3, Film/Series detail with dynamic HCT hero, Favorites/Collections/History, and Media3/ExoPlayer playback (Direct/HLS, audio & subtitle track picker, chapters/skip-intro, progress sync).
  - **Acceptance:** Video playback resumes with selected audio/subtitle tracks and syncs progress back to `vundabar-server`.

- [x] **W6-M4 `[MOBILE]` Mobile Read Space, Readers & Shared Stretchy M3 Edge-Pull**
  - **Create:** `mobile/app/src/main/java/dev/vundabar/mobile/feature/read/*`, `feature/reader/shared/*`, `feature/reader/manga/*`, `feature/reader/novel/*`, `feature/ao3/*`
  - **Scope:**
    - Isolated Read Home, Library, Work/Series detail (Like, Translate, Read/Resume), Search (`@tag`/`!@tag`), AO3 Hub & Translations views.
    - Shared `ChapterEdgePullState` (pure Kotlin, JVM-tested) + `StretchyChapterEdgeOverlay` (`MotionScheme.expressive()`, haptics, reduced-motion) + `ChapterEdgeNestedScroll` (`NestedScrollConnection`).
    - Fixed-Page Manga viewer (`SubsamplingScaleImageView` / Pager + Webtoon) and Compose `NovelPaginator` + Scroll reader with seamless multi-volume neighbor chaining (`?pos=end` / `?page=last`).
  - **Acceptance:** JVM unit tests pass for `ChapterEdgePullStateTest`; 1:1 parity checklist with `/web` verified.

- [x] **W6-M5 `[MOBILE]` Mobile Offline Sync & Background Progress Reconciliation**
  - **Create:** `mobile/app/src/main/java/dev/vundabar/mobile/core/sync/*`
  - **Scope:** Local Room/SQLite offline download & progress queue, WorkManager sync when returning online, and silent Offline mode parity with Web (`W5-W1`/`W5-W2`).
  - **Acceptance:** Offline reading/watching progress reconciles cleanly on reconnect without overwriting newer server timestamps.
  - **Status (2026-12-24):** implemented with an encrypted/plain SQLite offline store + `ProgressSyncJobService` (JobScheduler) because the pinned offline Gradle dependency set does not include Room/WorkManager/Paging 3 (see `mobile/README.md` §Divergences for the platform-justified substitutions); JVM tests cover progress-queue reconciliation (`ProgressReconcilerTest`) and the offline store. `nix build .#mobile` succeeds offline (debug APK ~24 MB); `mobile-release` was not attempted.

---

## Wave 7: Future-Proofing Backlog (Post-V1 / Deferred)

> **Goal:** Keep post-V1 ambitions cleanly scoped so they never bloat Waves 0–6, while ensuring extension boundaries remain intact.
>
> **Status:** intentionally deferred post-V1 — these four items are **not** implemented and are not part of V1 acceptance. The extension boundaries that make them additive remain in place (`MediaSpace` enum, `web/js/core/space_registry.js` route/space registry, provider modules behind `vundabar-metadata`).


- [ ] **W7-F1 `[CROSS]` `Listen` (Audio/Music) Space Integration**
  - **Scope:** Register `listen` in `web/js/core/space_registry.js` and `MediaSpace::Listen` in `vundabar-types`; add audio library scanner, album/artist/track/playlist views, persistent queue drawer, ReplayGain, synced lyrics, and gapless playback.
- [ ] **W7-F2 `[SERVER]` SyncPlay Groups, Remote Session Control & Casting**
  - **Scope:** Multi-client synchronized playback rooms, remote play/pause/seek commands via SSE/WebSocket, and Chromecast/DLNA casting adapters.
- [ ] **W7-F3 `[CROSS]` Optional Plugin / Package Boundary & Localization (i18n) Framework**
  - **Scope:** Sandboxed plugin/provider contract for community metadata/subtitle extensions and multi-language string catalogs for Web & Mobile.
- [ ] **W7-F4 `[CROSS]` Optional Native Desktop GPUI Client (Musika Lineage)**
  - **Scope:** Thin GPUI desktop window consuming `/api/v1/*` + SSE for users wanting a dedicated keyboard-driven desktop experience alongside the Web Shell.

---

## V1 Release Acceptance Scenario (Waves 0–5 Complete)

Vundabar V1 is complete when a clean `nix build .#server` instance passes the following end-to-end scenario against read-only media roots:
1. Admin completes `/setup`, adds a Watch library (Films/Series/Anime) and a Read library (Manga/Novels), validates paths, and triggers scans from `/admin/libraries` while observing live SSE progress.
2. Watch Home displays real posters/NFO metadata, Library Tiles, Continue Watching, Next Up, and facet filters; Read Home stays completely isolated in the Read Space with cover-derived M3 HCT palettes.
3. Admin creates a non-admin member in `/admin/users` and grants access to one Watch library and one Read library; the member sees strictly those libraries across Home, Search (`/`), and direct media URLs.
4. Member plays an episode in `/watch/play/:id` with chosen audio/subtitle tracks and trickplay preview, exits cleanly back to prior scroll position, and resumes in Watch Home.
5. Member opens a manga volume and a novel in `/read/open/:id`, pulls across chapters/volumes with the stretchy M3 edge-pull transition, toggles an AO3/translated chapter, and continues reading seamlessly while temporarily offline (recovering silently on reconnect).
6. `nix develop -c bash scripts/check-all.sh` passes 100% (Rust fmt/clippy/tests, JS syntax, `< 800 LOC` modularity, `< 350 KiB` WASM gzip, and headless Chromium visual/WCAG 2.2 AA audit).

### V1 Verification Record (2026-12-24)

| Scenario step | Evidence |
| :--- | :--- |
| 1. Setup, libraries, validate, scans + SSE | `tests/admin_*` (18 tests), `tests/watch_scan.rs`, `tests/read_scan.rs`, live `localLibTest` + visual audit seed (`/setup` → admin → scans 4/4, 4/4, 7/7; SSE progress observed by HUD) |
| 2. Watch Home / Read Home isolation + palettes | visual audit matrix: `/watch/home`, `/read/home`, shelves/cards, scope palettes on detail/reader/player (`data-palette-scope`), 284-run matrix; `tests/watch_home.rs`, `tests/read_catalog.rs` |
| 3. Member ACL isolation (Watch + Read) | `tests/security_admin_acl.rs`, `tests/security_watch.rs`, `tests/security_read.rs`, `tests/security_watch_media.rs`, `tests/security_read_content.rs`; audit `member-carol` flow (only granted Watch library visible; Read home empty; direct `/read/work/9` denied) |
| 4. Episode playback, tracks, trickplay, back-scroll, resume | `tests/watch_playback.rs` + `tests/watch_subtitles.rs` (direct/remux/HLS/range/subtitles/fonts), `tests/watch_trickplay.rs`; audit player flow (direct MP4 + native/MSE HLS with CSP `media-src 'self' blob:`, skip-intro, track picker, trickplay hover, `#player-back` scroll restore, Escape) |
| 5. Readers, edge-pull, translate toggle, offline recovery | `tests/web/reader_edge_pull.test.mjs`, `tests/web/worker_ring.test.mjs`; audit reader + offline + reduced-motion + zoom flows (CBZ single/dual/webtoon, EPUB paged/scroll, annotations, translation toggle, offline cached turn → queued progress → reconnect replay, chip clears 122 ms) |
| 6. `scripts/check-all.sh` | gate logs in `.nix-state/gate-logs/` + audit artifacts in `.nix-state/visual-audit/` (`summary.json` + 296 PNGs): fmt, clippy `--all-targets -D warnings`, JS `node --check` + `node --test`, `cargo test --workspace` (all targets), modularity, WASM size (87,717 B gzip), visual/WCAG audit (284 matrix runs across 320×568, 360×800, 640×360, 768×1024, 1280×800, 1600×900; dark + light; 10,252/10,252 checks passed) |
| Perf budget caveat | `moontier` read-only scan measured **353.3 s** (P24) vs `< 120 s` target on this sshfs host under load; all 2,032 files/items created with **0 errors** and **0 writes** in the library roots. See `docs/benchmarks.md` §1/§3 for the three-run data and caveat. |

**Clean Nix build + manual desktop verification (2026-12-24):**
- `nix build .#server` → `/nix/store/qbq0a3hxf6i8fd1123szi95cd90pb2k1-vundabar-server-0.1.0` (single binary embedding `web/` + WASM, PATH-wrapped with ffmpeg/fd/mutool/ddjvu/unrar).
- `nix build .#wasm-assets` → `/nix/store/31jlg1x5kjf4mrbnlzdyzvj1yzvg0w4g-vundabar-wasm-assets-0.1.0` (gzip 87,717 B).
- `nix build .#mobile` → `/nix/store/pxf081xfwf2axfcb3lvgxmzmpb27qdgw-vundabar-mobile-0.1.0` (23.2 MiB debug APK; 95 JVM tests green).
- `nix flake check --no-build` → rc 0 (module hardening contract + all package/app/devShell outputs evaluate).
- Nix-built server against the committed fixtures on a free loopback port: admin `/setup`, scans **4/4 Watch, 4/4 Manga, 7/7 Novels, 0 errors**; Watch Home 4 items, Read Home 4+7 works; real desktop Chromium (niri/Wayland) screenshots in `.nix-state/niri-evidence/` (`login`, `watch-home`, `watch-play` direct-MP4 frame loaded, `read-home`, `read-open-novel` reflowable, `read-open-cbz` PDF page, `admin-overview`).
- **Final full gate (`scripts/check-all.sh`, 2026-12-24T21:39–21:44 local; 0 skipped): 7/7 gates PASS, 0 failed, 0 skipped** — wasm 0s, fmt 1s, clippy 4s, js 2s, test 77s (64 targets / 536 tests, 0 failures), modularity 2s, visual 199s (284 matrix runs + 166 interactions, **10,252/10,252 checks passed**, 296 screenshots). Logs: `.nix-state/gate-logs/20261224T213945-3058831-*.log`; summary: `.nix-state/visual-audit/summary.json`; `nix flake check` rc 0.

---

## Wave 8: Post-V1 Follow-up — Design Audit, Waydroid Runners & Metadata Parity (2026-12-24)

> **Trigger:** user follow-up after V1: (1) verify the Material 3 design system-wide for elements that are too large / too small; (2) add Waydroid and its runners to the flake for the Mobile and Google TV clients; (3) review the metadata system against Luthesca and close capability gaps; (4) exercise metadata extraction/matching against the mounted read-only literature collection (`/home/rplakama/Projects/litelature-dir`, 1,167 catalogable works: mangas/books/doujishin/novels).
>
> **Evidence:** `docs/design-review.md`, `docs/metadata-review.md`, `docs/literature-metadata-report.md`, `docs/waydroid.md`; artifacts under `.nix-state/design-review/`, `.nix-state/literature-audit/`, `.nix-state/gate-logs/`.

- [x] **W8-D1 `[WEB]` Design & sizing audit — M3 too-large / too-small verification**
  - **Scope:** measured 142 route/viewport loads (39 routes, 6 viewports) with before/after computed metrics; fixed `/read/library` 312px header/200px blank band, Watch/Read library-tile mismatch (272×190 vs 221×74), duplicate Watch CTAs, 320px "Collections" clipping + cramped search field, 640/768 two-row app bars, oversized detail heroes, settings/account header split, admin stat grid orphans (7+1 at 1600, long column at 320), 40–44px reader controls, and 200% zoom overflow on `read-work-epub` (container-query stack).
  - **Acceptance:** full visual/WCAG audit PASS with 0 failures/skipped, 200% zoom reflow PASS, node tests + modularity PASS. **Result:** `10,190/10,190` checks, 0 failed, 0 skipped, 284 matrix runs, 296 screenshots; 200% zoom 72/72 PASS; `node --test` 27/27. Residual decisions recorded in `docs/design-review.md` §7 (320px 11px bottom-bar labels, brand text hidden ≤359 and 600–767, Watch eyebrow removal, compact-height player 40px, no permanent design-metrics gate).
- [x] **W8-D2 `[MOBILE]` Mobile M3 sizing audit + Google TV / Leanback client support**
  - **Scope:** touch targets (favorite overlays 34→48dp, reader HUD 40/36→48dp, chapter rows), typography (SectionHeader 22→16sp, TV 10-foot scales), FlowRow action/tag rows, libraries grid 180→150dp, compact-height hero 232→168dp, drawer 280→360dp, `WideContent` (840/960dp), novel scroll-mode `nestedScroll` axis bug; `LEANBACK_LAUNCHER`, `android:banner` (640×360 PNG), optional leanback/touchscreen/gamepad features, `TvSupport` detection (UI mode/FEATURE_LEANBACK + 960×540dp Waydroid TV heuristic), 2dp focus rings, `TvKeyMapper` D-pad mapping for Player/Manga/Novel/TOC/sheets.
  - **Acceptance:** `gradle :app:testDebugUnitTest :app:assembleDebug` + `nix build .#mobile` succeed; APK badging shows Leanback activity + banner; JVM tests green. **Result:** **111 JVM tests, 0 failures** (95 + 16 `TvSupportTest`); debug APK 25.1 MB; `nix build .#mobile` → `/nix/store/vz19x77jr6hpzx7fsk98qv539134661y-vundabar-mobile-0.1.0`; badging verified. Not rendered on a real device/emulator (no runtime in this environment); documented in `mobile/README.md`.
- [x] **W8-X1 `[CROSS]` Waydroid integration in `flake.nix` (Mobile & Google TV runners)**
  - **Scope:** `nix/waydroid/` single-source runner factory + scripts (`waydroid`, `waydroid-mobile`, `waydroid-tv` with 1920×1080@320dpi / 960×540dp Leanback mode), `nixosModules.waydroid` (`vundabar.waydroid.{enable,mobilePackage,installRunners}`, wraps `virtualisation.waydroid`), flake apps/packages + `checks` (`waydroid-module-eval`, `waydroid-runners-test`), fake-CLI test suite, `docs/waydroid.md`.
  - **Acceptance:** `nix flake check` PASS; runners build and dry-run correctly; NixOS module evaluates; no real container required for CI. **Result:** `nix flake check` rc 0 (`module-hardening-contract`, `waydroid-module-eval`, `waydroid-runners-test` 181/181); `nix build .#waydroid .#waydroid-mobile .#waydroid-tv` OK; `aapt2` confirms `dev.vundabar.mobile.debug` + Leanback activity + banner; runners auto-detect package/activity and degrade gracefully with hints (`Waydroid is not initialized…`). **Not verified:** real binder/container boot, `waydroid init` image download, Android UI rendering, D-pad/focus on the TV layout, `192.168.240.1` reachability — this host is not NixOS and has no binder; acceptance checklist in `docs/waydroid.md` §11.
- [x] **W8-M1 `[SERVER]` Metadata system review vs Luthesca — ingestion, matcher, providers, review/auto-match**
  - **Scope:** reviewed Luthesca metadata capabilities and implemented Read-side parity (clean-room): ComicInfo.xml all fields (CBZ/CBR/CB7, `LanguageISO` fallback, Unknown-author + generic/doujinshi `<Series>` filtering), PDF `/Info`, EPUB OPF `calibre:series`/`belongs-to-collection`/publisher/first-image cover, FB2 `<sequence>`, folder-derived series (container-layer skip, cleaning, 60% majority), filename volume/chapter/`cNNN`-prefix order, fallback title cleaning, `sort_title` series prefix + numeric order, `metadata_json` provenance, rescan preservation (external metadata/cover/lock; fixed external-cover purge bug); matcher rewritten (exact 1.0, token-set+JW blend, containment asymmetry, kind alignment, author/year hints, `format_hint`); providers by-id/ISBN direct lookups (AniList/MangaDex/MangaUpdates/RanobeDB/OpenLibrary/Hardcover), RanobeDB `/api/v0` fix, Hardcover `VUNDABAR_HARDCOVER_API_KEY` env token with `provider_status.error=missing_api_key`, `failed_providers`/`provider_status`; `ApplyIdentifyRequest.authors`; review/locks/background auto-match subset (`/admin/metadata/review*`, `/locks`, `/match*`).
  - **Acceptance:** gap matrix in `docs/metadata-review.md`; unit/integration tests; fmt/clippy/modularity; existing Read + security suites green. **Result:** `docs/metadata-review.md` (301 lines) with capability matrix, `metadata_json` schema, provider matrix, API docs and honest gaps; 55 metadata unit tests + new `read_metadata_ingest` (4), `read_metadata_ingest_epub` (3, incl. real GED `1.epub`/`100.epub` smoke), `read_metadata_matching` (4), server lib 180; all existing read/security regressions green; `check-modularity.sh` PASS (477 files); fmt + clippy clean. **Not implemented (documented):** full Luthesca auto-match worker (scan hook/scheduler/persistent queue/rate-governor backoff), provider ping/health route, per-field locks, Web UI for identify/review/locks/auto-match, loose image directories (GED `capitulo-NN/*.webp`, Bugle Call loose jpg dirs), `init.html` title edge, `ReadWorkCard` publisher/volume/number DTO fields. **Observation from literature run:** auto-match 0/3 (conservative consensus/ambiguity handling skipped all three fixtures — safe but zero gain); identify clean 20 correct / 9 wrong / 1 below / 3 no-candidate across 33 samples (19/27 expected matches correct; baseline 18/27 + 4 ambiguous), above-threshold precision 63%→77% (clean) / 80% (default), expected-no-match false positives 2→0, stored-title false accept `100` gone; RanobeDB recovered (0 failures/19 candidates); magic by-id/URL/ISBN(book)/`Title - Author` all 1.0; post-final fixes verified in addendum (Bugle Call order, GED AniList fallback) — see W8-M2.
- [x] **W8-M2 `[DATA]` Literature directory metadata benchmark (read-only mount)**
  - **Scope:** reproducible `scripts/metadata-audit.mjs` + `scripts/lib/metadata-*.mjs`; cold/warm scans, container ground truth, ingest coverage/matching, reader smoke, identify (clean/default/stored/magic), apply→queue→approve/reject, SSRF reject, review/dismiss/locks/auto-match, rescan preservation, read-only guard; baseline (rev `4fbd740`) vs final binary; report `docs/literature-metadata-report.md`; artifacts under `.nix-state/literature-audit/`.
  - **Acceptance:** full 5-library scan (1,167 works) with 0 errors and 0 writes in the read-only mount; baseline→final comparison; honest attribution of expected non-matches. **Result:** main final run (binary 22:39, rev `d74be96` + workspace): **1,167 works / 80 series, 0 errors, 0 writes** (read-only guard clean at every phase; 6,060 files unchanged); cold scan Mangas **994.4 s** / Novels 404.0 s / Doujinshi 18.3 s / Books 1.2 s / Articles 0.3 s (new extraction + concurrent load; not an isolated benchmark), warm rescan **4.5 s all skipped**; data 5.06 GB, cache 649 MB. Ingest: declared title **629/629**, author 420→**484** (GED `Unknown` ×222 filtered), tags works 59→**260** (tokens **1255/1255**), language 428→**573** (main final; Doujinshi `LanguageISO` post-fix **588/587 matches**), year 98→**223/223**, overview 22→**64/64**, cover 939→**1166/1166**, folder groups **80/80** cleaned (11 renamed via metadata majority), PDF `/Info` 0→**16/46**, series declared matches 9/11→**10/11**. Identify 33 samples: clean any 30/33 · above 26/33 · manual 20 correct/9 wrong/1 below/3 none (expected matches 19/27; baseline 18/27+4 ambiguous); default 20 correct/9 wrong/4 none; stored above 3/12 all correct; above-threshold precision 63%→**77%** clean / **80%** default; expected-no-match false positives **2→0**; providers **5/6 usable** (RanobeDB fixed; AniList 429 ×5 recorded in `failed_providers`; Hardcover 15× `missing_api_key`); magic anilist:id/URL + openlibrary:id + book ISBN + `Title - Author` = **1.0**. Apply: 3 approve (3 titles, **3 authors written**, 2 external covers OK, 1 SSRF reject with old cover kept) + 1 reject unchanged; review/dismiss/locks (409 when locked)/auto-match/locks persistence; rescan preservation PASS (external metadata/cover/authors/palette/lock survive forced re-extract; fixed external-cover purge); auto-match **0 matched / 3 skipped** (ambiguity; no miswrites). **Post-final addendum (binary 23:16 `9ba71bfc…`, `addendum.json`):** `The Bugle Call` 88-work re-scan **0 inversions** (c001→c046 with extras after their chapter); GED `100.epub` re-scan title `Capítulo 100` + default/clean identify top **AniList `The Greatest Estate Developer` 1.0**. Residual: OpenLibrary same-title-different-book ties (Shadow Slave/TBATE/Overlord default), AniList sequel tie (Mushoku main LN rank 5–6), default query has no clean-title fallback (RE:Zero 0 candidates, Hells Paradise 0.726), no manga-ISBN path, loose image dirs skipped (GED `capitulo-NN`, Bugle Call jpg dirs), `RE: Zero/init.html` work, nhentai adult `Tags` kept as declared values (product decision), auto-match over-conservative; main final tables retain the pre-fix Bugle Call/GED measurements as measured (addendum covers the fixes).

### W8 Verification Record (2026-12-24, HEAD `8bc6795`; final gate run 23:25–23:32 local)

| Area | Evidence |
| :--- | :--- |
| Design (Web) | `docs/design-review.md` + `.nix-state/design-review/{before,after,audit}`; full audit **10,190/10,190 checks, 0 failed, 0 skipped**, 284 matrix runs (39 routes × 6 viewports, dark+light), 166 interaction runs incl. 200% zoom 72/72, reduced-motion 7/7, members 11/11, 296 screenshots; `node --check` 104 modules, `node --test` 27/27 |
| Design (Mobile) + TV | `mobile/README.md`; 111 JVM tests, debug APK 25.1 MB, Nix APK badging: `dev.vundabar.mobile.debug`, `LAUNCHER`+`LEANBACK_LAUNCHER` `dev.vundabar.mobile.MainActivity`, `tv_banner`; `nix build .#mobile` → `/nix/store/vz19x77jr6hpzx7fsk98qv539134661y-vundabar-mobile-0.1.0` |
| Waydroid | `docs/waydroid.md`; `nix flake check` rc 0 (3 checks: `module-hardening-contract`, `waydroid-module-eval`, `waydroid-runners-test` 181/181); `nix build .#waydroid .#waydroid-mobile .#waydroid-tv` OK; `nix run .#waydroid-mobile -- --dry-run` / `.#waydroid-tv -- --dry-run` correct; real binder/container unverified on this host (checklist in doc §11) |
| Metadata parity | `docs/metadata-review.md`; metadata lib 55 tests; `read_metadata_ingest` 4 + `read_metadata_ingest_epub` 3 (incl. real GED `1.epub`/`100.epub`) + `read_metadata_matching` 4 + `read_metadata_anilist_fallback` 1; `cargo test --workspace` **61 targets / 583 tests, 0 failed**; fmt/clippy `-D warnings` clean; modularity PASS (479 files, 170,804 LOC, 0 failures/warnings) |
| Literature benchmark | `docs/literature-metadata-report.md` + `scripts/metadata-audit.mjs` + `.nix-state/literature-audit/{baseline,final,addendum}.json`; 1,167 works / 80 series, 0 errors, 0 writes; addendum: Bugle Call 0 inversions, GED AniList 1.0 |
| Final full gate | `scripts/check-all.sh` → **7/7 gates PASS, 0 failed, 0 skipped** (wasm 0s, fmt 1s, clippy 8s, js 2s, test 155s, modularity 2s, visual 212s); logs `.nix-state/gate-logs/20261224T232558-3395731-*.log`; audit summary `.nix-state/visual-audit/summary.json` (rev `8bc6795`, 10,190/10,190, 296 screenshots) |
| Nix packages & smoke (final HEAD `359d1ad`) | `nix build .#server` → `/nix/store/jnw1rvzdi4d1z0q8spdf0ymfn7nqpnkv-vundabar-server-0.1.0`; `.#wasm-assets` → `/nix/store/cyk5dwsvjsph2bgnnzbccgxnsa9hiz80-vundabar-wasm-assets-0.1.0` (203,636 B raw / 87,717 B gzip); `.#mobile` → `/nix/store/vz19x77jr6hpzx7fsk98qv539134661y-vundabar-mobile-0.1.0`; `nix flake check` rc 0 (3 checks: `module-hardening-contract`, `waydroid-module-eval`, `waydroid-runners-test` 181/181); Nix-built server smoke (`VUNDABAR_CONFIG`, rev `359d1ad`): health/meta OK, Web Shell + CSS 200, unknown API route returns typed `not_found` envelope. (An earlier build at `8bc6795` produced `3yn85…`/`pv1c…` for the same behavior code; docs-only commit `359d1ad` changed the server src hash.) |
| Notes / caveats | See the per-task residual lists above and `docs/design-review.md` §7, `docs/metadata-review.md` §10–§11, `docs/literature-metadata-report.md` §11–§12, `docs/waydroid.md` §10–§11. The design/metadata/literature reports are written in Chinese with English technical terms; `docs/waydroid.md` is English. `check-all.sh` js gate fix (`compgen` unavailable in Nixpkgs bash) is in commit `2d00d41`. |
