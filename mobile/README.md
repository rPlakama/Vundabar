# Vundabar Mobile Client

Native Android client (Kotlin 2.4, Jetpack Compose, Material 3 Expressive) for Vundabar — phones, tablets, and **Google TV / Android TV (Leanback)** — maintaining near 1:1 feature parity with the Web Shell (`/web`) over the shared `/api/v1/*` HTTP/JSON + SSE API and `vundabar-types` wire DTOs. Runnable on Linux via Waydroid (see [Waydroid testing](../docs/waydroid.md)).

This is a clean-room implementation: only build configuration (`deps.json`, Gradle build files, `package.nix`, wrapper, `compose-stability.conf`) follows the verified offline Nix/Gradle pipeline; all Kotlin, resources, Compose UI and tests are Vundabar's own.

## Verified build & test commands

From the repository root on `x86_64-linux`:

```sh
# Reproducible offline debug APK (Hilt/KSP + Compose + Media3 + Rust/NDK player; Nix sandbox, no network)
nix build .#mobile

# R8-minified unsigned release APK (signing material never enters the Nix store)
nix build .#mobile-release

# Publish artifacts into ./releases with .sha256 (+ --push commits/pushes to moontier master)
nix run .#publish-mobile
nix run .#publish-mobile-release          # signs with VUNDABAR_RELEASE_* env vars

# JVM unit tests + local debug APK in the pinned dev shell
nix develop -c bash -c 'cd mobile && gradle :app:testDebugUnitTest :app:assembleDebug'
```

Release signing (never committed, never in `/nix/store`): `VUNDABAR_RELEASE_STORE_FILE`, `VUNDABAR_RELEASE_STORE_PASSWORD`, `VUNDABAR_RELEASE_KEY_ALIAS`, optional `VUNDABAR_RELEASE_KEY_PASSWORD`. Without them `assembleRelease` emits `app-release-unsigned.apk`; `publish-mobile-release` signs with SDK `apksigner` and refuses to publish an unsigned "release". Debug builds keep the debug signing config only.

`mobile/deps.json` is the pinned Gradle dependency lockfile consumed by `pkgs.gradle_9.fetchDeps` through the nixpkgs mitm-cache. It carries the reference build's verified artifact set plus Media3 1.8.0 (`media3-exoplayer`, `media3-exoplayer-hls`, `media3-ui`, `media3-session` + transitives including `androidx.media:media:1.7.0`), JUnit 4.13.2/hamcrest, and `androidx.fragment:fragment:1.5.4` (pinned explicitly because Hilt 2.59.2 declares fragment 1.5.1, which is not in the cache). The FOD keeps the derivation name `luthesca-mobile-deps` on purpose so its content-addressed output path stays stable; the app packages are `vundabar-mobile-0.2.0` / `vundabar-mobile-release-0.2.0`. Because the Gradle dependency set is fixed offline, Room, WorkManager and Paging 3 are intentionally not used (see Divergences).

### Native player round (current)

The Android player is now **Media3 Jetpack media layer + in-house Rust/NDK engine**:
Media3 supplies `Player`/`SimpleBasePlayer`, `MediaSessionService`/`MediaSession`,
the media notification and `PlayerView`; `mobile/rust-core` is the only decoder /
output / queue backend (no FFmpeg dependency). See
[`docs/android-native-player.md`](../docs/android-native-player.md) for the full
architecture, JNI contract and risks.

| Check | Command | Result |
| :--- | :--- | :--- |
| Rust host tests | `cargo test` in `mobile/rust-core` | **120 passed / 0 failed** (run 5×) |
| Rust Android libs | `nix build .#mobile-rust-core` | **SUCCESS** — four ABI `libvundabar_mobile_core.so`, `nativeQueueCommand` exported |
| Android JVM tests | `gradle :app:testDebugUnitTest` (dev shell, `.nix-state/gradle`) | **511 tests / 47 classes / 0 failures** (listen.playback 146, watch.player 79) |
| Debug/release APK (local Gradle) | `:app:assembleDebug` / `:app:assembleRelease` | **BUILD SUCCESSFUL**; release R8 + lintVital passed |
| Nix Android tests | `nix build .#mobile-tests` | **SUCCESS** (offline Gradle, sandbox) |
| Nix debug APK | `nix build .#mobile` | **SUCCESS** — APK ships all four `libvundabar_mobile_core.so` ABIs + Media3 session classes |
| Nix release APK | `nix build .#mobile-release` | **SUCCESS** (unsigned R8/lintVital; signing/publish unchanged) |
| Modularity | `bash scripts/check-modularity.sh --quiet` | **PASS** (0 failures; largest Rust 774 LOC, largest Kotlin 787 LOC) |

Listen server backend: scanner + `/api/v1/listen/*` + Range streaming + Subsonic
subset + `space=listen` search; `vundabar-server --lib` 333 tests, Listen module
35 tests, `vundabar-types` 34, `vundabar-probe` 32; `check-modularity.sh` PASS.

Known limitations/risks for this round are tracked at the end of
`docs/android-native-player.md`: real-device codec/AAudio/MediaSession/notification
smoke, no M4A/AAC scanning, no Listen collections/playlists. The pre-existing
Rust `cargo fmt` baseline was cleaned up in the same round (`audio` and
`translation_resolver` split into <800 LOC modules), and the Rust fmt/clippy/test
and repo modularity gates are green.

### Earlier UI round snapshot (2026-12-27, before native player)

| Check | Command | Result |
| :--- | :--- | :--- |
| JVM unit tests | `gradle :app:testDebugUnitTest` (jdk17, Gradle 9.8.0) | **189 tests, 0 failures** (19 test classes incl. `TvSupportTest`, `PlayerSubtitleSelectionTest`, `TopNavigationTest`, `NovelReaderPrefsTest`) |
| Debug APK (local Gradle) | `gradle :app:assembleDebug` | **BUILD SUCCESSFUL** — `app/build/outputs/apk/debug/app-debug.apk` (25,038,664 bytes) |
| Release APK (Nix, R8, signed) | `nix build .#mobile-release` + `nix run .#publish-mobile-release` | **SUCCESS** — signed universal release APK `release/vundabar-0.2.0-mobile-release.apk` (6,375,129 bytes; `dev.vundabar.mobile`, versionCode 20 / versionName 0.2.0; APK Signature Scheme v2 + v3) |
| APK manifest/banner check | `aapt2 dump badging app-debug.apk` | package `dev.vundabar.mobile.debug`; `launchable-activity` **and** `leanback-launchable-activity` = `dev.vundabar.mobile.MainActivity`; both `application` and `leanback-launchable-activity` carry `banner='res/drawable-xhdpi-v4/tv_banner.png'`; `uses-feature-not-required` = leanback, touchscreen, gamepad |
| Offline Nix debug APK | `nix build .#mobile` (validated via `path:` clean-source copy of the final tree) | **SUCCESS** — exit 0; 24,441,730-byte APK at `/nix/store/2526r8lr7azbj19wl33rrky479mrwsvl-vundabar-mobile-0.1.0/vundabar-mobile.apk`; offline Gradle 48 tasks, 1m55s; same FOD reused (no new dependencies) — see Nix note below |
| Offline Nix release APK | `nix build .#mobile-release` + `publish-mobile-release` | **SUCCESS** — R8/lintVital/packageRelease ran offline with the pinned Gradle cache; signed artifact published as `release/vundabar-0.2.0-mobile-release.apk` (see `release/README.md`) |
| Modularity gate | `bash scripts/check-modularity.sh --quiet` | **PASS** (0 failures, 0 warnings; largest `.kt` 773 LOC; `ReadDetailScreens` 699 + `ReadDetailActions` 152; reader HUD/image modules all <800) |

Nix build status: **passing (this round)** — `nix build path:/tmp/vb-mobile-flake2#mobile --no-link --print-build-logs` (exit 0) against a clean source-only copy of the final working tree (all tracked + new files, no `.git`/build dirs). The existing `luthesca-mobile-deps` FOD was reused unchanged: this round introduced **no new Gradle dependencies** (only existing Compose/foundation/UI APIs; `deps.json`, `libs.versions.toml` and `app/build.gradle.kts` untouched), so no new artifacts had to be fetched. Gradle compiled the whole app offline inside the sandbox (48 tasks, `BUILD SUCCESSFUL`, 1m55s) and installed `$out/vundabar-mobile.apk` (24,441,730 bytes). `aapt2 dump badging` on that Nix-built APK confirms the Leanback activity and `tv_banner` resource; once the working tree is committed, `nix build .#mobile` from the repo flake reuses the same FOD and produces the same result.

## Design & size review (Material 3, this round)

Scope: reviewed every screen/component against the M3 type scale (body 14–16sp, label 12–14sp, title 16–22sp, headline 24–32sp; display only for hero moments), Android 48dp touch targets, component heights (NavigationBar 80dp, NavigationRail 80dp, drawer 360dp, buttons 40–48dp, list rows ≥56–72dp), the 8dp spacing rhythm and the 4/8/12/16/28dp shape scale.

**Rendering honesty:** no Android emulator, physical device, or Waydroid session was available in this environment, so the changes below were **not visually rendered or screenshot-verified**. They are verified by code/dimension review, `:app:assembleDebug`, JVM tests and `aapt2 dump badging` only; a real-device/Waydroid visual pass (360×800 phone, 640×360 compact-height landscape, 800×1280 tablet, 960×540 TV) is still required.

| Area | Before | After |
| :--- | :--- | :--- |
| Poster-card favourite/like overlay (`Cards.kt`) | 34dp `IconButton` (below the 48dp minimum) | `OverlayActionButton`: 48dp target with a 30dp tonal visual circle + TV focus ring |
| Novel reader HUD (`NovelReaderScreen`) | TOC/Bookmark/Translate 40dp, Add-bookmark 36dp; page counter crowded the bottom pill; page body padding (84+104dp) was smaller than the chrome, risking text under the HUD | 48dp icon targets; page counter moved into the top title pill; HUD pill centered; geometry/content insets rebalanced (`height − 212dp`, chrome 88dp top / 124dp bottom); render helpers split into `NovelPageRender.kt` |
| Section headers (`States.kt`) | `titleLarge` 22sp — nearly the page heading size | `titleMedium` 16sp semibold (20sp on TV); `PageHeading` stays the single `headlineSmall` 24sp (32sp on TV) page heading |
| Empty / Error states | 32dp padding | 24dp padding (fits compact-height viewports) |
| Search filter chips (`@Library`/`@tag`, `!@Library`/`!@tag`, multi-word names quoted as `@"..."` / `!@"..."`) | Single `Row` (overflowed/clipped with several `@tag`/`!@tag` chips) | `FlowRow` wraps chips; label formatting shared with `SearchQueryParser.formatTag` |
| Detail action rows (Watch/Read) | Fixed `Row` with `weight(1f)` primary button; long "Resume · …" labels / 200% font clipped siblings | `FlowRow` wraps buttons without truncating labels; 18dp button icons |
| Watch/Read libraries grid | `Adaptive(180dp)` → one oversized column on 360dp phones | `Adaptive(150dp)` → 2 columns on 360dp (4–5 on tablets; 4 on TV 960dp) |
| Detail heroes | Fixed 232dp at every height | 168dp on compact-height (<480dp, e.g. 640×360 landscape), 232dp otherwise |
| Navigation drawer | Permanent drawer 280dp | 360dp (M3 drawer width; used only ≥1024dp wide — phones keep NavigationBar, tablets/TV-960dp keep NavigationRail) |
| Wide windows (tablets/TV) | Settings/lists/search/AO3/translations/detail stretched full width | `WideContent` caps single-column content: Settings 840dp; Search/AO3/Translations/detail/lists 960dp, centered; grids/shelves use full width with more columns/cards |
| Compact navigation trigger | `MoreVert` (same icon as overflow) | `Menu` for the compact-height drawer; `MoreVert` reserved for overflow |
| Detail "Series" cards, collection rows, AO3 result rows, TOC rows, track rows | raw `Surface + clickable` | shared `FocusableSurface` (button role, 48dp+ rows, TV focus ring) |

Verified in code: M3 NavigationBar 80dp / NavigationRail 80dp defaults, 48dp icon buttons and minimum touch targets, `PrimaryActionButton` on Connect 48dp, switch rows 48dp, `ListThumbRow` 112dp (64×92 poster + padding), poster cards ≥204dp tall, `VundabarShapes` 4/8/12/16/28dp.

## Google TV / Leanback & Waydroid

- **Manifest** (`app/src/main/AndroidManifest.xml`): `uses-feature android.software.leanback required=false`, `android.hardware.touchscreen required=false`, optional `android.hardware.gamepad required=false`; `android:banner="@drawable/tv_banner"` on both `<application>` and `.MainActivity` (so the Leanback launcher row itself carries the banner); `android:resizeableActivity="true"`; `.MainActivity` keeps `MAIN`+`LAUNCHER` and adds a second `MAIN`+`LEANBACK_LAUNCHER` filter. No forced `screenOrientation`.
- **Banner**: `res/drawable-xhdpi/tv_banner.png` — 640×360px (320×180dp @xhdpi) brand banner: "Ink" background, primary rounded square with "V", "Vundabar" wordmark and "Watch & Read" tagline.
- **TV / 10-foot detection** (`ui/theme/TvSupport.kt`, provided via `LocalIsTelevision`): `isTelevisionMode` = `UI_MODE_TYPE_TELEVISION` **or** `PackageManager.FEATURE_LEANBACK`; plus `isTelevisionViewport` (900–1080dp × 480–620dp) so TV sessions that use a non-Leanback Waydroid image (TV default 1920×1080 @ 320dpi → **960×540dp**) still get 10-foot sizing. Phones (360–411dp), 800×1280 tablets and 1280×720 desktop windows are not affected.
- **TV scale** (`tvTypography`): body 14–18sp, label 12–15sp, title 17–26sp, headings 32–36sp. Cards: 160dp poster cards (phone 136dp), 220dp library tiles (phone 200dp), 190dp collection cards (phone 180dp); grids `Adaptive(160dp)` on TV (phone 140dp), libraries `Adaptive(190dp)` (phone 150dp). At 960×540dp the shell uses an 80dp NavigationRail + 880dp content; at ≥1024dp it uses the 360dp permanent drawer; compact-height (<480dp) uses the modal drawer.
- **Focus visibility**: universal double-ring focus/corner highlight (`Modifier.focusHighlight` + `FocusHighlightIndication` on `LocalIndication`, 2.5dp `primary` ring + 4.5dp `surface` contrast halo) draws on every D-pad/keyboard-focused surface — including standard M3 buttons, icon buttons, split buttons, filter chips, tabs, navigation items, player timeline scrubber, and cards — without shifting layout or appearing on touch taps.
- **D-pad / remote mapping** (`ui/tv/TvKeyMapper.kt` pure + `TvKeyEvents.kt` Compose bridge; 16 JVM tests):
  - *Player*: while the player surface holds focus — LEFT/RIGHT seek ∓10s, CENTER/Enter toggles play/pause, UP/DOWN moves focus to the on-screen controls (which keep native activation); Back exits via `BackHandler` and forces a progress flush. Track picker requests initial focus on the first audio row (or "Off").
  - *Manga viewer*: LEFT/RIGHT turn pages (RTL inverts), CENTER advances; at the first/last page it chains to the previous/next chapter or volume; Webtoon mode uses UP/DOWN to scroll a viewport and chains at the ends.
  - *Novel reader*: paged mode LEFT/RIGHT/CENTER turn pages; scroll mode UP/DOWN scrolls; boundaries chain chapters/works; TOC and bookmark sheets request focus on their first row and the root ignores keys while a sheet is open; Back closes the sheet or exits.
  - List/grid scrolling relies on Compose's native focus traversal (focused items scroll into view).
- **Package / component naming**: debug applicationId is `dev.vundabar.mobile.debug`, release is `dev.vundabar.mobile`; the Activity class is always `dev.vundabar.mobile.MainActivity`. Explicit component: `<applicationId>/dev.vundabar.mobile.MainActivity` (e.g. `dev.vundabar.mobile.debug/dev.vundabar.mobile.MainActivity`). Implicit Leanback launch: `am start -a android.intent.action.MAIN -c android.intent.category.LEANBACK_LAUNCHER -p <pkg>` resolves through the manifest filter (verified by `aapt2 dump badging` on the debug APK: both `launchable-activity` and `leanback-launchable-activity` list `dev.vundabar.mobile.MainActivity`).
- **Waydroid**: see [Waydroid testing](../docs/waydroid.md) for the mobile/Google TV runners, APK auto-detection, TV logical viewport (1920×1080 @ 320dpi = 960×540dp) and cleartext LAN setup. D-pad expectations above are designed for that viewport but **not yet exercised on a running Waydroid session**.
- **TV limitations**: text entry (search, server address, AO3 cookie paste, API keys, forms) needs a hardware keyboard or a usable on-screen IME on the TV; D-pad focus inside bottom sheets is best-effort; there is no Leanback home-channel/recommendations integration (single activity); release APK/R8 not built.

## Module layout

```text
mobile/
├── app/
│   ├── build.gradle.kts            # AGP 9.5.3, Kotlin 2.4.21, Hilt 2.59.2, KSP 2.3.4, Media3 1.8.0
│   ├── proguard-rules.pro          # R8 keeps for DTOs/API/serialization/JobService
│   └── src/
│       ├── main/AndroidManifest.xml
│       ├── main/res/               # Material theme (platform NoActionBar parent), strings, tv_banner.png (640×360),
│       │                           # network_security_config (LAN HTTP allowed; AO3 HTTPS-only), launcher icon
│       ├── main/java/dev/vundabar/mobile/
│       │   ├── VundabarApp.kt      # @HiltAndroidApp + Coil 3 ImageLoader install
│       │   ├── MainActivity.kt     # single-activity edge-to-edge entry
│       │   ├── core/
│       │   │   ├── auth/           # ServerCredentials, CredentialCodec, ServerOrigin,
│       │   │   │                   # AndroidKeystoreCipher (AES-256-GCM), ServerCredentialsStore
│       │   │   ├── di/             # NetworkModule (OkHttp/Retrofit/API), AppModule
│       │   │   ├── image/          # ImagePipeline (Coil 3 + shared OkHttp + artwork URL resolution)
│       │   │   ├── network/        # VundabarApi (Retrofit), ApiError/ApiResult, AuthHeaders,
│       │   │   │                   # BaseUrlInterceptor, AuthInterceptor, CookieCapture, SseFrameParser,
│       │   │   │                   # EventStreamClient, ConnectivityMonitor, PagedUiState
│       │   │   │   └── dto/        # CoreDtos, WatchDtos, ReadDtos, SearchDtos, EventDtos, PaletteDtos
│       │   │   └── sync/           # SyncModels/ProgressReconciler/QueuedProgressCodec, OfflineDatabase
│       │   │                       # (SQLite WAL), OfflineStore (downloads + cache), ProgressSyncManager,
│       │   │                       # ProgressSyncJobService (JobScheduler)
│       │   ├── feature/
│       │   │   ├── connect/        # Connect / first-run setup / login / API-key flow
│       │   │   ├── settings/       # Appearance, sync, downloads, API keys, sessions, password, sign-out
│       │   │   ├── watch/          # Home, library index/grid, item detail, series, lists, view models
│       │   │   │   └── player/     # PlayerViewModel, PlayerMediaFactory, PlayerScreen,
│       │   │   │                   # WatchMedia3Player/PlayerMediaSession (Media3 + Rust engine),
│       │   │   │                   # PlayerFallbackExo (fallback only when native lib is absent)
│       │   │   ├── read/           # Home, library, work detail (Resume + Actions split), series,
│       │   │   │                   # lists, view models, ReadDetailActions
│       │   │   ├── reader/         # ReaderViewModel, ReaderHostScreen
│       │   │   │   ├── shared/     # ChapterEdgePullState (pure), ChapterEdgePullController,
│       │   │   │   │               # ChapterEdgeNestedScroll, StretchyChapterEdgeOverlay, ReducedMotion,
│       │   │   │   │               # ReaderHud (shared floating-pill tokens/pill/icon/bar)
│       │   │   │   ├── manga/      # MangaReaderScreen (pager/RTL/Webtoon/zoom/offline pages),
│       │   │   │   │               # MangaReaderHud (floating pill + Reading layout sheet), MangaHudLogic (pure)
│       │   │   │   └── novel/      # NovelBlocks, ChapterHtmlParser, NovelPaginator, NovelReaderScreen,
│       │   │   │                   # NovelLayout (shared geometry), NovelPageRender (page/scroll render, TOC row),
│       │   │   │                   # NovelImageView (full-page/inline illustrations), NovelReaderHud,
│       │   │   │                   # NovelHudLogic (pure)
│       │   │   ├── listen/        # Listen home/catalog/detail/likes/history/now playing; playback/
│       │   │   │                   # ListenPlaybackController, ListenMedia3Player, MediaSessionService
│       │   │   ├── search/         # Shared Watch/Read hybrid search: @Library/@tag + !@Library/!@tag
│       │   │   │                   # chips, @AO3 (Read), quoted multi-word names
│       │   │   ├── ao3/            # AO3 hub (cookie handoff, status, search), work detail/import
│       │   │   └── translations/   # Provider prefs (write-only key), job queue, cancel/retry, audit
│       │   └── ui/
│       │       ├── tv/             # TvKeyMapper (pure D-pad → player/reader actions), TvKeyEvents
│       │       ├── theme/          # VundabarTheme, AppearanceStore, server Palette→ColorScheme,
│       │       │                   # material-kolor cover scopes, resting dark/light + AMOLED,
│       │       │                   # TvSupport (Leanback/uiMode/960×540dp detection + 10-foot type)
│       │       ├── components/     # Artwork, cards, shelves, states, page heading, collection picker, format,
│       │       │                   # Focus (FocusableSurface, OverlayActionButton), WideContent
│       │       ├── navigation/     # Routes, destinations, space mapping, server-route mapping
│       │       └── shell/          # AppViewModel, AppShell (adaptive chrome), AppChrome, AppNavigation
│       └── test/java/dev/vundabar/mobile/   # pure-JVM unit tests (see Tests)
├── rust-core/                      # in-house Rust/NDK player: streaming source, demux, codec/AAudio,
│                                   # queue, sync, JNI bridge; built for 4 Android ABIs by Nix
├── deps.json                       # pinned Gradle dependency lockfile for offline Nix builds
├── package.nix                     # mobile / mobile-release / depsCache / devShellInputs / mkPublishApp
├── compose-stability.conf          # DTO/auth/sync/reader/theme packages marked stable for Compose
├── gradle/libs.versions.toml       # shared dependency catalog
├── build.gradle.kts, settings.gradle.kts, gradle.properties, gradlew, gradle/wrapper/
└── README.md
```

## Architecture

- **DI / state:** Hilt (`@HiltAndroidApp`, `@AndroidEntryPoint`, `@HiltViewModel`, `@Singleton` modules). ViewModels expose `StateFlow` UI state collected with `collectAsStateWithLifecycle`; screen state is immutable and Compose-stable.
- **API client:** Retrofit + OkHttp + `kotlinx.serialization`; snake_case DTOs mirror `server/crates/vundabar-types/src/*.rs` (all auth, libraries/collections, watch, read including AO3/translation/identify, search, SSE event and palette shapes). `BaseUrlInterceptor` rewrites the placeholder origin to the user-configured server (preserving any path prefix), so changing servers never rebuilds Retrofit. `AuthInterceptor` attaches `Cookie: vundabar_session=…` + `X-CSRF-Token` on mutations (cookie mode) or `Authorization: Bearer vnd_…` (API-key mode) **only to the configured origin**, captures rotated `Set-Cookie` tokens, and never logs headers/bodies (HTTP logging is `BASIC`, disabled in release).
- **SSE / offline state:** `EventStreamClient` keeps a long-lived `GET /api/v1/events` stream with a cancellable call and 1s→30s exponential reconnect; `SseFrameParser` handles multi-line data, comments, CRLF and ignores unknown event types. `ConnectivityMonitor` drives the calm offline chip, the scan HUD (`scan_progress`), and a 5s `GET /api/v1/health` probe while disconnected; the offline→online edge flushes queued progress.
- **Credentials:** `ServerCredentials` (base URL, mode, session token, CSRF token, API key, account summary) is serialized by `CredentialCodec` and encrypted with an Android Keystore AES-256-GCM key (random IV per write) before SharedPreferences persistence. Secrets never appear in `toString()`, `redactedSummary()`, logs or crash text; unreadable/invalidated blobs are discarded so the user simply reconnects. API keys are write-only: the create response token is shown once in a copy dialog and never persisted.
- **Theming:** `VundabarTheme` wraps `MaterialExpressiveTheme(motionScheme = MotionScheme.expressive())` with Vundabar dark/light resting palettes and optional AMOLED black. Detail/hero/reader/player surfaces are wrapped in `CoverThemeScope`, which maps the server's full HCT `PaletteSchemeDto` (dark + light role sets, exact Web parity) or expands `palette_seed` locally via `material-kolor` (`PaletteStyle.Expressive`) and falls back to the brand accent from `/meta` (`branding.accent`).
- **Images:** Coil 3 with the shared authenticated OkHttp client, memory/disk cache and size-aware downsampling (`AsyncImage` in bounded grid cells). Artwork URLs are resolved against the configured origin; foreign absolute URLs never receive credentials. Artwork-less items render a tonal monogram fallback (no 404 image requests).
- **Offline store:** platform SQLite (`SQLiteOpenHelper`, WAL enabled) tables for the pending-progress queue (latest per space+entry), cached work/manifest/chapter payloads, downloaded work metadata, and page-file index; fixed-page images live under `filesDir/offline/pages/<workId>/<page>.page`. All DB/file work runs on `Dispatchers.IO`.

## Feature parity checklist (W6-M1 … W6-M5 vs `/web`)

### W6-M1 — Gradle scaffold, offline Nix APK packaging, core architecture
- [x] Gradle scaffold (`app/build.gradle.kts`, root build, settings, `gradle.properties`, wrapper, `libs.versions.toml`, `compose-stability.conf`, `proguard-rules.pro`) pinned to the verified toolchain (AGP 9.5.3, Kotlin 2.4.21, KSP 2.3.4, Hilt 2.59.2, Compose BOM 2025.06.01, M3 Expressive 1.4.0-alpha16).
- [x] `mobile/package.nix` exporting `mobile`, `mobile-release`, `devShellInputs`, `androidHome`, `mkPublishApp`, `depsCache`; offline mitm-cache dependency FOD from `deps.json`.
- [x] Hilt DI (`core/di/*`, `@HiltViewModel` screens), app scope, JobService injection.
- [x] Retrofit/OkHttp API client for all `/api/v1/*` routes in `docs/impl-contract.md`: auth (status/setup/login/logout/me/password/sign-out-all/sessions/API keys), collections, search, watch (home/libraries/items/facets/item/series/progress/played/favorite/likes/history/continue/playback-info/trickplay/session cleanup), read (home/libraries/works/facets/work/series/neighbors/pages/chapter/progress/like/likes/history/continue/bookmarks/annotations/AO3/session/search/work/import/translation prefs/jobs/cancel/retry/audit/identify).
- [x] SSE `/api/v1/events` with reconnect + health probe + offline state; unknown event types ignored.
- [x] Encrypted `ServerCredentialsStore` (Android Keystore AES-256-GCM), cookie session + CSRF + Bearer API key, pinned origin, secret redaction; unit tests for codec/redaction/origin/interceptors.
- [x] `compose-stability.conf` + `@Immutable` state models / immutable DTO usage; no mutable state in DTOs.
- [x] `rust-core/` now contains the production player engine (streaming source/demux/AMediaCodec/AAudio/queue/JNI), built per-ABI by `nix build .#mobile-rust-core` and packaged into debug/release APKs.
- [x] Release R8 APK: `nix build .#mobile-release` produces the R8-minified, resource-shrunk universal APK (3.45 MB) — published signed for 0.0.4 as `release/vundabar-0.0.4-mobile-release.apk`.
- [x] `publish-mobile-release` signing flow exercised for 0.0.4 with the local release keystore under `.nix-state/release/` (gitignored, never committed or copied into `/nix/store`); `VUNDABAR_RELEASE_*` lives in `.nix-state/release/release.env`. Unsigned builds still cannot install (`INSTALL_PARSE_FAILED_NO_CERTIFICATES`), and the unsigned `-unsigned.apk` artifact is no longer published.

### W6-M2 — M3 adaptive shell, space switcher, dynamic cover theming, shared screens
- [x] Adaptive chrome: `NavigationBar` (compact), `NavigationRail` (medium), `PermanentNavigationDrawer` (expanded); compact-height (<480dp) uses `ModalNavigationDrawer` for destinations. 5 global destinations in Web order: Home, Libraries, Collections, Likes, History.
- [x] Read extended destinations: AO3 Hub and Translations (rail/drawer + overflow menu).
- [x] Top-level Watch/Read Space Switcher pill row in the top bar; spaces stay isolated and restore each space's last route (or Home).
- [x] Cover-derived dynamic HCT palettes via server `PaletteSchemeDto` mapping and `material-kolor` seed expansion; brand accent from `/meta`; dark/light/auto + AMOLED appearance prefs persisted.
- [x] `>= 48dp` touch targets (icon buttons/default M3 sizing); tonal surfaces, zero glass/blur/glow; `prefers-reduced-motion` equivalent (system animator scale) honoured by the edge-pull overlay.
- [x] Coil 3 downsampled thumbnail cache over the authenticated client (`core/image/*`).
- [x] Shared Connect/Setup/Login/API-key screen, Settings (appearance, account, offline queue + sync now, downloads, API keys, active sessions, password change, sign-out, switch server), offline chip, scan HUD, loading/empty/error+Retry states.

### W6-M3 — Watch Space & Media3/ExoPlayer player
- [x] Isolated Watch Home: Library tiles, Continue Watching, Next Up, Recently Added shelves.
- [x] Watch library index + library grid with sort chips/order, unwatched filter, genre/year facet chips, keyset pagination with automatic load-more and retry footer.
- [x] Film/episode detail: dynamic HCT hero, progress bar, Play/Resume (resume from saved position), Like/Favorite, Mark watched, add to collection (pick existing or create), next episode, chapters list, cast & crew, series link, collections chips.
- [x] Series detail: dynamic hero, Next Up, season chips, episode rows with progress, similar titles, add to collection.
- [x] Watch Likes, History, Collections, Collection detail (route-aware entries, remove, create/delete collection).
- [x] Media3/ExoPlayer fallback playback: Direct HTTP Range (`direct_play`) and HLS (remux/transcode via `media3-exoplayer-hls`, MIME `application/x-mpegURL`), authenticated data source (cookie/Bearer), audio track picker renegotiates `/playback-info` preserving position, side-loaded WebVTT subtitles from `subtitle_tracks` with Off, chapter label + next-chapter seek, Skip Intro pill from intro/recap segments, ±10s, timeline scrubber, play/pause, replay/next episode on completion, HLS session cleanup.
- [x] Native player path (Media3 layer + Rust engine): `WatchMedia3Player` (`SimpleBasePlayer`) + `PlayerView` + Media3 `MediaSession`; native engine handles demux/decode/AAudio/video surface; fallback stays ExoPlayer when the native library is absent.
- [x] Listen: native audio queue engine + Media3 `MediaSessionService`/`MediaSession` + default media notification, audio focus/ducking/noisy/wake lock, full Listen M3 UI and progress/like/history wiring; See `docs/android-native-player.md`.
- [x] Progress sync throttled (~5s while playing, forced on pause/exit/end) through `ProgressSyncManager`; offline playback progress queues and reconciles.
- [x] Trickplay manifest parser (`TrickplayManifestDto.previewFor`, unit-tested); timeline hover thumbnails are Web-only (not rendered in player — outlined as divergence).
- [ ] Playback speed / quality selector UI: not exposed (server planner chooses Direct vs HLS); Stats-for-Nerds is Web-only.

### W6-M4 — Read Space, readers, shared stretchy edge-pull, AO3 & translations
- [x] Isolated Read Home: Library tiles, Continue Reading, Recently Added.
- [x] Read library index + works grid: tags/authors/kinds facet chips, unread filter, sort/order, `@tag` / `!@tag` search query forwarded as `q`, keyset pagination with auto load-more.
- [x] Work detail: dynamic HCT hero, Read/Resume split, an **Actions** split menu holding Like/Liked, Translate (creates a translation job using account prefs, then opens Translations), Download for offline (with progress) and Collection; series link, chapter list (reflowable) with translation-cache badges, neighbors prev/next, collections chips.
- [x] Series detail: resume, ordered works.
- [x] Read Likes, History, Collections, Collection detail.
- [x] Shared Search screen for Watch/Read: `@Library` / `@tag` include and `!@Library` / `!@tag` exclude chips kept in sync with the input, Read-only `@AO3`, quoted multi-word names (`@"Watch A"`, `!@"slow burn"`) parsed/rendered consistently with the server (`@tag !@tag` keeps both lists; toggles edit only their own list), hybrid results with matched tags/library/kind badges, route resolution to item/series/work.
- [x] AO3 Hub: session status, cookie-header paste → cookie handoff, clear session, search (query/fandom/tag, pagination page 1), result rows with imported badge, work detail with chapter titles and Import for offline reading, open imported work in reader.
- [x] Translations: prefs (provider among 6, source/target language, model, endpoint, write-only API key + clear), start job (work/chapter/target), job list with live SSE `job_progress` + 4s polling fallback, progress bar, cancel, retry, audit trail.
- [x] Shared `ChapterEdgePullState` (pure Kotlin): IDLE/PULLING/ARMED/COMMITTING/CANCELLING, 0..0.12 deadzone, rubber-band, commit ≥1.0, hysteresis disarm <0.85, muted boundary cap 0.62 + 2.4× resistance, RTL inversion, reduced-motion offset suppression/reset, settle — **20 JVM tests**.
- [x] `StretchyChapterEdgeOverlay` (M3 Expressive motion specs, tonal surface/primaryContainer/muted states, label reveal, armed/commit haptics, reduced motion fade, live-region semantics) + `ChapterEdgeNestedScroll` used by both manga (horizontal pager / vertical Webtoon) and novel (horizontal pager / vertical scroll).
- [x] Fixed-page manga viewer: HorizontalPager LTR/RTL, Webtoon continuous LazyColumn, double-tap 2× zoom + pan/pinch when zoomed, offline page files, page indicator.
- [x] Reflowable novel reader: pure `NovelPaginator` (line/char budget from `PageGeometry`, word-boundary slicing, headings/quotes/pre/lists/dividers; each illustration is its own page) + Compose page rendering with full-page `ContentScale.Fit` illustrations and full-width scroll illustrations at their real aspect ratio (theme-role loading/error/alt cards); shared 22/88/124dp `NovelLayout` geometry; continuous scroll mode; offline cached chapters; Original/Translated toggle when translated content is available; TOC sheet; bookmarks (add/delete/jump, content-anchored); progress anchored by chapter/block/char + page; theme-adaptive foregrounds (M3 `Surface` root + paired `onSurface`/`onSurfaceVariant`/`container` roles, no hardcoded black text).
- [x] Floating reader HUDs (Luthesca parity): shared `ReaderHud` primitives (`surfaceContainerHigh` 64dp full pill, 48dp targets, M3 level-2 elevation, TV focus ring). Manga: `[prev][scrubber][x / y][next][layout]` pill + "Reading layout" sheet (Paged/Webtoon, RTL/LTR, 2-Page, Cover 1p, Taps), RTL-aware transport/scrubber, top-bar counter removed, webtoon end reserve so the last strip clears the pill. Novel: `[prev][mode][TOC][bookmarks][translate?][next]` pill with page/screen stepping + chapter/work edge chaining and disabled states; page counter only in the top bar; Translated state shown once as a top-subtitle prefix.
- [x] Multi-chapter & multi-volume chaining via `neighbors`: prev edge opens previous chapter or previous work at its end (`atEnd=true`); next edge opens next chapter or next work at its start; muted boundary pill when neither exists; all restored through `ReaderViewModel` (pending offline progress overrides stale server progress).
- [ ] Reader typography controls (font size/family/margins): fixed 18sp/1.6 line height; `PageGeometry` is parameterized and unit-tested but no preferences UI.
- [ ] Manual identify UI (server `identify`/`identify-apply` endpoints are in the API client; no mobile screen), annotation-creation UI (annotations API client present; bookmarks UI implemented).

### W6-M5 — Offline sync & background progress reconciliation
- [x] SQLite offline store (WAL): pending progress queue deduped by (space, entry), cached work/manifest/chapter payloads, downloaded work metadata, fixed-page files.
- [x] Offline reading: fixed-page works read downloaded page files; reflowable works read cached chapters; detail/manifest cached fallback; cached status shown in reader; offline chip + pending counter in shell/Settings.
- [x] Offline progress queue for Watch and Read (latest per item) whenever the client is offline or a POST fails with a network error.
- [x] Reconnect sync: `ConnectivityMonitor` offline→online edge flushes; app start/server validation flushes; `ProgressSyncJobService` (JobScheduler, network-any, 60s deadline) replays in the background.
- [x] Reconciliation compares server `updated_at` with the queued timestamp: server newer beyond a 2s clock-skew tolerance → drop stale queue entry (never overwrite newer server/other-device progress); queued newer/equal → POST; 404 drops; auth/validation errors keep the entry (no data loss); network failure stops the pass and keeps the rest. **13 JVM tests** cover decisions, skew tolerance, ordering, dedupe, codecs, no-overwrite plan.
- [x] Manual “Sync now” in Settings with result summary (replayed/dropped/remaining).
- [ ] Bookmark creation/deletion requires connectivity (not queued offline); only progress is queued.
- [ ] Cached home shelves / cached detail browse beyond downloaded works are not persisted (offline mode is download-centric, matching the Web Shell's offline-ledger scope).

## Tests (pure JVM, no Robolectric/Android framework)

`nix develop -c bash -c 'cd mobile && gradle :app:testDebugUnitTest'` (or the bare `gradle` command with jdk17 + Android SDK env). Result: **167 tests, 0 failures**.

| Test class | Tests | Covers |
| :--- | ---: | :--- |
| `ChapterEdgePullStateTest` | 20 | arming at threshold, hysteresis disarm, muted boundary cap/resistance, RTL inversion (edge→target, mid-gesture change), reduced motion, deadzone/rubber band, cancel/settle/reset, vertical edges, nested-scroll delta mapping |
| `CredentialStoreTest` | 15 | credential JSON round-trip/tolerance, secret redaction in `toString`/`redacted`/`redactRaw`, auth-mode credential checks, server URL normalization/rejection, `SameOriginPath`, API/artwork URL resolution with path prefixes |
| `DtoJsonTest` | 13 | snake_case wire DTOs for watch card/detail/home, playback direct/HLS/codec-missing, trickplay preview math, read work/chapter/progress, auth/error envelope, search/AO3/translation, SSE discriminator union, base URL rewriting, cookie capture |
| `SseAndQueryTest` | 18 | SSE frame parsing (blank-line framing, comments, control fields, multi-line data, CRLF, reset), unknown event ignore, `@Library`/`@tag` parser (quoted multi-word directives, free-text quotes, unclosed quotes, bare-marker drop, both-lists dedupe, `format()` round-trip, chip labels and toggles), `ApiException` mapping/messages |
| `ProgressReconcilerTest` | 13 | queued vs server timestamp decisions, 2s skew boundary, invalid timestamps, ordered plan, no-overwrite of newer server timestamps, dedupe newest-per-entry, watch/read payload codecs |
| `NovelPaginatorTest` | 16 | exact slice partition of every character, word-boundary splits, viewport shrink monotonicity, image/divider budget (divider before an image does not leak into following text), image-only pages between text pages/consecutive images, image page anchors and progress round-trip, viewport-independent image pages, empty/divider-only chapters, anchor↔page round-trip, progress mapping |
| `ChapterHtmlParserTest` | 13 | headings/paragraphs/quotes/lists/pre/tables, script/style/iframe stripping, image resource resolution + data-URL drop, image-only `<p>` does not emit a stray alt paragraph while `<figure>`/list alt text is preserved, bare divs/loose text, heading levels, whitespace collapse |
| `TvSupportTest` | 16 | TV detection (`UI_MODE_TYPE_TELEVISION`, Leanback feature, night/mask bits, 960×540dp Waydroid viewport vs phone/tablet/desktop sizes); player D-pad (seek ±, play/pause, unmapped up/down/back); reader paged LTR/RTL inversion; Center advances in both directions; scroll-mode Up/Down/Center and direction independence; Back ignored |
| `Ao3FilterAndSessionTest` | 3 | AO3 cookie handoff header-prefix/multiline parsing, AO3 search query serialization (rating/sort/page), AO3 session and library-shelf decoding |
| `MangaPageLayoutTest` | 6 | manga portrait/landscape layouts, single-page slots, two-page spreads with/without cover and landscape spread, RTL visual order, tap zones, zoomed pan clamp |
| `MangaHudLogicTest` | 10 | manga HUD transport direction (RTL left=Next / LTR, Webtoon always LTR), paged slot targets and edge chaining, enabled flags, Webtoon scroll delta and volume chaining, 360/320dp pill width/scrubber budgets, Webtoon end reserve clearing the pill + offline notice |
| `NovelHudLogicTest` | 8 | novel HUD page targets and chapter/work edge chaining, paged/scroll disabled states, mode-aware enabled flags, 620px scroll step, 360/320dp six-slot width budgets, bottom-inset sync (`12 + 64 + 48 = 124dp = NovelLayout.CONTENT_BOTTOM_DP`) |
| `NovelLayoutTest` | 6 | novel content-inset page geometry, tiny-viewport clamp, decoded image aspect ratio and scroll illustration height (no legacy 320dp cap), memory/tiny-constraint decode width clamp |
| `ReaderPaletteContrastTest` | 4 | WCAG 2.2 AA contrast for the mobile reader M3 role pairings on the light/dark schemes: body/title on surfaces (incl. manga `surfaceContainerLowest`), secondary/quote/metadata roles, container pairs (+ TOC 86% metadata and manga empty-state error), primary accent roles on reader chrome |
| `PlayerFallbackAndClockTest` | 6 | player fallback ladder (online/offline), HLS absolute position offset, zero-wipe progress reporting guard, Rust open request shape, native container MIME coverage |

## Platform-justified divergences & current limitations

1. **SQLite instead of Room; JobScheduler instead of WorkManager; keyset pagination instead of Paging 3.** Room, WorkManager and Paging are not part of the verified offline `deps.json` artifact cache, and the Nix build must resolve only cached artifacts. Android's built-in `SQLiteOpenHelper` (WAL), `JobScheduler` network-constrained job, and a deterministic keyset pagination state (`PagedUiState`, auto load-more near grid end) deliver the same behaviour without introducing unverified dependencies.
2. **No server-side auto-refresh on `library_updated`.** The SSE event is received; the scan HUD and offline state react live, but catalog screens refresh on entry / pull refresh controls rather than hot-patching open grids (Web re-renders shelves in place). Scan completion is reflected when the user re-enters Home/Library.
3. **Player:** Media3 is kept as the Jetpack Player/Session/PlayerView/notification layer; the in-house Rust/NDK engine performs the actual playback for Watch native and Listen (see `docs/android-native-player.md`). ExoPlayer remains only as the Watch fallback when the native `.so` is unavailable, so the Web MSE codec-string guard (`missingMseCodecs`) still applies to that fallback and is computed/tested for contract parity. Native playback speed currently changes video scheduling/clock only (audio stays 1×); trickplay hover thumbnails and Stats-for-Nerds are Web-only.
4. **AO3 handoff:** Android cannot read browser cookies; the Hub accepts a pasted `Cookie` header (`name=value; …`), parsed into the server's `Ao3Cookie` handoff payload. Search UI currently sends query/fandom/tag (rating/sort are supported by the API client and DTO).
5. **Deep links:** routes are native Navigation Compose destinations (`watch/item/{id}`, `read/open/{workId}?atEnd=&chapter=`, …), not browser URLs; server-provided `route` strings are mapped through `appRouteFromServerRoute`/`hitRoute` for search and collection entries.
6. **Admin dashboard** (`/admin/*`) is out of Wave 6 scope and not part of the mobile shell; account/session/API-key management lives in Settings.
7. **Manual identify and annotation creation** are wired in `VundabarApi`/DTOs but have no dedicated UI yet; bookmarks and reading progress are fully interactive.
8. **Release APK:** `nix build .#mobile-release` builds the R8 full-mode, resource-shrunk universal APK for 0.1.9 (6,358,745 bytes; `dev.vundabar.mobile`, versionCode 19 / versionName 0.1.9), and `nix run .#publish-mobile-release` signs it (v2 + v3) with the local release keystore under `.nix-state/release/` (gitignored; `VUNDABAR_RELEASE_*` in `.nix-state/release/release.env`; signing material stays outside the Nix store and Git). The signed artifact is `release/vundabar-0.1.9-mobile-release.apk`; signed by `CN=Vundabar, OU=Mobile, O=Vundabar` (SHA-256 `549fabf7…645b72` — same keystore as `0.1.8`–`0.1.2` for seamless in-place upgrades). Back up `.nix-state/release/` — losing it prevents in-place updates. The debug APK (`dev.vundabar.mobile.debug`) and release APK (`dev.vundabar.mobile`) are distinct package ids and do not upgrade in place.
9. **`rust-core/`** is the production Rust/NDK player backend; all four ABIs are built by Nix and packaged into debug/release APKs (`VUNDABAR_JNI_LIBS` → Gradle `jniLibs`). Real-device codec/AAudio/MediaSession behavior still needs device smoke testing; see `docs/android-native-player.md` for the risk list.
10. **TV / Leanback scope:** the client is a single-activity Compose app with a Leanback launcher entry and D-pad/focus support — it is not a full Leanback-library app (no BrowseFragment rows, home channels, recommendations or Play Next integration). 10-foot sizing activates on definite TV signals or the 900–1080 × 480–620dp TV viewport heuristic; other large windows (tablets, desktop) use the normal scale with rail/drawer layout.
11. **Design review is not full visual verification:** the signed 0.0.4 release APK was installed and cold-launched on a Samsung SM-A556E (Android 17 / API 37, arm64-v8a) and the first-run onboarding screen was captured; reader/HUD, detail, TV/D-pad, TalkBack and 200% font-scale passes are still outstanding (sizes, spacing, focus rings and D-pad flows remain code/JVM-test-verified).
12. **TV input constraints:** remote text entry is limited by the platform IME; modal bottom sheets rely on initial-focus requests for D-pad reachability; `android:banner` is a 640×360 xhdpi PNG (not a vector drawable).

## Security & privacy notes

- Credentials are encrypted at rest with a non-exportable Android Keystore AES-256-GCM key (random IV per encryption); unreadable blobs are dropped, never downgraded to plaintext. Secrets redact to `[redacted]` in every diagnostic rendering; unit tests assert no leak in `toString`, summaries, redacted copies or raw-blob diagnostics.
- Auth headers are attached only when the request origin matches the configured server origin (`ServerOrigin.isSameOriginPath`); foreign absolute artwork URLs never receive credentials. API-key mode never sends CSRF; cookie mode sends `X-CSRF-Token` on mutations.
- Network security config permits cleartext only because self-hosted LAN HTTP is a first-class deployment; AO3 hosts are denied cleartext; release builds do not trust user CAs; the Connect screen shows an inline caution for `http://` origins.
- OkHttp logging is `BASIC` in debug and `NONE` in release — headers/bodies (cookies, CSRF, API keys, encrypted AO3 sessions) are never logged.
