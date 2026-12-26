# Vundabar — Internal Web Contract (agents)

Coordination contract for agents building the zero-bundler Web Shell
(`web/`). Read `AGENTS.md`, `docs/web-shell.md` and the relevant `TASKS.md`
sections first. The server contract (DTOs, routes, ACLs) is
`docs/impl-contract.md` + `server/crates/vundabar-types/src/*.rs`.

**Clean-room:** write your own ES modules/CSS. Do not copy from `Luthesca/`,
`ivikwe/`, `Musika/` or `jellyfin/`.

## 0. Build / verify commands

- `node --check web/js/**/*.js` must pass for every module you add.
- No bundler, no npm packages, no external URLs/fonts/icons; all assets are
  same-origin. Strict CSP is enforced:
  `default-src 'self'; frame-ancestors 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'; img-src 'self' data:; media-src 'self' blob:; connect-src 'self'; object-src 'none'`.
  - No inline `<script>`, no inline `on*=` attributes in HTML, no `style=""`
    attributes authored in HTML/templates, no `eval`/`new Function`, no
    external stylesheets. Constructable stylesheets (`new CSSStyleSheet()` +
    `adoptedStyleSheets`) and CSSOM (`.style.setProperty('--x', ...)` for
    geometry/progress) are allowed. Never use `innerHTML` with API/user data;
    build DOM with `document.createElement` / `components.el(...)`.
  - Icon sprite: single inline `<svg>` `<symbol>` set in `index.html`; icons
    referenced via `<use href="#icon-NAME">`. Icon names the shell/view code
    may use: `watch`, `read`, `home`, `library`, `collections`, `likes`,
    `history`, `search`, `settings`, `account`, `admin`, `menu`, `close`,
    `play`, `pause`, `back`, `forward`, `volume`, `mute`, `fullscreen`,
    `tracks`, `subtitles`, `speed`, `skip`, `next`, `prev`, `chevron-left`,
    `chevron-right`, `chevron-down`, `more`, `refresh`, `download`, `trash`,
    `edit`, `plus`, `check`, `warning`, `info`, `offline`, `online`,
    `translate`, `ao3`, `bookmark`, `bookmark-filled`, `heart`,
    `heart-filled`, `list`, `grid`, `book`, `film`, `tv`, `user`, `users`,
    `task`, `activity`, `backup`, `external`, `eye`, `eye-off`, `moon`, `sun`,
    `auto`, `copy`, `key`, `logout`, `lock`, `drama`, `menu-book`.
    (web-shell defines the full sprite; other agents use only these names.)
- The server embeds `web/` at compile time: after changing web files run
  `nix develop .# --command bash -c 'cd server && cargo build -p vundabar-server'`
  (or use the visual audit, which rebuilds). Server dev port for manual checks:
  `nix run .#localLibTest` → `http://127.0.0.1:8097` (moontier + fixtures; or
  `VUNDABAR_LOCAL_WATCH_PATH="$PWD/tests/fixtures/watch-library"`).
- Keep every file **< 800 LOC**; `scripts/check-modularity.sh` gates all
  `.js/.css/.html`.

## 1. File ownership

| Owner | Files |
| --- | --- |
| **web-shell** | `web/index.html`, `web/favicon.svg`, `web/css/{tokens,layout,components,shell,views_shared}.css`, `web/js/app.js`, `web/js/core/{api,wasm,theme,router,space_registry,shell,components,scan_hud}.js` (+ may add `views_notfound.js` / small helpers) |
| **web-auth** | `web/js/core/{views_auth,views_settings,offline_ledger}.js` |
| **web-watch** | `web/js/spaces/watch/{api_watch,home,library,detail,series,search,lists}.js`, `web/js/player/{playback_engine,player_view,track_picker}.js`, `web/css/{watch,player}.css` |
| **web-read** | `web/js/spaces/read/{api_read,home,library,detail,series,search,lists,ao3_hub,ao3_filters,ao3_session,translations}.js`, `web/js/readers/{reader_host,reader_edge_pull,manga,manga_nav,manga_webtoon,worker,worker_ring,novel,novel_canvas,novel_measure,novel_pager,novel_chrome,novel_annotations}.js`, `web/css/{read,reader_edge_pull,reader_manga,reader_novel,ao3}.css` |
| **web-admin** | `web/js/admin/{admin_shell,api_admin,overview,libraries,users,tasks,activity,settings}.js`, `web/css/admin.css` |
| **qa-audit** | `scripts/visual-audit.mjs`, `scripts/lib/audit-*.mjs`, `tests/visual/audit.config.json` |

Do not edit another owner's files. If you need a change in `components.js`,
`api.js`, `router.js`, `theme.js` or CSS tokens, message the lead/owner with the
exact requested signature/class; meanwhile use your own view CSS/classes as a
fallback.

## 2. DOM skeleton (index.html; web-shell owns, everyone can rely on)

```html
<!doctype html>
<html lang="en" data-theme="dark" data-appearance="auto">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="color-scheme" content="dark light">
  <!-- strict CSP meta matching the server header (defense in depth) -->
  <meta http-equiv="Content-Security-Policy" content="default-src 'self'; frame-ancestors 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'; img-src 'self' data:; media-src 'self' blob:; connect-src 'self'; object-src 'none'">
  <title>Vundabar</title>
  <link rel="icon" href="/favicon.svg" type="image/svg+xml">
  <!-- one render-blocking <link> per CSS layer, no @import; absolute /css/... paths -->
  <link rel="stylesheet" href="/css/tokens.css"> ... (layout, components, shell, views_shared, watch, player, read, reader_edge_pull, reader_manga, reader_novel, ao3, admin)
</head>
<body>
  <a class="skip-link" href="#main-content">Skip to content</a>
  <div id="app-shell" data-immersive="false">
    <header id="app-bar" class="app-bar"> … brand, drawer trigger (#nav-drawer-button),
      #space-switcher, #global-search-form > #global-search-input, #offline-chip,
      #scan-hud (live scan/job indicator), #account-menu-button … </header>
    <nav id="nav-drawer" class="nav-drawer" aria-label="Main navigation">…</nav>
    <nav id="nav-rail" class="nav-rail" aria-label="Main navigation">…</nav>
    <main id="main-content" class="main-content" tabindex="-1"><div id="view-root"></div></main>
    <nav id="nav-bar" class="nav-bar" aria-label="Main navigation">…</nav>
    <div id="toast-region" class="toast-region" role="status" aria-live="polite"></div>
  </div>
  <template id="icon-sprite">… <svg …><symbol id="icon-NAME" viewBox="0 0 24 24">…</symbol>…</svg></template>
  <script type="module" src="/js/app.js"></script>
</body>
</html>
```

- The sprite `<svg>` is inlined once (not a `<template>`) hidden with CSS/`aria-hidden`; `<use href="#icon-home">` works across the document.
- `#nav-drawer` / `#nav-rail` / `#nav-bar` all contain anchors with
  `data-nav="<id>"` (same destination order across variants; shell renders the
  same list into all three). Active destination: `aria-current="page"` +
  `.is-active`. `#space-switcher` contains two `<button data-space="watch|read" aria-pressed="true|false">`;
  clicking switches to that space's last route or `/watch/home` / `/read/home`.
- `/` global shortcut: focuses `#global-search-input` unless focus is in an
  editable (`input`, `textarea`, `select`, `[contenteditable]`) or a modal
  dialog/menu is open.
- Immersive: router sets `#app-shell[data-immersive="true"]` for
  `/watch/play/:id` and `/read/open/:id`; CSS hides app bar/nav/scan-hud and
  removes main padding; shell DOM stays mounted. Views must still render inside
  `#view-root` with a visible `<main>` landmark (it is the same `<main>`).
- Auth screens (`/setup`, `/login`): render inside `#view-root`; shell nav may be
  hidden via `#app-shell[data-chrome="hidden"]` (or simply CSS `.is-auth` state
  set by shell on those routes); `<main>` must remain, `<h1>` present.

## 3. Routes & views (web-shell's router + space_registry, everyone's views)

Every view module exports `export async function mount(root, ctx)` where `root`
is the `#view-root` element (already emptied) and `ctx` is:

```js
ctx = {
  path, pathname,            // e.g. "/watch/library/3"
  params,                    // { id: "3", ... } from route pattern
  query,                     // URLSearchParams
  space,                     // "watch" | "read" | "admin" | null
  navigate(to, { replace = false } = {}),   // SPA pushState/replaceState + render
  goBack(fallback = "/watch/home"),          // history.back() or navigate(fallback)
  onDispose(fn),             // register cleanup (runs before next mount)
  setTitle(title),           // document.title = `${title} · <brand>`
  rerender(),                // re-run current route's mount (retry/refresh)
  refreshShell(),            // re-render nav/space switcher active state
  auth,                      // api.getAuthState(): { account, role, scopes, csrf_token, authenticated }
  api,                       // core api object (same as importing core/api.js)
}
```
- `mount` may return a cleanup function instead of/in addition to `ctx.onDispose`.
  Router clears `root`, runs old disposers, awaits `mount`, catches errors and
  renders a generic error state with Retry (`ctx.rerender()`).
- Router intercepts same-origin `<a href="/...">` clicks; `target=_blank`,
  modifier keys and downloads are left to the browser. `popstate` restores the
  view and its saved scroll position; immersive exit must return to the prior
  scroll position.
- Route table (descriptor fields: `path`, `load: () => import(...).then(m => m.mount…)`,
  `space`, `immersive?`, `public?`, `admin?`):
  - `/` → redirect (auth-aware): `/watch/home` when authenticated, `/login`
    when initialized, `/setup` when `needs_setup`.
  - `/setup` → `views_auth.js::mountSetup` (public); `/login` → `mountLogin` (public).
  - Watch: `/watch/home` → `spaces/watch/home.js::mount`; `/watch/libraries` →
    `spaces/watch/library.js::mountIndex` (library index tiles; same module also
    exports `mount` for `/watch/library/:id`); `/watch/library/:id` →
    `spaces/watch/library.js::mount`; `/watch/item/:id` →
    `spaces/watch/detail.js::mount`; `/watch/series/:id` →
    `spaces/watch/series.js::mount`; `/watch/search` →
    `spaces/watch/search.js::mount` (reads `?q=`); `/watch/collections` &
    `/watch/collections/:id` → `spaces/watch/lists.js::mountCollections`;
    `/watch/likes` → `spaces/watch/lists.js::mountLikes`; `/watch/history` →
    `spaces/watch/lists.js::mountHistory`; `/watch/play/:id` →
    `player/player_view.js::mount` (immersive).
  - Read: `/read/home` → `spaces/read/home.js::mount`; `/read/libraries` →
    `spaces/read/library.js::mountIndex`; `/read/library/:id` →
    `spaces/read/library.js::mount`; `/read/work/:id` →
    `spaces/read/detail.js::mount`; `/read/series/:id` →
    `spaces/read/series.js::mount`; `/read/search` →
    `spaces/read/search.js::mount` (reads `?q=`); `/read/collections`,
    `/read/collections/:id`, `/read/likes`, `/read/history` →
    `spaces/read/lists.js::mountCollections|mountLikes|mountHistory`;
    `/read/ao3` → `spaces/read/ao3_hub.js::mount`; `/read/ao3/work/:id` →
    `spaces/read/ao3_hub.js::mountWork` (or ao3_hub exports both);
    `/read/translations` → `spaces/read/translations.js::mount`;
    `/read/open/:id` → `readers/reader_host.js::mount` (immersive).
  - Shared: `/settings` → `views_settings.js::mountSettings`;
    `/settings/api-keys` → `views_settings.js::mountApiKeys`;
    `/account` → `views_settings.js::mountAccount`.
  - Admin (`admin: true`; non-admins redirect to `/watch/home`):
    `/admin` → redirect `/admin/overview`; `/admin/overview`, `/admin/libraries`,
    `/admin/users`, `/admin/tasks`, `/admin/activity`, `/admin/settings` →
    `admin/admin_shell.js::mountAdmin` (renders the isolated admin sub-shell
    with M3 Primary Tabs `Overview | Libraries & Scans | Users & ACLs |
    Scheduled Tasks | Activity & Logs | Settings & Branding`, a "Back to Media"
    exit link to `/watch/home`, then delegates to the tab module's
    `mount(container, ctx)`).
  - Fallback (unknown path) → not-found view with link home (inside `<main>`).
- Redirects must not loop. Unauthenticated user hitting a protected route →
  replace `/login` (optionally `?next=<path>`); after login redirect to `next`
  if it is a safe internal path, else space home. First-run (`needs_setup`) →
  `/setup` for any route.
- Admin routes never appear in Watch/Read nav; `Admin` entry appears in the
  account menu/drawer footer only when `auth.role === 'admin'`.

## 4. Core module APIs

### `core/api.js` (web-shell)
```js
export class ApiError extends Error { code; message; details; status }
export const api = {
  get(path, { signal } = {}), post(path, body, { signal } = {}),
  put(path, body, { signal } = {}), patch(path, body, { signal } = {}),
  del(path, { signal } = {}),
  request(method, path, { body, signal, headers } = {}), // returns parsed JSON, throws ApiError
  sendBeacon(path, payload),                            // navigator.sendBeacon JSON (CSRF header not possible; append ?csrf= or use fetch keepalive fallback) — progress beacons only
  // auth + meta
  async refreshAuth(), getAuthState(), setAuthState(state), clearAuthState(),
  async getServerMeta(), getBranding(), getHealth(),
  // live events
  subscribeEvents(),           // idempotent; EventSource /api/v1/events, exponential reconnect; emits events
  on(event, handler) -> unsubscribe, emit(event, payload),
  // connection state: 'online' | 'offline'
  getConnectionState(), startHealthProbe(), stopHealthProbe(),
};
```
- CSRF: read cookie `vundabar_csrf` (decodeURIComponent) or `auth.csrf_token`;
  add `X-CSRF-Token` on every non-GET/HEAD request. (`fetch` credentials same-origin.)
- On 401 for a cookie session: emit `'auth:expired'`; app/shell redirects to
  `/login` (skip for `/auth/*` calls themselves).
- Events emitted: `'auth:changed'`, `'server:hello'` (payload Hello),
  `'scan:progress'` (payload ScanProgress), `'job:progress'` (JobProgress),
  `'library:updated'` (LibraryUpdated), `'server:heartbeat'`,
  `'connectivity'` (`'online'|'offline'`), `'auth:expired'`.
- Connectivity: SSE `onerror` → mark offline + start 5s `GET /api/v1/health`
  probe (3–4s timeout). Healthy probe → mark online, emit `'connectivity'`,
  reconnect SSE (fresh EventSource), stop probe. Shell/views react to
  `'connectivity'`/`getConnectionState()`; no toast spam on transitions (only
  the calm `#offline-chip`).

### `core/wasm.js` (web-shell; consumes theme-wasm's exports)
```js
export async function loadWasm()            // singleton; import('/wasm/vundabar_wasm.js') + default()
export async function loadWasmSafe()        // resolves null if wasm unavailable (pure-JS fallbacks)
export async function themeForSeed(seed)    // PaletteScheme object or null
export async function paletteCssVars(seed)  // { dark: {"--md-sys-color-*": "#..."}, light: {...} } | null
export function columnsForWidth(width, minItemWidth = 180, maxColumns = 6) // clamped 2..=6 (pure JS fallback ok)
export function computeGridWindow({ scrollTop, count, columns, itemHeight, gap, viewportHeight, overscan = 2 })
        // → { startIndex, endIndex, topOffset, totalHeight }, endIndex exclusive
export function indexAtPoint({ x, y, columns, itemWidth, itemHeight, gap, count })
export function readerPageTranslateX({ page, pageCount, contentWidth, columnGap, rtl })
export function readerSpread({ page, pageCount, rtl = false, coverSingle = true }) // { left, right }
export function readerFitScale({ mediaWidth, mediaHeight, viewportWidth, viewportHeight, cover = false })
export function readerClampZoom(zoom, min, max)
export function readerPageCountEstimate({ totalChars, contentWidth, contentHeight, fontSize, lineHeight, avgCharWidthEm = 0.5 })
export function readerPagesFromTrackWidth({ trackWidth, contentWidth, columnGap })
export function readerWebtoonTotalHeight(pageHeights, gap)
export function readerWebtoonPageAtScroll({ scrollTop, viewportHeight, pageHeights, gap })
export function readerWebtoonScrollForPage({ page, pageHeights, gap })
export function readerWebtoonProgress({ scrollTop, viewportHeight, totalHeight })
```
Wasm export map (from theme-wasm): `theme_for_seed`, `palette_css_vars`,
`dominant_seed_from_rgba`, `grid_columns_for_width`, `grid_window`,
`grid_index_at_point`, `reader_page_translate_x`, `reader_page_count_estimate`,
`reader_pages_from_track_width`, `reader_clamp_page`, `reader_spread_json`,
`reader_fit_scale`, `reader_clamp_zoom`, `reader_webtoon_total_height`,
`reader_webtoon_page_at_scroll`, `reader_webtoon_scroll_for_page`,
`reader_webtoon_progress`. Slice params use `Float64Array`.

### `core/theme.js` (web-shell)
```js
export function initTheme()                // restore localStorage 'vundabar.theme' (dark|light|auto), apply
export function getThemePreference()       // 'dark'|'light'|'auto'
export function setThemePreference(pref)   // persists + applies (also reacts to prefers-color-scheme when auto)
export function getResolvedTheme()         // 'dark'|'light'
export function applyCoverPalette(element, paletteScheme) // PaletteScheme from detail DTO; adopted CSSStyleSheet scoped to element; sets data-palette-scope
export function clearCoverPalette(element)
export function onChange(handler)          // theme change events
```
- `data-theme` on `<html>` is the resolved `dark|light`; `data-appearance` is
  the preference `dark|light|auto`. CSS tokens live on
  `:root`/`html[data-theme="dark"]` / `html[data-theme="light"]`.
- Cover scope: applied only to intentional boundaries (detail hero, reader,
  player accents). `applyCoverPalette(heroEl, detail.palette)`; view must call
  `clearCoverPalette(heroEl)` on dispose. Never leak scoped tokens to the
  whole app.

### `core/components.js` (web-shell; other agents consume — signatures are a contract)
```js
export function el(tag, attrs = {}, ...children)         // attrs: class, id, dataset:{}, aria-* via 'aria-label', on*: fn, href, type, value, checked, disabled, htmlFor, role, title, placeholder...; children: Node|string|number|array|null. Never parses HTML strings from data.
export function icon(name, { size = 24, label = '', className = '' } = {}) // <svg class="icon ..." aria-hidden="true"><use href="#icon-NAME">
export function button({ label, icon, variant = 'filled'|'tonal'|'outlined'|'text'|'danger', onClick, type = 'button', ariaLabel, disabled = false, id, className, title } = {})
export function linkButton({ href, label, icon, variant = 'tonal', className, id } = {}) // <a class="btn btn-...">
export function openDialog({ title, body, actions = [], size = 'medium', id, onClose, dismissible = true } = {})
   // appends a native <dialog class="dialog dialog--SIZE"> to body, showModal(), traps focus (native) + restores invoker on close; body: Node|string (text only); actions: [{ label, variant='tonal', id, onClick(dialogApi), closeOnClick=true }]; returns { dialog, close(), setBusy(busy), body, actions }
export function confirmDialog({ title, message, confirmLabel = 'Confirm', cancelLabel = 'Cancel', danger = false } = {}) // Promise<boolean>
export function openMenu(anchor, items, { align = 'end', label = 'Menu' } = {})
   // items: [{ label, icon?, href?, onSelect?, danger?, disabled?, id? }]; role=menu/menuitem, Arrow/Home/End/Escape, click-outside, focus restore; returns { close() }
export function showSnackbar(message, { variant = 'info'|'success'|'error', timeout = 4000, actionLabel, onAction } = {}) // into #toast-region; returns { dismiss() }
export function renderSkeleton({ kind = 'grid'|'shelf'|'detail'|'table'|'text', count = 6 } = {}) // Element with class="skeleton..." aria-hidden
export function emptyState({ icon = 'info', title, message, actionLabel, onAction, secondaryLabel, onSecondary } = {}) // Element (role=status)
export function errorState({ title = 'Something went wrong', message = '', retry, retryLabel = 'Retry' } = {}) // Element (role=alert) with retry button (onClick calls retry)
export function chip({ label, selected = false, onClick, removable = false, onRemove, href, icon } = {}) // button.chip or a.chip; aria-pressed when toggle
export function tabs({ items, active, onSelect, label = 'Sections', id } = {}) // role=tablist; items [{id,label,badge?}]; ArrowLeft/Right/Home/End; role=tab + aria-selected; returns Element
export function mediaCard({ href, title, subtitle, posterUrl, paletteSeed, progressPct, badge, favorite, onFavorite, kind = 'watch', fallbackLabel } = {})
   // <a class="media-card" href=...> with fixed aspect-ratio poster area, monogram fallback when posterUrl is null/undefined (never request missing artwork), progress bar, optional favorite button (stopPropagation/preventDefault), title/subtitle
export function shelf({ title, href, items, renderItem, emptyState: emptyNode, id } = {}) // <section class="shelf"> <h2 class="shelf-title"> + horizontal track; hides when items empty and no emptyState
export function virtualGrid({ container, items, renderItem, minItemWidth = 180, maxColumns = 6, rowHeight = 280, gap = 16, overscan = 2 } = {})
   // renders a virtualized grid using wasm gridWindow + columnsForWidth; returns { update(items), refresh(), destroy() }; container is an empty Element you created; cards positioned with transforms/CSS vars (CSSOM) inside a sized spacer; resize-aware; a11y list semantics optional
export function formField({ label, name, type = 'text', value = '', required = false, hint, error, options, placeholder, autocomplete, id } = {})
   // returns { wrapper, input } — label bound via for/id, error/hint in aria-describedby + role=alert on error text
export function setButtonBusy(button, busy, busyLabel = 'Working…')
export function formatDuration(ms) // 0:01:32 or 1:02:03
export function formatDate(ms)     // short locale date
export function formatBytes(bytes)
export function formatPct(pct)     // "42%" (accepts 0..100 or 0..1? use 0..100; server progress_pct is 0..100)
export function clamp(n, min, max)
export function clearChildren(node)
export function setHidden(node, hidden) // toggles [hidden] + aria-hidden
```
Use M3 classes from `components.css`; additional utility classes available:
`page`, `page-header`, `page-title` (apply to `<h1>`), `page-subtitle`,
`section`, `section-title`, `stack`, `row`, `cluster`, `muted`, `visually-hidden`,
`badge`, `chip-row`, `grid`, `card`, `form`, `form-actions`, `field`, `field-label`,
`field-hint`, `field-error`, `table`, `data-table`, `alert`, `alert-error`,
`spinner`, `progress`, `progress-bar`, `toggle-row`, `divider`.
View-specific classes: prefix with your area (`watch-`, `player-`, `read-`,
`reader-`, `ao3-`, `admin-`) and define them in your CSS file.

### `core/offline_ledger.js` (web-auth)
```js
export const ledger = {
  async queueProgress(space, entryId, payload),   // payload: plain object (watch: {kind:'progress', position_ms, duration_ms}; read: {kind:'progress', chapter_idx, block_idx, char_offset, pct, page_idx}) — stores one latest per (space, entryId) + timestamp
  async pendingProgress(),                        // [{ space, entryId, payload, queued_at }]
  async removePending(space, entryId),
  async replayProgress(),                         // POSTs queued mutations in order via fetch with CSRF cookie/header; returns { replayed, failed }; idempotent; drops 2xx/404, keeps network failures
  async cacheJson(key, value), async getJson(key), async removeJson(key),  // generic purgeable cache (space-scoped keys like `home:watch`, `work:3`, `manifest:3`)
  async cacheChapter(workId, idx, chapter), async getChapter(workId, idx),
  async cacheManifest(workId, manifest), async getManifest(workId),
  async putPage(workId, idx, blob), async getPage(workId, idx),   // page image Blob/ArrayBuffer → stored in IndexedDB
  async markDownloaded(workId, meta), async unmarkDownloaded(workId), async isDownloaded(workId), async listDownloaded(space),
  async purgeCache(),                             // remove purgeable tier, keep permanent downloads
};
```
- Two IndexedDB tiers: `permanent` (explicit offline downloads, never purged by
  cache cleanup) and `cache` (purgeable chapters/manifests/pages/home JSON).
  Degrade gracefully when IndexedDB is unavailable (in-memory Map fallback).
- In-memory `api.js` event `'connectivity'` `'online'` triggers
  `ledger.replayProgress()` in app/shell (silent; no toast spam).
- `offline_ledger.js` is imported by watch/read views (`import { ledger } from
  '../core/offline_ledger.js'` / `'../../core/offline_ledger.js'`).

### `core/scan_hud.js` (web-shell)
Subscribes to SSE `scan:progress` / `job:progress`; updates `#scan-hud`
(compact pill with progress + label) and `#scan-hud-button`/details; no layout
shift; `prefers-reduced-motion` static indicator; hides when idle.

### `space_registry.js` (web-shell)
Exports `SPACES`, `SPACE_NAV` (destination lists incl. Read `ao3`/`translations`),
`getSpace(id)`, `activeSpaceForPath(path)`, `activeNavForPath(path, space)`,
`routes` (all descriptors incl. dynamic imports) — see §3.

## 5. View-specific requirements (summary; see TASKS.md for full acceptance)

- **Watch** (`spaces/watch/*`, `player/*`): home shelves (library tiles,
  Continue Watching, Next Up, Recently Added) with empty/loading/error+retry;
  library page with contextual tabs (`Items | Series | Genres & Filters |
  Unwatched`), filter chips, sort menu, virtualized grid via `virtualGrid`;
  detail hero with `theme.applyCoverPalette`; series page with season selector +
  episode list; search page with `@Library`/`@tag`/`!@Library`/`!@tag` chips
  (multi-word names quoted as `@"..."` / `!@"..."`) synced to `?q=` and input
  `#search-input`; lists pages. All mutations (`progress`, `played`, `favorite`,
  collections) send CSRF via `api`; optimistic UI okay; duplicate-submit guards.
  Player: never set native `controls` on `<video>`; `#player-stage` fullscreen
  target; single `#player-timeline` seek bar with chapter ticks + trickplay
  preview; separate `#player-volume`; play/pause, ±10s, speed, audio/subtitle
  track picker (menu/sheet), Skip Intro pill, Stats-for-Nerds overlay, localized
  scrim; keyboard Space/K, arrows, M, F, Escape only when no dialog/menu open;
  throttled progress sync + `sendBeacon` on exit; back restores scroll.
  **Playback modes:** `tier=direct_play` → native `<video src=direct_url>`.
  `hls`/`remux`/`*_transcode` → the self-hosted `hls.js` 1.7.5 ESM build at
  `/vendor/hls.mjs` (`hls_adapter.js`, `enableWorker:false`, strict CSP, zero
  CDN/blob workers) whenever MSE is available; native HLS is only the fallback
  when MSE is unavailable while `canPlayType('application/vnd.apple.mpegurl')`
  is truthy (e.g. iOS Safari without MSE).
  The server publishes a full-timeline VOD `stream.m3u8` (pre-computed 6 s
  fMP4 segments, `init.mp4`, `#EXT-X-ENDLIST`) immediately; `video.currentTime`
  is the movie timestamp in every mode (no `baseMs` rebasing, no gap-skipper).
  Pause/unpause is pure `video.pause()`/`video.play()`; seeks set
  `video.currentTime` and never restart the session; only recipe changes
  (audio, quality cap, burn-in subtitles, codec escalation, retry) renegotiate
  `PlaybackInfo`. A burned-in image subtitle (`requires_burn_in: true`) is
  selectable and forces a server overlay transcode; text/ASS subtitles are
  fetched with retry into `VTTCue`s or rendered by vendored `jassub`
  (`/vendor/jassub.es.js` + module worker/WASM, same-origin, strict CSP).
  `PlaybackInfo.hls.codecs` (e.g. `avc1.4D401E,mp4a.40.2`) is still the
  advertised codec string; if the browser cannot decode the resulting fMP4,
  the recovery path escalates to software/H.264. Film fixture is MP4 →
  DirectPlay so the browser audit exercises native playback; MKV/HLS/ASS/
  burn-in are covered by Rust integration tests, Node unit tests and the
  generated-media live browser verification script.
  Trickplay preview: `GET /api/v1/watch/items/:id/trickplay` manifest
  (`{interval_secs, tile_width, tile_height, cols, rows, count, tiles:[{index,
  start_ms, url}]}`); on timeline hover compute tile index =
  `floor(time / (interval_secs*cols*rows))`, `row/col` from the remainder, use
  a positioned `<img>`/background with `tiles[tileIndex].url` and offset
  `-col*tile_width, -row*tile_height` (CSSOM/class), show time label; if
  `available:false` skip preview gracefully.
- **Read** (`spaces/read/*`, `readers/*`): home shelves, library with
  `Works | Series | Tags & Filters | Unread` tabs + `@tag`/`!@tag` chips +
  virtual grid; `/read/search` supports `@Library`, `@AO3`, `@tag`/`!@tag` and
  quoted multi-word chips (`@"Read A"`, `!@"science fiction"`); detail hero +
  palette + Read/Resume split CTA + an Actions split menu (Like/Liked,
  Translate, Download for offline/Remove download, Add to collection) +
  chapter/volume list; AO3 hub (`Local | AO3 | Translations`
  contextual tabs in Read extended views) + session handoff status + search +
  work detail/import; translations page (provider prefs, job list with live SSE
  progress, cancel/retry, audit table). Fixed-page reader (`/read/open/:id`):
  `OffscreenCanvas` worker (`worker.js`, `worker_ring.js`, strict <150 MiB LRU
  bitmap ring, prefetch neighbors), modes single LTR/RTL, dual-page spread,
  continuous webtoon; zoom/pan; HUD arrows/scrubber/`[`/`]`; shared
  `reader_edge_pull.js` (pure state machine `IDLE|PULLING|ARMED|COMMITTING|CANCELLING`,
  deadzone 0..0.12, rubber-band, commit >=1.0, hysteresis 0.85, boundary
  resistance/cue, rAF damped spring; touch/pointer + wheel/trackpad with 220ms
  edge-arrival dwell; reduced-motion in-place crossfade; aria-live polite;
  backward pull lands at END of previous work (`?page=last` / `?pos=end`),
  forward at START). Reflowable novel reader: native DOM CSS multi-column
  pagination (measure once per resize/typography change; translate column track
  via wasm `readerPageTranslateX` + `readerPagesFromTrackWidth`), continuous
  scroll mode, preserve selection, TOC drawer, typography sheet, bookmarks,
  annotations/highlights, Original/Translated toggle, multi-volume chaining via
  neighbors + edge-pull. Reader caches chapters/pages/manifests via `ledger` and
  handles offline: when opening a novel, cache the current chapter + prefetch
  the immediate next/prev chapters into `ledger.cacheChapter`; on `api` offline
  / failed chapter fetch, read from `ledger.getChapter` and queue progress via
  `ledger.queueProgress('read', workId, payload)`; on reconnect the shell/app
  replays the queue silently. Fixed-page reader caches the manifest + fetched
  page blobs (`ledger.putPage`) for the visited pages; offline page turn uses
  cached blobs when present, else shows a calm inline notice.
  **Node-testable pure modules:** `readers/reader_edge_pull.js` (export the
  pure state-machine helpers: `createEdgePullState(opts)`, `startPull`,
  `movePull`, `endPull`, `invertDirection`/RTL handling, `isArmed`,
  `shouldCommit`, `applyHysteresis`, `mutedBoundaryCap`, `reducedMotionResult`
  — keep DOM wiring in `reader_host.js`/`manga.js`/`novel.js` so Node tests can
  import the state machine without a DOM) and `readers/worker_ring.js` (pure
  `createBitmapRing({ maxBytes })` with `put(key, {bytes})`, `get(key)`,
  `has(key)`, `evict`, `stats()`). Add `tests/web/reader_edge_pull.test.mjs` and
  `tests/web/worker_ring.test.mjs` using `node:test` + `node:assert/strict`
  (`node --test tests/web/*.test.mjs`); `check-all` runs them under the `js`
  gate. Import the modules in tests via relative path with `.js` extension;
  the modules must not touch `window`/`document` at import time.
- **Auth/settings** (`views_auth.js`, `views_settings.js`): `/setup` (username,
  password, confirm; first admin), `/login` (accessible labels, errors with
  `role=alert`, duplicate-submit guard), `/settings` (theme Dark/Light/Auto,
  password change, sign-out-all, active sessions list with revoke,
  API keys link), `/settings/api-keys` (create scoped key with one-time copy
  dialog, list prefix/scopes/last used, revoke), `/account` (profile summary,
  theme, sign out). Auth screens must render with shell chrome hidden; after
  login redirect to `ctx.query.get('next')` if internal path else `/watch/home`.
- **Admin** (`admin/*`): isolated sub-shell + Primary Tabs + "Back to Media";
  overview (health/version/git rev/uptime/storage/DB stats/active scans &
  jobs/sessions); libraries CRUD with path validation feedback, Scan One/Scan
  All + live SSE progress + cancel, read-only for declarative; users table,
  create/reset-password/edit-role/disable dialogs, per-library ACL checkbox
  matrix grouped by Watch/Read, session/API-key revocation; tasks (enable,
  interval, run now, cancel, run history); activity (paginated/filterable
  table); settings & branding (title/tagline/accent, search budget, hw
  transcode, metadata providers enable, translation defaults, AO3 settings,
  backup export/list/download/restore with confirm).
- **Translation/AO3 in the browser audit:** `qa-audit` starts tiny local mock
  servers (AO3 HTML + OpenAI-compatible `/chat/completions` + `/translate`) and
  runs the server with `security.allow_private_provider_endpoints: true`, then
  configures `ao3.base_url` and translation defaults/endpoint through
  `PUT /api/v1/admin/settings` (and `/read/translations/prefs`). Web views must
  therefore work against real endpoints with no hardcoded URLs; the reader's
  Original/Translated toggle appears when `GET /read/works/:id/chapters/:idx?
  lang=<target>&original=1` returns `translated: true` (+ `original_html`).
- **Visual/WCAG audit constraints (must hold on every core route):** zero
  console errors / CSP violations; `<html lang>`, `<title>`, viewport meta;
  visible `<main>` + `<h1>`; nav with >= 2 visible destinations when chrome is
  shown; no horizontal overflow at 320/360/640/768/1280/1600; dark vs light
  differ; primary text contrast >= 4.5:1 and UI/outline >= 3:1 in both themes;
  `:focus-visible` indicator; `/` focuses search; native `<dialog>` focus
  trap/restore; `prefers-reduced-motion`; offline chip appears on network
  loss (CDP offline) and recovers without toast spam; invalid route/id shows
  an actionable error state with Retry; no missing-image 404 noise; 200% text
  zoom (`html { font-size: 200% }`) no horizontal overflow.
- **Accessibility:** semantic `<button>`/`<a href>`/`<label>`/`<dialog>`/`<nav>`/
  `<main>`; accessible names on icon-only buttons; `aria-live` for async
  status; `aria-busy` while loading; headings hierarchy (`h1` → `h2`); skip link.
