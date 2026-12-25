# Vundabar — Visual, Reflow & WCAG 2.2 AA Audit (`scripts/visual-audit.mjs`)

Headless Chromium audit of the real `vundabar-server` (embedded Web Shell + WASM)
against the committed fixtures and two loopback mock providers. Zero npm
dependencies: Node 24 built-ins only (`fetch`, `WebSocket`, `node:http`,
`node:child_process`). Owned by **qa-audit** (`scripts/visual-audit.mjs`,
`scripts/lib/audit-*.mjs`, `tests/visual/audit.config.json`, this README).

## Run

```sh
# Full audit (builds WASM/server when stale, runs matrix + interactions):
nix develop -c node scripts/visual-audit.mjs

# Or via the quality gate:
nix develop -c bash scripts/check-all.sh
nix develop -c bash scripts/check-all.sh --only visual --verbose

# Fast iteration:
nix develop -c node scripts/visual-audit.mjs \
  --only-routes watch-home,read-open-epub,admin-overview \
  --viewports 1280x800,360x800 --themes dark --no-interactions
nix develop -c node scripts/visual-audit.mjs --only-interactions --no-screenshots
nix develop -c node scripts/visual-audit.mjs --list-routes
```

Exit codes: `0` pass · `1` audit failures (or a cargo/WASM compile error) ·
`2` SKIP only when the browser or toolchain/server cannot be launched at all
(Chromium missing, `cargo`/`wasm-bindgen`/`wasm-opt` missing for a needed
build, explicit `--server-bin` missing, external `--base-url` unhealthy, or
another audit holds the artifact lock). `check-all.sh` maps exit `2` from the
`visual` gate to SKIP (FAIL with `--strict`).

### Options

| Option | Meaning |
| --- | --- |
| `--base-url URL` | Audit an already-running local server instead of building/spawning. Must be fresh (`needs_setup`) or accept `admin` / `password123`; mocks are still started and configured through the admin API. `VUNDABAR_AUDIT_BASE_URL` is honoured by `check-all.sh`. |
| `--server-bin PATH` | Use an explicit `vundabar-server` binary (`$VUNDABAR_SERVER_BIN` also works). Skips the build. |
| `--build` | Force `cargo build -p vundabar-server` (and WASM when stale) before running. |
| `--only-routes LIST` | Comma-separated route ids / substrings. |
| `--viewports LIST` / `--themes LIST` | Restrict the matrix (e.g. `1280x800,360x800` / `dark`). |
| `--workers N` | Matrix worker pages (default 3; see “Connection budget”). |
| `--only-interactions` / `--no-interactions` | Run only the auth/interaction/offline phase, or skip it. |
| `--no-screenshots` | Skip PNG capture. |
| `--artifact-dir DIR` | Override `.nix-state/visual-audit` (use for deliberate parallel runs; default dir is lock-protected). |
| `--scan-timeout-ms N` | Development override for the fixture scan wait (default 60 s). |
| `--seed-only` | Auth + setup + seed only; prints discovered ids and exits (no browser). Useful when triaging API readiness. |
| `--keep-server` | Leave the server, Chromium and run dir running on exit (debug). |
| `--verbose` | Per-run pass lines, debug timing, command output. |

## How a run works

1. **Mocks** — two `node:http` servers on random loopback ports:
   - **AO3**: `GET /works/search` (2 results: `Mock AO3 Work` #12345 and
     `Second Mock Work` #67890; query must contain `mock` or be empty),
     `GET /works/<id>` (title/authors/fandoms/tags/summary/stats/chapter links),
     `GET /works/<id>/chapters/<n>` (`#chapters .userstuff` prose). Shapes match
     `docs/impl-contract.md` §3 and the `vundabar-ao3` scraper selectors.
   - **Translation**: OpenAI-compatible `POST /chat/completions` returning a
     deterministic `[translated] Mock translated chapter text (N chars).`
     paragraph, plus LibreTranslate `POST /translate`.
2. **Server** — when not `--base-url`: resolves `--server-bin` /
   `$VUNDABAR_SERVER_BIN` / `./result/bin/vundabar-server` / newest
   `server/target/{release,debug}/vundabar-server`; rebuilds WASM
   (`scripts/build-wasm.sh`) when its package is missing/stale and rebuilds
   `vundabar-server` via `cargo build --manifest-path server/Cargo.toml -p
   vundabar-server` when the binary is older than `web/` or server sources (or
   `--build`). A fresh per-run `env.yaml` points at the read-only fixture roots
   (`tests/fixtures/watch-library`, `read-library/manga`, `read-library/novels`)
   with `secure_cookies: false`, `allow_private_provider_endpoints: true`,
   `imperative_libraries: true`; state/cache/transcode live under a unique
   `/tmp/vundabar-visual-<pid>-<ts>/` dir, so concurrent runs never share
   server state. `/api/v1/health` is polled up to 20 s; startup crashes fail
   with the server log tail.
3. **Seed (API only, cookie + CSRF jar through the real surface)**:
   `/auth/status` → `/auth/setup` (fresh) or `/auth/login` (existing);
   `PUT /admin/settings` (AO3 base URL, translation defaults → mocks) +
   `PUT /read/translations/prefs`; scan the three fixture libraries and wait
   for `GET /admin/scans` (`done`, `errors == 0`); discover film/series/
   episode, CBZ/EPUB/series ids; watch progress (film 20 s/90 s, E01 400 s),
   favorite, read progress/bookmark/annotation/like; AO3 dummy handoff,
   search `Mock`, import `12345`; translation job for EPUB ch. 0 → waits for
   `completed` and verifies `?lang=pt-BR&original=1` returns
   `translated: true` + `[translated]` + `original_html`; collections
   (`Audit Watch Picks`, `Audit Read Picks`); API key `audit-seeded-key`;
   members `bob` (all 3 libraries) and `carol` (Watch only, for ACL isolation).
   Each step records a seed issue instead of aborting, so the browser audit can
   still report everything else; seed issues count as failures.
4. **Chromium** — `$CHROME_BIN` / `chromium` on PATH; headless new, CDP over
   WebSocket, `--disable-features=BackForwardCache` (deterministic single-tab
   full navigations: frozen bfcached documents would keep their SSE streams
   open and starve Chromium's six-connections-per-origin pool). nixpkgs
   Chromium is not setuid-root, so `--no-sandbox` is used automatically for
   `/nix/store` binaries / root / `VUNDABAR_AUDIT_NO_SANDBOX=1` (the other mode
   is retried if the first launch fails). Every matrix run is
   a real `Page.navigate` to the route URL with `Emulation.setDeviceMetricsOverride`
   and a `Page.addScriptToEvaluateOnNewDocument` bootstrap that pins
   `localStorage['vundabar.theme']` before app code runs (`initTheme()`).
5. **Auth screens** — `/setup` is audited at 1280×800 dark+light, 360×800,
   320×568 and 640×360 while the DB is still fresh; then the admin is created
   via HTTP. `/login` is audited at the same viewports/themes in a clean
   context, wrong credentials are submitted through the real form (expects an
   inline `role=alert`, same URL, only the expected 401), then the correct
   credentials are submitted through the form and must land on `/watch/home`.
6. **Route matrix** — each run: navigate → generic content settle
   (`#view-root` populated, no visible `.skeleton`/`.route-loading`) →
   route-specific readiness (title/text/cards/player metadata/reader content/
   AO3 results/translation job rows/admin rows) → in-page checks → route-specific
   checks → screenshot → keyboard `Tab` focus audit → browser error collection.
7. **Interactions** (each in its own browser context/page, closed afterwards):
   auth flow; `/` shortcut on watch/read home (focus `#global-search-input`;
   `/` inside the input types a slash and must not steal focus); native
   `<dialog>` trap/restore + API-key create → one-time token → revoke + admin
   add-library dialog; `/settings` theme radios; player back/scroll-restore and
   `Escape` exit; CBZ next/prev + `]`/`[`; novel `#reader-next` +
   Original/Translated toggle; AO3 hub interactive search + “Read locally” →
   reader; admin settings save, backup export, restore-confirm dialog Escape,
   `cache_cleanup` run row, task toggle round-trip; offline home + novel reader
   (chip/marker, cached page turn, queued `ledger.pendingProgress()`, reconnect
   → chip hidden, queue empty, server progress updated, ≤1 toast per
   transition); 200% text zoom reflow; `prefers-reduced-motion`; bob
   `/admin/overview` → `/watch/home` redirect; carol strict Read isolation +
   denied work.

## Matrix

Viewports (`tests/visual/audit.config.json`): `320x568` (WCAG reflow),
`360x800` (Compact), `640x360` (Compact height / Medium rail since width ≥ 600),
`768x1024` (Medium), `1280x800` & `1600x900` (Expanded).

| Viewport | Routes | Themes |
| --- | --- | --- |
| `1280x800` | all routes | dark + light |
| `360x800` | all routes | dark for all + light for core |
| `320x568` | all routes | dark for all + light for core |
| `640x360`, `768x1024`, `1600x900` | core routes | dark + light |

Core routes: `watch-home`, `watch-library`, `watch-item`, `watch-series`,
`watch-play`, `read-home`, `read-library-manga`, `read-work-epub`,
`read-open-cbz`, `read-open-epub`, `read-ao3`, `settings`, `settings-api-keys`,
`admin-overview`, `admin-libraries`, `admin-settings`.
`/setup` and `/login` are audited in the auth phase (5 viewport/theme combos
each) rather than the matrix.

## Checks per route run

Every matrix run records each check with a pass/fail detail in `summary.json`.

- **Browser errors** — zero `console.error`/`assert`, uncaught exceptions,
  CSP/security log entries, unexpected `dialog`, HTTP ≥400 responses (API,
  assets, images) and non-aborted `Network.loadingFailed`. `favicon.ico` 404 is
  ignored; expected 404s are allowed only for `/watch/item/999999` and the
  login-401/carol-403 flows. During CDP offline, browser network noise
  (`net::ERR_*`, “Failed to load resource”, `Failed to fetch`) is recorded as
  `offlineNoise` instead of failing; uncaught JS errors still fail.
- **Document/landmarks** — non-empty `<html lang>`, non-empty `<title>`,
  viewport meta with `width=device-width`, `#app-shell`, visible `<main>`,
  `#view-root` inside main, exactly one visible `<h1>` (hidden h1 allowed only
  on immersive routes; reader content h1s must be demoted), `data-immersive="true"`
  on `/watch/play/*` and `/read/open/*`, expected `html[data-theme]`.
- **Not blank / loading** — main text > 40 chars or ≥2 interactive elements;
  no visible `.skeleton`/`.route-loading` after settle.
- **Reflow** — `documentElement.scrollWidth` and `body.scrollWidth` ≤
  `innerWidth + 1`; failing runs list offending elements (ignoring elements
  inside scroll/hidden/clip/fixed containers).
- **Adaptive chrome** (non-immersive, non-auth, non-not-found): width ≥ 600 →
  visible app bar + visible rail (600–1023) or drawer (≥ 1024) + ≥ 4 visible
  `a[data-nav]`; width < 600 → visible `#nav-bar` with ≥ 3 links; width < 600 &
  height < 480 → bottom bar hidden, `#nav-drawer-button` visible with
  `aria-expanded`. `/watch/play/*`, `/read/open/*`, `/setup`, `/login` skip
  nav checks; not-found checks message + home link; auth checks form, labels,
  hidden chrome.
- **Contrast (WCAG 1.4.3 / 1.4.11)** — computed colors resolved by walking the
  ancestor chain and compositing `background-color` layers; text over a
  background image/gradient without an opaque surface above it is **excluded**
  and listed in `metrics.contrast.exclusions` (never guessed). Text needs ≥ 4.5:1
  (≥ 3:1 when computed ≥ 24 px, or ≥ 18.66 px bold); UI boundaries (input/select/
  textarea/outlined-button border vs surrounding surface, or own opaque fill vs
  parent when no border) need ≥ 3:1. Sampled categories when present: body text,
  visible h1, paragraph/muted text, filled/tonal/outlined buttons, nav links
  (normal + active), card titles, table cells, form labels, input text, inline
  links, alerts, UI boundaries. Body + heading are always checked.
- **Accessible names** — every visible `button`, `a[href]`, `[role=button]`
  has an accessible name (`aria-label`/`aria-labelledby`/text/title/img alt);
  every visible text-like form control has a bound `<label>` or aria label.
- **Images / CSP surface** — no visible `img` with `complete && naturalWidth===0`;
  no inline `<script>`; no subresource outside the page origin (`performance`
  resource entries; `data:`/`blob:` allowed).
- **Keyboard focus** (real CDP `Tab` keys) — first up to 5 stops: focus leaves
  the body, each stop matches `:focus-visible`, and has a visible indicator
  (outline ≥ 1 px with non-zero alpha, or a non-none `box-shadow`); stops inside
  `#main-content` must not be obscured by a fixed/sticky app bar or bottom bar.
- **Route-specific content** — see “Matrix/expectations” below; e.g. home
  shelves + cards + seeded titles, library cards + contextual tabs, detail CTA
  linking to the player/reader, search `#search-input` prefilled with `?q=` and
  ≥ 1 result card, collections/likes/history entries, player invariants
  (`#player-stage`, `video#video-el` without `controls`, `#player-timeline`
  slider, separate `#player-volume`, `#player-play`/`#player-back`, direct
  stream source, `readyState ≥ 1` + duration), CBZ reader (stage, visible canvas
  with non-zero bitmap, `Page N / M` indicator, next enabled), novel reader
  (chapter text + heading, indicator, next, translate toggle visible with
  `aria-pressed="false"` and no `[translated]` marker initially), AO3 hub
  (`data-authenticated="true"`, search input, result card + title), AO3 work
  detail (author/fandom/summary/chapters, `#ao3-import` resolving to the local
  reader, `#ao3-back`), translations (prefs form values, completed job row,
  audit rows), settings theme radios + API-keys/account links, API keys list +
  create trigger, admin tabs/back/rows across all six admin tabs, invalid item
  error alert + Retry + h1, not-found message + home link.
- **Theme pairs** — after the matrix, every route+viewport with both themes
  asserts dark vs light computed body/bg/color differ and (with screenshots)
  PNG hashes differ. `/watch/play/*` is exempt from the PNG-hash comparison
  because the player screenshot is the decoded video frame (identical in both
  themes); its theme differentiation is asserted through computed tokens/colors.

## Interactive flows (checks in `interactions` in summary.json)

- `auth`: `/setup` render (form, labeled fields, one visible h1, no chrome);
  `/login` render; wrong-password alert/URL/no JS errors; UI admin login →
  `/watch/home`; setup skipped when `--base-url` points at an initialized server.
- `shortcut`: `/` focuses `#global-search-input` on both homes; `/` typed in the
  input keeps focus and inserts the slash.
- `dialog`: `#api-key-create` → native `dialog[open]`, initial focus inside, 10
  `Tab` + 3 `Shift+Tab` stops stay inside, `Escape` closes and restores focus to
  the invoker; “Audit key” create → one-time `#api-key-secret` (`vnd_…`, not in
  the list) → Done → row appears → revoke confirm → row removed; admin
  `#admin-add-library` dialog trap/restore + labeled `#library-form` fields.
- `theme`: `/settings` Dark/Light/Auto radios update `html[data-theme]` +
  `localStorage['vundabar.theme']` (restored to dark).
- `player`: item → scroll → click `#watch-play`; video ready; `#player-play`
  starts playback (`currentTime > 0` / playing / ended); `#player-back` returns
  to `/watch/item/:id` and restores `scrollY` within 16 px; `Escape` also exits.
- `reader`: CBZ `#reader-next` `Page 1 / 3`→`2 / 3`, prev returns, `]`/`[`
  keyboard turns; novel `#reader-translate-toggle` swaps to `[translated]`
  (`aria-pressed=true`, label Translated) and back to original, `#reader-next`
  advances.
- `ao3`: hub session authenticated, type “Mock” + submit → results; workflow
  detail “Read locally” navigates to `/read/open/{local}` and renders the mock
  chapter.
- `admin`: settings save (no alert, URL unchanged, saved toast), backup export
  row with download + restore, restore confirm dialog Escape + focus restore;
  `cache_cleanup` run → new row in `#admin-task-runs`; toggle round-trip.
- `offline`: `/watch/home` CDP offline → `#offline-chip` visible + shell
  `.is-offline`/`data-offline`/`data-connection` marker, content retained, ≤1
  toast; reconnect → marker hidden, ≤1 additional toast. Novel reader offline
  (opened with `?pos=start` so an earlier phase's saved Chapter 2 progress does
  not make the check order-dependent) →
  `#reader-offline-chip` (or stage/shell marker), `#reader-next` turns from the
  cached chapter, `ledger.pendingProgress()` has ≥1 entry, no JS errors; online
  → marker hidden, queue empties, server-side progress changes, ≤1 toast.
- `zoom`: root `font-size: 200%` on 8 routes × {320×568, 768×1024, 1280×800} →
  computed root font size doubles and no horizontal overflow.
- `reduced-motion`: `Emulation.setEmulatedMedia` reduce on `/watch/home` +
  novel reader: `matchMedia` true; synthetic `.skeleton`/`.spinner` probes have
  no animation (or ≤ 0.01 s), `.btn` transition ≤ 0.01 s (baseline > 0.01 s),
  `scroll-behavior` not `smooth`; baseline detects normal-mode motion.
- `members`: bob (all libraries) sees catalog, no admin links, `/admin/overview`
  → `/watch/home` with no admin shell (only expected admin 403/404 tolerated);
  carol (Watch-only) sees Watch home, `/read/home` has zero read libraries via
  `GET /read/libraries`, no read titles/links and no error alerts, `/read/work/{epub}`
  shows an error state with Retry and no chapter text (expected 403/404).
- `member screenshots`: `member-bob--watch-home--1280x800--dark.png`,
  `member-carol--read-home--1280x800--dark.png`.

## Artifacts

`.nix-state/visual-audit/` (gitignored; override with `--artifact-dir`):

- `summary.json` — `generated_at`, `duration_ms`, `base_url`, `server_version`,
  `git_rev`, `browser`, `viewports`, `themes`, `totals {runs, matrixRuns,
  interactionRuns, checks, passed, failed, skipped}`, `failures [{kind, group,
  route, viewport, theme, check, detail}]`, `perf {timings {setupMs,
  browserLaunchMs, matrixMs, interactionsMs, reportMs, totalMs}, routeLoadMs
  {avg, min, max, byRouteViewport, slowest}, screenshots {count, bytes},
  matrix, interactions}`, `browser_info` (note: ring MiB/grid columns are not
  measured over CDP — see `tests/web/` + `scripts/bench.sh`), `matrix` and
  `interactions` per-run checks, `limits`, `screenshots`, `artifacts`.
- `<route>--<viewport>--<theme>.png` — viewport screenshots for every matrix
  run (unless `--no-screenshots`); auth screens are `setup--…`/`login--…`.
- `server.log`, `browser.log` — copies of the per-run server/Chromium logs
  (per-run state lives in `/tmp/vundabar-visual-<pid>-<ts>/` and is removed
  after the run).
- `.lock` — present only while a run holds the artifact directory.

## Connection budget & concurrency

Chromium allows 6 HTTP/1.1 connections per origin. Each app page keeps one SSE
stream (`/api/v1/events`); if it survives full-page navigations (bfcache), the
pool saturates and fetches hang. The server now serves the SPA document with
`Cache-Control: no-store` and `app.js` closes SSE on `pagehide`, so each
navigation releases its stream. The audit additionally closes the auth page
before the matrix, closes each interaction page after its group, and defaults
to 3 workers (≤3 SSE streams + headroom for 3 concurrent fetches). Concurrent
audit processes are separated by per-run temp state; the default artifact dir
is lock-protected — a second run exits `2` with the holder pid. Use
`--artifact-dir DIR` for a deliberate parallel run.

## Exclusions & known limitations

- Text over a background image/gradient with no opaque surface is excluded from
  contrast (recorded per run in `metrics.contrast.exclusions`); the design rule
  is opaque/scrim-backed text surfaces. Hero/media cards are sampled through
  their title leaf on the card/token surface.
- Offline is emulated with CDP `Network.emulateNetworkConditions` (the app’s
  `window offline`/SSE/health-probe path reacts to it); real Wi-Fi loss,
  bfcache restoration and IndexedDB quota eviction are not simulated.
- `prefers-reduced-motion` is checked via synthetic `.skeleton`/`.spinner`/`.btn`
  probes (deterministic even when no spinner is on screen) plus
  `scroll-behavior`; JS animations are expected to respect the media query.
- The fixed-page `OffscreenCanvas` worker ring (`< 150 MiB`) is not measured
  over CDP; it is covered by `tests/web/worker_ring.test.mjs` and the reader
  code constants. Likewise virtual-grid column math is unit-tested in
  `tests/web/`. The audit records DOM-observed canvas counts and route load
  timings only.
- Playback in the browser covers the fixture’s DirectPlay MP4 path (plus
  error/invalid id and back/scroll/Escape). MKV/HLS/remux/MSE tiers and
  subtitle/track switching are covered by Rust/JS tests and manual checks.
- `--base-url` points at a local server (loopback mocks must be reachable);
  the audit expects either a fresh DB or `admin`/`password123`, and it mutates
  state (users, libraries fallback, collections, progress, AO3 import,
  translations) — do not point it at a production server.
- Screen-reader trees, colour-blind simulation, real-device zoom and
  cross-browser engines (Firefox/WebKit) are out of scope; the target is the
  pinned Chromium in `nix develop`.
- The audit never writes inside library roots; server state/cache live in the
  per-run `/tmp` dir and fixtures are read-only.

## Adding a route or interaction

- Add the route to `tests/visual/audit.config.json` (`id`, `path`, `kind`,
  `core`, `space`, optional `expect404`), a readiness expression in
  `scripts/lib/audit-expectations.mjs::routeReady`/`readinessFor`, and
  route-specific assertions in `routeChecks`. Token placeholders in `path`
  (`{{film}}`, `{{watchLib}}`, `{{cbz}}`, …) resolve from seeded ids in
  `resolveRoutePath`.
- Interactive flows live in `audit-interactions.mjs` (page-local UI) and
  `audit-resilience.mjs` (offline/zoom/reduced-motion/member ACL). Keep every
  file `< 800 LOC` (`scripts/check-modularity.sh`).
