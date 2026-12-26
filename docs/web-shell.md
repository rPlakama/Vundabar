# Vundabar — Web Shell Design & Architecture Plan

- **Status:** Initial architecture locked (via `/grill-me` design review)
- **Target Platform:** Web (Zero-bundler Vanilla ES Modules + `wasm-bindgen`, embedded in Linux Rust/Axum server)
- **Design System:** Material Design 3 (Web) with cover-derived dynamic M3 HCT palettes
- **Reference Lineage:**
  - **Jellyfin:** Domain separation (unified server core, user-facing typed libraries, isolated Admin Dashboard)
  - **Musika:** Headless core / thin UI separation, event-driven state, local-first offline/cache ledger, silent server-health resilience
  - **Luthesca:** Read domain (Manga/Comics fixed-page OffscreenCanvas reader, Novel/Book CSS Multi-Column reader, AO3 Hub, Local Translation, `luthesca-theme` M3 HCT engine)
  - **iviKwe:** Watch domain (Films/Series/Anime catalog, `PlaybackEngine` Direct/Remux/HLS player, chapters/skip-intro, track selection, Jellyfin-inspired admin separation)
- **Updated:** 2026-12-24

---

## 1. Locked Architectural Decisions

| Decision Area | Locked Choice |
| :--- | :--- |
| **Navigation & Shell Chrome** | **Hybrid M3 Adaptive Shell + Jellyfin Top Context:** M3 Navigation Drawer / Rail / Bottom Bar for global destinations + contextual M3 Primary Tabs inside multi-section views (Library facets, Read Extended, Admin Dashboard). |
| **Domain Organization** | **Domain-Separated Spaces (`Watch` vs. `Read`):** Top-level Space Switcher isolates Home, Continue, Search, and Shelves per domain so Video and Books never mix on the same screen. |
| **Frontend Stack & Theming** | **Zero-bundler Vanilla ES Modules + WASM + Semantic M3 CSS Tokens:** Embedded in the Rust server binary, strict CSP, `< 800 LOC`/file modularity, with cover-derived dynamic M3 HCT palettes scoped per item/detail/reader boundary. |
| **Immersive Surfaces** | **Route-backed Full-Viewport Surfaces** (`/watch/play/:id`, `/read/open/:id`) that hide shell chrome while keeping shell DOM mounted underneath for instant History back/restore and scroll preservation. |
| **Musika Patterns** | Headless core / thin UI + event-driven state; local-first IndexedDB offline/cache ledger + silent server-health probe/reconnect; `/` shortcut to focus search (no complex vi-motions or Alt-Menu, since Vundabar serves multiple users). |
| **V1 Scope** | Core Watch Space (`iviKwe`), Core Read Space + AO3 & Translation (`Luthesca`), Separated Admin Dashboard (`Jellyfin`), plus extension hooks for a future `Listen` (Audio/Music) space and Native Mobile 1:1 parity contract. |

---

## 2. System Architecture & Jellyfin/Musika Separation

Vundabar separates **headless server/WASM domain engines** from a **thin, event-driven Web Shell**, and strictly partitions **User Media Spaces** from the **Admin Dashboard**.

```mermaid
flowchart LR
    subgraph WebShell["Vundabar Web Shell (/web + vundabar-wasm)"]
        Chrome["M3 Adaptive Chrome (Drawer / Rail / Bottom Bar + Space Switcher + Top Bar)"]
        WatchSpace["Watch Space (Films / Series / Anime + PlaybackEngine)"]
        ReadSpace["Read Space (Manga / Novels / AO3 / Translations + Readers)"]
        ListenHook["Listen Space Hook (Future Audio/Music Extension)"]
        AdminShell["Isolated Admin Dashboard (/admin/*)"]
        Shared["Shared Core (Router, API/SSE Bus, vundabar-theme HCT, IndexedDB Offline Ledger)"]
    end

    subgraph Server["vundabar-server (Linux Rust / Axum + SQLite WAL)"]
        API["Typed HTTP/JSON API (/api/v1/*)"]
        SSE["Live Event Stream (/api/v1/events)"]
        Auth["RBAC + Cookie Sessions + CSRF + Scoped API Keys"]
        WatchCore["Watch Domain (Scanner, Probe, Artwork, Playback Planner, HLS)"]
        ReadCore["Read Domain (Formats, Page Manifest, Chapter Cache, AO3, Translate)"]
        AdminCore["Admin Domain (Libraries, Users/ACLs, Tasks, Activity, Backups, Config)"]
        Search["Hybrid Search (Nucleo Fuzzy + SQLite FTS5, Space-Scoped)"]
    end

    subgraph Storage["Local Storage"]
        LibDB[("library.db (SQLite WAL)")]
        MediaDB[("media.db (SQLite WAL)")]
        FS["Read-Only Media Roots"]
    end

    Chrome --> WatchSpace
    Chrome --> ReadSpace
    Chrome -.-> ListenHook
    Chrome --> AdminShell
    WatchSpace --> Shared
    ReadSpace --> Shared
    AdminShell --> Shared

    Shared <-->|"Same-origin HTTP/JSON + Cookie/CSRF"| API
    Shared <--|"SSE (scans, jobs, health, hello)"| SSE
    API --> Auth
    API --> WatchCore
    API --> ReadCore
    API --> AdminCore
    API --> Search
    WatchCore --> LibDB
    WatchCore --> MediaDB
    WatchCore --> FS
    ReadCore --> LibDB
    ReadCore --> MediaDB
    ReadCore --> FS
    AdminCore --> LibDB
```

### Separation Boundaries (Jellyfin-Inspired)

1. **Media Spaces vs. Admin Dashboard:** User consumption (`Watch`, `Read`) and server operations (`/admin/*`) never share navigation tabs, page state, or mutations. Admin routes load an isolated sub-shell gated by RBAC (`role === "admin"`).
2. **Domain-Scoped Catalog & Search:** Libraries carry an explicit `space` (`watch` | `read` | future `listen`) and `kind` (`films`, `series`, `anime`, `manga`, `novels`, `books`). API queries for Home shelves, Continue lists, and Search pass the active space so results never bleed across domains.
3. **Headless Core / Thin UI (Musika Principle):** Playback planning, transcoding, format extraction, indexing, and HCT palette calculation live in Rust (`vundabar-server` / `vundabar-wasm`). The Web Shell paints published snapshots and dispatches typed intents; it never duplicates business rules.

---

## 3. Adaptive Shell Chrome & Navigation (Material Design 3 Web)

Layout decisions are driven by **current viewport dimensions** (CSS media queries + container queries for reusable cards/panes), never device labels. Breakpoints follow Material 3's Compact / Medium / Expanded principles adapted for Web content pressure:

| Viewport Class | CSS Width / Height | Primary Navigation | Top App Bar & Context |
| :--- | :--- | :--- | :--- |
| **Compact** | `< 600px` width | **M3 Navigation Bar** (bottom, 4–5 core destinations) + **Modal `<dialog>` Drawer** for overflow libraries/admin. *Compact height (`< 480px`): hide bottom bar and move destinations to modal drawer so media/content retains height.* | Top App Bar with Drawer trigger, **Space Switcher** segmented control (`Watch` / `Read`), Search trigger, Account/Offline indicator. |
| **Medium** | `600px – 1023px` | **M3 Navigation Rail** (persistent left rail, 80px) with Space Switcher at top + global destinations. | Top App Bar with Space-scoped Search field (`/`), Offline badge, Account menu + **Contextual Primary Tabs** inside multi-section views. |
| **Expanded / Large** | `>= 1024px` (fluid up to `1440px+`) | **M3 Standard Navigation Drawer** (persistent left drawer, 260–280px) showing Space Switcher, global destinations, active space's Libraries, and footer Scan HUD. | Top App Bar + Contextual Primary Tabs. Body prose, forms, and dialogs are width-constrained (`max-width: 68ch` for prose, `560px–720px` for forms/dialogs); grids flow smoothly without stretching cards. |

### Navigation Destinations (Consistent Across Variants)

- **Top-Level Space Switcher:** `Watch` | `Read` (segmented button / pill switcher at the top of the drawer/rail/header; switches active space and restores that space's last visited route or Home).
- **Space-Scoped Global Destinations (order, labels, and selection state stay identical across Bar / Rail / Drawer):**
  1. `Home` (active space's isolated Home)
  2. `Libraries` (active space's typed libraries)
  3. `Collections` (playlists / collections for active space)
  4. `Likes` (favorites for active space)
  5. `History` (watch or reading history)
- **Extended Space Destinations (Drawer / Overflow / Contextual Tabs):**
  - In **Read Space:** `AO3` hub, `Translations` queue & preferences.
- **Cross-Space Utility Destinations (Drawer footer / Account menu):**
  - `Settings` (appearance, playback/reader defaults, API keys, account)
  - `Admin` (visible only to admins; opens isolated `/admin/*` sub-shell)

### Contextual Top Tabs (Jellyfin Pattern)

Inside multi-section views, a single horizontal **M3 Primary Tab strip** provides fast sub-navigation without cluttering the global drawer:
- **Library View:** `Items` | `Series` | `Genres & Filters` | `Unwatched / Unread`
- **Read Extended:** `Local` | `AO3` | `Translations`
- **Admin Dashboard (`/admin/*`):** `Overview` | `Libraries & Scans` | `Users & ACLs` | `Scheduled Tasks` | `Activity & Logs` | `Settings & Branding`

---

## 4. Route Topology & Space Isolation

All routes are managed by a History API router (`js/core/router.js`) with module-scoped disposers to prevent listener/timer leaks on navigation.

### 4.1 Auth & Onboarding
- `/setup` — Initial admin account bootstrap
- `/login` — Sign in (cookie session + CSRF token)

### 4.2 Watch Space (`/watch/*`)
- `/watch/home` — Isolated Video Home: Library Tiles (Films/Series/Anime), **Continue Watching**, **Next Up**, Recently Added shelves
- `/watch/library/:id` — Typed video grid with sort, genre/year/studio/person/tag facets, unwatched toggle
- `/watch/item/:id` — Film detail (hero, dynamic HCT palette, media streams, chapters, play/resume, favorite)
- `/watch/series/:id` — Series/Anime detail (seasons tab/selector, episode list, Next Up CTA)
- `/watch/search` — Video-scoped hybrid search (`@Library`, `@tag`, `!@Library`, `!@tag`, quoted multi-word names, chips synced to `?q=`)
- `/watch/collections`, `/watch/likes`, `/watch/history` — Video-scoped user lists
- `/watch/play/:id` — **Immersive Full-Viewport Video Player**

### 4.3 Read Space (`/read/*`)
- `/read/home` — Isolated Book/Manga Home: Library Tiles, **Continue Reading**, Recently Added shelves
- `/read/library/:id` — Typed book/manga/novel grid with virtualized layout (`vundabar-wasm`), `@tag` / `!@tag` filtering
- `/read/work/:id` — Work detail (hero, dynamic HCT palette, chapters/volumes, Read/Resume split CTA, Actions split menu for Like/Translate/Download for offline/Add to collection)
- `/read/series/:id` — Series detail & ordered reading sequence
- `/read/search` — Book/Manga-scoped hybrid search (`@Library`, `@AO3`, `@tag`, `!@Library`, `!@tag`, quoted multi-word names, chips synced to `?q=`)
- `/read/collections`, `/read/likes`, `/read/history` — Read-scoped user lists
- `/read/ao3`, `/read/ao3/work/:id` — Passive rate-governed AO3 hub, filters, session manager, and work detail
- `/read/translations` — Translation preferences, active job status, and audit log
- `/read/open/:id` — **Immersive Full-Viewport Manga / Novel / AO3 Reader**

### 4.4 Shared User & Isolated Admin Routes
- `/settings`, `/settings/api-keys`, `/account` — Shared cross-space preferences, theme, and scoped API keys
- `/admin/overview` — System health, version, active scans, storage & DB stats
- `/admin/libraries` — Create/edit/validate libraries (Watch/Read), trigger single/all scans, library options
- `/admin/users` — Multi-user management, roles, per-library ACL matrix (`account_library_access`)
- `/admin/tasks` — Scheduled tasks & refresh intervals
- `/admin/activity` — Activity log, diagnostics, SSE event monitor
- `/admin/settings` — Server configuration, branding, metadata/translation providers

### 4.5 Search Query Syntax (Watch & Read)

Both `/watch/search` and `/read/search` send the raw input to
`GET /api/v1/search` (see [docs/api.md](api.md#5-search)); the server parses
the directives and echoes the normalized `include_tags` / `exclude_tags`, which
the views render as removable chips using the shared
`web/js/core/search_query.js` helpers (`formatTagToken`, `stripTagToken`,
`normalizeQuery`).

- `@tag` includes a content tag (multiple includes are ANDed); `!@tag` excludes
  it.
- `@<LibraryName>` filters to that library and `!@<LibraryName>` excludes it
  (exact name match after trim + case folding). In Read space `@AO3` selects
  AO3-cached works and an accessible Read library named `AO3`, if present;
  `!@AO3` excludes both. In Watch space `@AO3` has no special meaning (a Watch
  library named `AO3` first, otherwise a content tag). A query can combine
  libraries, `@AO3` and `@tag`; `@Library` alone browses every entry in that
  scope (items/works plus series).
- Quote multi-word names: `@"Watch A"`, `!@"slow burn"`, `@AO3 @"science
  fiction"`. Quotes are stripped from the stored value; an unclosed quote
  consumes the rest of the query.
- Free text is everything else; `?`/`#` stay in the echoed text and `foo@bar`,
  `email@example.com`, `!important` stay free text. Bare `@`/`!@` are empty
  directives and are ignored.
- Accessible library names take priority over a content tag of the same name
  (the token filters the library only). Names of libraries the caller cannot
  access are never resolved as libraries — they stay content tags, so a member
  cannot distinguish a hidden library from a nonexistent name or probe for its
  entries. Exclude-only queries (`!@tag`, `!@Library`, `!@AO3` alone) return no
  results.

### 4.6 Future Extension Hook (`/listen/*`)
- Registered through `js/core/space_registry.js` so adding an Audio/Music space (`Listen`) later requires only registering a space descriptor (`id`, `label`, `icon`, `rootRoute`, `routes`, `searchEndpoint`) without rewriting shell chrome or routing.

---

## 5. Immersive Media Surfaces

Both `/watch/play/:id` and `/read/open/:id` are **route-backed full-viewport surfaces**:
- Navigating to an immersive route adds a `data-immersive="true"` attribute on `#app-shell`, hiding the Drawer/Rail/Bottom Bar/Top Bar while **keeping the underlying shell DOM and scroll state mounted**.
- Exiting via the in-surface Back button, `Escape` (when no sub-dialog is open), or browser Back invokes `history.back()` (or falls back to the item detail route on deep links), restoring the previous view and scroll position immediately without re-fetching.

### 5.1 Video Player (`/watch/play/:id` — Inheriting `iviKwe`)
- Driven by in-house `PlaybackEngine` (`js/player/playback_engine.js`) on a single real movie timeline: negotiates Direct Play, Remux, Audio Transcode, or bounded HW/SW fMP4/CMAF HLS from the server's playback planner. Full-timeline VOD HLS is played by pinned self-hosted `hls.js` (`/vendor/hls.mjs`, `hls_adapter.js`, `enableWorker:false`); native HLS is only the fallback when MSE is unavailable and `canPlayType` is truthy (e.g. iOS Safari without MSE). Capability probes (`player_capabilities.js`) send supported codecs/containers, and quality ceilings plus hardware/software fallbacks use typed recovery (`player_recovery.js`).
- **Session & resilience:** HLS session metadata survives 30 minutes without access while the FFmpeg child parks after 90 s idle; `PlaybackSession` heartbeats every 15 s while visible. Pause/unpause and seeks never renegotiate; a `404` session expiry is renewed transparently at the exact current position. The server runner bounds disk via ahead-throttle (`SIGSTOP`/`SIGCONT`) and behind-playhead pruning; the client bounds buffer by time and bytes and uses `hls.js` retry policies. See [docs/web-player.md](web-player.md) for the full research, decisions, and module map.
- **Strict DOM invariants:** Never enable native `controls` on `<video>`; `#player-timeline` is the single seek/progress bar; `#player-volume` is separate; fullscreen targets `#player-stage`.
- **Controls & Overlays:** Play/Pause, seek/chapter markers, Skip Intro/Segment pill, Audio & Subtitle track picker (M3 anchored menu/sheet) with WebVTT/ASS rendering, subtitle timing/style (disabled for burn-in tracks), burn-in selection with explicit server-transcode note, Playback Speed, Overflow More menu (quality ceiling, Chapters, Stats for Nerds, PiP, Keyboard shortcuts), Stats-for-Nerds overlay with live output resolution/tier, and localized scrims behind controls with opaque fallback for worst-case bright video frames.
- **Account defaults & continuity:** `Settings → Playback` stores preferred audio/subtitle languages, subtitle mode, and auto-play-next server-side (`account_settings`, `GET|PUT /api/v1/watch/playback/preferences`). Volume, quality ceiling, subtitle offset/style stay device-local. Manual track choices carry to the next episode via a one-shot handoff; a cancelable Up Next card/countdown appears near the end of eligible episodes.
- **Platform & a11y:** Media Session metadata/actions, picture-in-picture, Wake Lock, fullscreen with iOS fallback; focus is captured in error/ended surfaces and returned from dialogs; live announcements cover playback state, mode changes, errors, and Up Next; shortcuts never hijack editable inputs, focused buttons/links, or open dialogs/menus. Caption style defaults to the system and offers external-CSS-only high-contrast/large presets.
- **Progress Sync:** Throttled progress beacons to `/api/v1/watch/items/:id/progress` + `sendBeacon` on unload/close; explicit seek-to-zero and ended transitions flush immediately.

### 5.2 Manga / Fixed-Page Reader (`/read/open/:id` — Inheriting `Luthesca`)
- Supports CBZ/CBR/CB7/PDF/DjVu via server page manifests and `OffscreenCanvas` Web Worker (`js/readers/worker.js`, `worker_ring.js`) enforcing a strict **`< 150 MiB` LRU bitmap ring**.
- Modes: LTR, RTL, Dual-Page Spread, Continuous Webtoon vertical scroll, stretchy M3 edge-pull chapter transitions (`reader_edge_pull.js`).

### 5.3 Novel / Reflowable Reader (`/read/open/:id` — Inheriting `Luthesca`)
- Supports EPUB/FB2/MOBI/HTML/TXT/DOCX/RTF and AO3 works via sanitized server chapters + embedded resources.
- Paginates using native DOM **CSS Multi-Column** (`reader_novel_canvas.js` + `reader_novel_measure.js` + `vundabar-wasm` geometry helpers): measures geometry once per resize/typography change and translates the column track on page turn so native text selection, CJK/BiDi, tables, footnotes, and annotations remain intact.
- Supports Original / Translated view toggle, typography sheet, TOC drawer, bookmarks/annotations, and content-anchored progress (`chapter_idx`, `block_idx`, `char_offset`, `pct`).

---

## 6. Material Design 3 Web Design System & Visual Restraint

### 6.1 Zero-Bundler & Strict CSP Contract
- **No Node build toolchain, no bundler, no runtime framework bloat.** Single ES-module entrypoint (`js/app.js`), embedded into `vundabar-server` at compile time (`VUNDABAR_WEB_DIR` + `VUNDABAR_WASM_PKG_DIR`).
- **Strict CSP:** `default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'; img-src 'self' data:; media-src 'self' blob:; connect-src 'self'; object-src 'none'`. No inline `<script>`, no inline `style=""` attributes (dynamic theme overrides apply via adopted `CSSStyleSheet` or scoped token classes), no CSS `@import` waterfalls.
- **Iconography:** Single inline SVG `<symbol>` sprite in `index.html` (zero external icon font fetches).

### 6.2 Token Architecture & Dynamic HCT Palettes
- Global M3 system roles live on `:root` (`tokens.css`) for Dark (`data-theme="dark"`), Light (`data-theme="light"`), and Auto (`prefers-color-scheme` with explicit user override persisted in `localStorage`).
- **Semantic Roles Only:** `--md-sys-color-primary`, `--md-sys-color-on-primary`, `--md-sys-color-primary-container`, `--md-sys-color-surface`, `--md-sys-color-surface-container-{lowest,low,default,high,highest}`, `--md-sys-color-on-surface`, `--md-sys-color-on-surface-variant`, `--md-sys-color-outline`, `--md-sys-color-outline-variant`, `--md-sys-color-error`.
- **Cover-Derived Dynamic HCT Palettes (`vundabar-theme`):** Computed server-side/WASM from poster or book cover art and applied **only to intentional container/view boundaries** (Item/Work detail hero, Series detail, immersive Reader/Player accents). Navigating away cleanly resets the scoped tokens to the user's resting theme.

### 6.3 Visual Restraint Rules (M3 Web Discipline)
- **Tonal surface hierarchy over decorative shadows:** Do not add drop shadows to static panels or cards just to look styled.
- **No glassmorphism, blur, glow, or translucent chrome:** Never use `backdrop-filter`, frosted glass, or semi-transparent backgrounds on navigation, menus, dialogs, or cards. Media overlays (player controls, hero text over artwork) must use localized opaque or scrim-backed surfaces verified against worst-case bright imagery.
- **Containment discipline:** Group via alignment, spacing, and typography first. Never nest cards inside cards. Never double-border outlined controls. Use `outline` for meaningful interactive boundaries (`>= 3:1` contrast) and `outlineVariant` only for non-essential dividers.
- **Expressive restraint:** Keep routine browsing calm and scannable. Reserve M3 Expressive touches (wavy scan progress indicator, stretchy edge-pull chapter transition, prominent primary play/read FAB/CTA) for meaningful state transitions and key moments, with full semantic parity under `prefers-reduced-motion`.

---

## 7. Resilience, Offline Ledger & Accessibility Contract

### 7.1 Local-First Cache & Silent Health Resilience (Musika Pattern)
- **IndexedDB Ledger (`js/core/offline_ledger.js`):** Tracks cached chapters, page manifests, and explicit user-downloaded items (two tiers: explicit `permanent` offline saves vs. purgeable playback/reading cache).
- **Automatic Health & Reconnect:** Driven by SSE `/api/v1/events` liveness plus a lightweight periodic health probe when disconnected.
  - When the server becomes unreachable, the Top App Bar displays a calm, non-blocking **Offline** status chip and surfaces automatically filter/serve locally cached items.
  - When the server responds again, the shell silently restores online state, replays queued progress writes, and removes the Offline chip **without spamming toasts**.

### 7.2 Keyboard Ergonomics & WCAG 2.2 AA Accessibility
Vundabar is built for multi-user households, not only power-user vi workflows:
- **Standard accessible keyboard model:** Full `Tab` / `Shift+Tab`, `Enter` / `Space`, `Escape`, and roving-tabindex `Arrow` keys in tabs, menus, and grids.
- **Global `/` Search Shortcut:** Pressing `/` anywhere outside an editable element (`input`, `textarea`, `select`, `[contenteditable]`) focuses the active space's Search input. No complex vi-motions or Alt-Menu radial overlays.
- **Semantic HTML First:** Native `<button>`, `<a href>`, `<dialog>`, `<nav>`, `<main>`, `<header>`, `<label>` + `<input>`. Never attach click handlers to `<div>` without full button/keyboard semantics.
- **Focus & Contrast:**
  - Visible `:focus-visible` indicator distinct from resting borders with zero layout shift.
  - Modal `<dialog>` traps focus while open and restores focus to the exact invoker on close.
  - Sticky headers and overlays use `scroll-padding` so focused elements are never obscured (WCAG 2.2 Focus Not Obscured).
  - Comfortable touch targets (`>= 44×44` CSS px for primary touch controls; strictly `>= 24×24` CSS px WCAG 2.2 minimum with spacing in dense toolbars).
  - Full 200% text zoom and `320px` single-column reflow without horizontal scrolling on standard views.
  - `prefers-reduced-motion: reduce` disables non-essential animations and replaces shimmer/wavy motion with static deterministic indicators.

### 7.3 Reachable UI States Matrix
Every view and async action must explicitly implement:
- **Loading:** Known-structure skeleton (only for predictable grids/shelves) or scoped inline progress indicator.
- **Refreshing:** Never hide or block already-loaded content; scope busy feedback to the refreshing section.
- **Empty:** Clear explanation + primary recovery action (e.g., "Add a library in Admin" or "Clear filters").
- **Error:** Actionable inline message with **Retry** (never discard user form input on error).
- **Offline / Stale:** Calm Offline indicator + local cached content where available.
- **Mutations:** Disable/guard against duplicate submits while pending while keeping the rest of the page interactive.

---

## 8. Proposed Web Client Structure & Modularity Gates

Every source file must remain strictly **`< 800 LOC`** (`scripts/check-modularity.sh`), and the compiled `vundabar-wasm` bundle must remain **`< 350 KiB` gzipped** (`scripts/check-wasm-size.sh`).

```text
web/
├── index.html                 # Single SPA shell, inline SVG sprite, strict CSP, <link> layers
├── favicon.svg
├── css/
│   ├── tokens.css             # M3 semantic color, type, shape, elevation, motion tokens
│   ├── layout.css             # Adaptive shell grid (Drawer / Rail / Bottom Bar / Top Bar)
│   ├── components.css         # Buttons, tabs, chips, dialogs, menus, snackbars, progress
│   ├── shell.css              # Space switcher, scan HUD, offline indicator, account menu
│   ├── views_shared.css       # Shared cards, shelves, detail hero, empty/error states
│   ├── watch.css              # Watch space views (seasons, episodes, facets)
│   ├── player.css             # Immersive video player controls, timeline, track pickers
│   ├── read.css               # Read space views (series, works, tags)
│   ├── reader_manga.css       # Fixed-page manga/webtoon reader & edge-pull
│   ├── reader_novel.css       # Reflowable CSS multi-column novel reader
│   ├── ao3.css                # AO3 hub, filters, session, translation surfaces
│   └── admin.css              # Isolated Admin Dashboard layout & tables
└── js/
    ├── app.js                 # Bootstrap, auth check, space registration, router mount
    ├── core/
    │   ├── router.js          # History router, immersive mode toggle, view disposers
    │   ├── shell.js           # Adaptive nav (Drawer/Rail/Bar), Space Switcher, `/` shortcut
    │   ├── space_registry.js  # Pluggable space definitions (watch, read, future listen)
    │   ├── api.js             # Transport, CSRF, typed errors, SSE client, health probe
    │   ├── offline_ledger.js  # IndexedDB cache/download ledger & offline replay queue
    │   ├── theme.js           # Dark/Light/Auto + scoped vundabar-theme HCT application
    │   ├── components.js      # M3 dialogs, anchored menus, snackbars, progress, tooltips
    │   ├── scan_hud.js        # Live SSE scan/job progress HUD
    │   └── wasm.js            # vundabar-wasm loader (virtual grid, theme, reader geometry)
    ├── spaces/
    │   ├── watch/             # home.js, library.js, detail.js, series.js, search.js, lists.js
    │   └── read/              # home.js, library.js, detail.js, series.js, search.js, lists.js, ao3*.js, translations.js
    ├── player/                # playback_engine.js, player_view.js, negotiation/session/recovery/actions/platform modules, track_picker.js
    ├── readers/               # reader_host.js, manga*.js, worker.js, worker_ring.js, novel*.js
    └── admin/                 # admin_shell.js, overview.js, libraries.js, users.js, tasks.js, activity.js, settings.js
```

### Web <-> Native Mobile 1:1 Parity Contract
When the Native Android (Jetpack Compose / M3) client is introduced, both clients share:
- The same `/api/v1/*` DTO contracts and SSE event schema.
- The same **Watch vs. Read Space** mental model, destination order, and M3 color roles / cover-derived HCT palettes.
- Any platform-justified divergence (e.g., Android background downloads vs. Web IndexedDB limits) must be explicitly documented alongside the API contract.

---

## 9. Phased Implementation Plan & Verification

Each phase delivers a testable vertical slice (API contract + Web Shell slice + automated checks):

1. **Phase 0 — Shell Foundation & Design System**
   - `tokens.css`, `layout.css`, `components.css`, `shell.css`, strict CSP `index.html`, inline SVG sprite.
   - `router.js`, `shell.js` (Drawer/Rail/Bottom Bar + Space Switcher + `/` search), `space_registry.js`, `api.js` (Auth/CSRF/SSE), `theme.js`, `/login` & `/setup`.
2. **Phase 1 — Watch Space (`iviKwe` Integration)**
   - `/watch/home` (Library Tiles, Continue Watching, Next Up, Recently Added), `/watch/library/:id` (facets/filters), `/watch/item/:id`, `/watch/series/:id`, `/watch/search`, `/watch/collections|likes|history`.
   - Route-backed immersive `/watch/play/:id` with `PlaybackEngine`, track pickers, chapters/skip-intro, and progress sync.
3. **Phase 2 — Read Space (`Luthesca` Integration)**
   - `/read/home`, `/read/library/:id` (WASM virtual grid + `@tag`/`!@tag`), `/read/work/:id`, `/read/series/:id`, `/read/search`, `/read/collections|likes|history`.
   - Route-backed immersive `/read/open/:id` (Manga `OffscreenCanvas` `< 150 MiB` worker ring + Novel CSS Multi-Column reader).
   - Extended Read tabs: `/read/ao3/*` and `/read/translations`.
4. **Phase 3 — Separated Admin Dashboard (`Jellyfin` Separation)**
   - Isolated `/admin/*` sub-shell with Primary Tabs: `Overview`, `Libraries & Scans`, `Users & ACLs`, `Scheduled Tasks`, `Activity & Logs`, `Settings & Branding`.
   - Live SSE `scan_hud.js` integration across Admin and Drawer footer.
5. **Phase 4 — Offline Ledger, Resilience & Visual/A11y Audit**
   - `offline_ledger.js` (IndexedDB cache + download tiers + offline replay) and silent health-probe reconnect.
   - Full visual, keyboard, and WCAG 2.2 AA verification across viewports.

### Verification Gates
- **Syntax & Modularity:** `node --check` on every ES module; `< 800 LOC`/file modularity script; `< 350 KiB` gzipped WASM check.
- **Viewport & Layout Matrix:** Verify in headless Chromium across Compact (`360×800`, `320×568` reflow, `640×360` compact height), Medium (`768×1024`), and Expanded (`1280×800`, `1600×900`) viewports.
- **Accessibility & States:** Pure-keyboard navigation + `/` shortcut + `<dialog>` focus trap/restore; Light/Dark/cover-HCT contrast (`>= 4.5:1` text, `>= 3:1` UI); 200% zoom; `prefers-reduced-motion`; loading, refresh, empty, error+retry, and offline→reconnect flows.
