# Release artifacts

## 0.2.3

Release `0.2.3` fixes **`read:listen` API key / login / QR scopes**, fixes the
**Android Listen library blank-content layout bug**, and ships **OpenSubsonic /
Subsonic 1.16.1 parity routed over the 3-tier external/internal IPC bridge**:

- **`read:listen` Scope Fixes (`370d8d1`):**
  - Added `read:listen` to member login scopes (`POST /api/v1/auth/login`), QR
    pairing approval (`POST /api/v1/auth/qr/approve`), Android default
    `newKeyScopes` & QR handoff key creation, and the QR approval dialog chips.
- **Android Listen Library Blank Content Fix (`7a2e145`):**
  - Replaced `WideContent` (`Modifier.fillMaxSize()`) wrapping `LibraryFilterBar`
    in `ListenCatalogScreens.kt` with `Box(fillMaxWidth)` +
    `Column(widthIn(max = 960.dp).fillMaxWidth())`, preventing the filter bar
    from collapsing `Artists`, `Albums`, and `Songs` content (plus empty/error/
    loading states) to `0dp`.
- **OpenSubsonic / Subsonic 1.16.1 Parity & 3-Tier Bridge (`7c59007`):**
  - Added unauthenticated `getOpenSubsonicExtensions` (`apiKeyAuthentication` v1,
    `formPost` v1, `songLyrics` v1), `"openSubsonic": true` envelope field,
    `POST application/x-www-form-urlencoded` (`formPost`), `.view` aliases, and
    real `application/xml` output for `f=xml` (shared serializer + closed
    allowlist + URL-encoded parser in `vundabar-bridge-proto::subsonic_xml`).
  - Added `getLicense`, `getUser`, `getArtists`, `getIndexes`, `getGenres`,
    `getStarred`/`getStarred2`, `getPlaylists`/`getPlaylist`, `getSongsByGenre`,
    `getRandomSongs`, `search3`, `getAlbumList`, `star`/`unstar`, `download`,
    `getLyricsBySongId`, and unioned `listen_album_likes` into
    `getAlbumList2?type=starred`.
  - Exposed `/rest/{endpoint}` on `vundabar-external` forwarding through
    `vundabar-internal` over IPC (`ExternalRequest::Subsonic` /
    `ExternalRequest::SubsonicStream`) with secret-param stripping and `u`
    username enforcement in `vundabar-server`.
- **Release Workflow Docs (`159c8db`):**
  - Added the GitHub Releases binary publish step to `.agents/skills/release/SKILL.md`
    and aligned `AGENTS.md` §4 with the `github` remote and APK publishing policy.

### Server (Nix-first)

- Store path: `/nix/store/ygifnhnvwdzzzycmw84hrkfr18db22pc-vundabar-server-0.2.3`
- WASM assets: `/nix/store/rlzfyjcrwa06yzfxkavyd5567s90iry8-vundabar-wasm-assets-0.2.3`
  (`183,515` bytes raw, `78,832` bytes gzipped, `21.9%` of `350 KiB` gate — PASS).
- Smoke test (`VUNDABAR_CONFIG` empty temp YAML + temp storage env overrides on
  `127.0.0.1:18524`): `/api/v1/health` returned HTTP `200` with
  `{"status":"ok","version":"0.2.3","git_rev":"7c59007-dirty",...}`;
  `GET /rest/getOpenSubsonicExtensions?f=json` returned HTTP `200` JSON with
  `openSubsonic: true` (`apiKeyAuthentication`, `formPost`, `songLyrics`);
  `POST /rest/getOpenSubsonicExtensions.view` (`f=xml`, form-urlencoded) returned
  HTTP `200` `application/xml`; `GET /rest/ping?f=xml` returned Subsonic error
  `40` XML; `SIGTERM` exited cleanly with status `0`.

### Android (GitHub Releases — not committed to `.git`)

- `vundabar-mobile-v0.2.3-universal-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `23`, versionName `0.2.3`, `23,861,424` bytes, bundling
  `libvundabar_mobile_core.so` for all 4 ABIs).
- `vundabar-mobile-v0.2.3-universal-release.apk.sha256` — SHA-256
  `cba996389baedfe41e00b79bdc84aeb93bb7042daad433051355bbfa7323e9b2`.

Built from `7e9ec22` with `nix build .#mobile-release`
(`/nix/store/kqhzf548gd1pi0v92jxw69g6d7wgcczj-vundabar-mobile-release-0.2.3`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26).

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`
— same keystore as `0.1.2`–`0.2.2` for seamless in-place upgrades). Back up
`.nix-state/release/` (with `release.env`, mode `0600`, gitignored).

**Verification (2027-01-02):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='23'`, `versionName='0.2.3'`,
`targetSdkVersion='36'`, `FOREGROUND_SERVICE_DATA_SYNC`,
`native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`; `unzip -l` confirmed
`libvundabar_mobile_core.so` for all 4 ABIs; `sha256sum -c` passed. No `adb`
device was attached during this release run, so live phone sync with Symfonium
and Listen Library tab verification remain pending.

## 0.2.2

Release `0.2.2` completes the **Listen library experience**, adds the **unified
Android Download Manager**, brings **Android Listen WebUI parity & D-pad focus
support**, and includes **pre-release `/review` fixes**:

- **Listen Library Tabs, Album-First Home & Entry Layout (`348f780`):**
  - Default Home shows Albums; `Library` navigation label with working
    `Artists | Albums | Songs | Years | Genres` tabs (`onSelect` fix in `304e7c9`).
  - Unified entry layout (`<Cover> → <Action buttons> → <Description/Resumé> →
    <Tracks/Albums>`), per-account `listen_album_likes` migration (`0012`),
    batched `artist_cards`, enriched album/artist detail DTOs, and direct stream
    `?download=1` attachment disposition.
- **Android Download Manager (`3e02077`):**
  - Per-scope queues (`Watch`, `Read`, `Listen`), internal / app-external /
    SAF `OpenDocumentTree` path selection, global + nested per-scope token-bucket
    speed caps & concurrency limits (`1..6`), `DownloadForegroundService`
    (`dataSync` with Android 15+ `onTimeout` handling), M3 `DownloadsScreen` &
    `DownloadSettingsSheet`, and offline local playback preference.
- **Local `.lrc`, `cover.*` Priority & Compact `Favorite ▾` Split Button (`304e7c9`):**
  - Local `.lrc` sidecar files in the album directory as primary lyrics source
    (falling back to LRCLIB), `cover.*` / `folder.*` / `front.*` / `album.*` /
    `artwork.*` prioritized ahead of embedded art, auto-match cover overwrite
    guard, `#icon-filter` SVG icon + collapsible sort/filter panel, and compact
    `Play` + `Favorite ▾` split dropdown (`Shuffle`, `Download`, `Artist`).
- **Android WebUI Parity & D-Pad Focus (`ecebae3`):**
  - Synced `ListenLyricsDto` + `GET /api/v1/listen/tracks/{id}/lyrics` viewers on
    track detail and Now Playing (`Local .lrc` / `LRCLIB` badges), adaptive
    album grid on Listen Home, catalog search/sort/filter parity, and D-pad / TV
    remote focus highlights across Listen and Downloads screens.
- **Pre-Release `/review` Fixes (`0c57556`):**
  - RFC 6266 / RFC 5987 UTF-8 `Content-Disposition` encoding in
    `listen/playback.rs` so non-ASCII filenames are never dropped to bare
    `attachment`.
  - Restricted LRC header stripping in `listen/lyrics_local.rs` to standard ID
    tags so cues like `[Intro: Guitar]` are preserved.
  - Guarded `activeJobs.remove(id, currentJob)` in `DownloadCoordinator.kt` to
    prevent cancelled jobs from evicting resumed tasks, and passed
    `existingDocumentUri` into `SafTreeSink` to avoid duplicate `(1)` files on
    retry.
  - Fixed `ListenLibraryViewModel.selectTab` to check the target tab's sort
    options and reload when active filters are present.

### Server (Nix-first)

- Store path: `/nix/store/kz13xrhl2mw8q6c9rxg708plz5r5w5d1-vundabar-server-0.2.2`
- WASM assets: `/nix/store/55awklls839ds7gy70h2738akixwwzzf-vundabar-wasm-assets-0.2.2`
  (`183,515` bytes raw, `78,832` bytes gzipped, `21.9%` of `350 KiB` gate — PASS).
- Smoke test (`VUNDABAR_CONFIG` empty temp YAML + temp storage env overrides on
  `127.0.0.1:18523`): `/api/v1/health` returned HTTP `200` with
  `{"status":"ok","version":"0.2.2","git_rev":"592161a",...}`;
  `/css/listen_views.css`, `/js/spaces/listen/library.js`, and
  `/js/spaces/listen/detail.js` served HTTP `200` with strict CSP; `SIGTERM`
  exited cleanly with status `0`.

### Android (GitHub Releases — not committed to `.git`)

- `vundabar-mobile-v0.2.2-universal-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `22`, versionName `0.2.2`, `23,861,424` bytes, bundling
  `libvundabar_mobile_core.so` for all 4 ABIs).
- `vundabar-mobile-v0.2.2-universal-release.apk.sha256` — SHA-256
  `1dcac2a4c0cf14c799aac0edad976110c0d6451b808c10312c1fa0ceb8992668`.

Built from `592161a` with `nix build .#mobile-release`
(`/nix/store/w37dz8lh9ahx8nxhg57wv63adv01ghc4-vundabar-mobile-release-0.2.2`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26).

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`
— same keystore as `0.1.2`–`0.2.1` for seamless in-place upgrades). Back up
`.nix-state/release/` (with `release.env`, mode `0600`, gitignored).

**Verification (2027-01-02):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='22'`, `versionName='0.2.2'`,
`targetSdkVersion='36'`, `FOREGROUND_SERVICE_DATA_SYNC`,
`native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`; `unzip -l` confirmed
`libvundabar_mobile_core.so` for all 4 ABIs; `sha256sum -c` passed. No `adb`
device was attached during this release run, so on-device install/launch,
interactive D-pad traversal, SAF persistence, and `dataSync` notification checks
are pending.

## 0.2.1

Release `0.2.1` ships the **in-house Rust/NDK player with Media3 layer & Listen
client**, **Listen audio queue engine & MiniPlayer**, **preferences sync**,
**per-language translation routing**, **P0 deep-sweep fixes across all 5
scopes**, **full AO3 Work Search & Tag Search parity**, and **10-format Listen
audio support** (with ADTS AAC/AIFF in `mobile/rust-core` and on-demand FFmpeg
transcode fallback on server):

- **In-House Rust/NDK Player & Listen (`0f718b0`, `3c2a1ad`, `bbad98f`):**
  - Native Rust player engine (`libvundabar_mobile_core.so`) bundled for all 4
    Android ABIs (`arm64-v8a`, `armeabi-v7a`, `x86`, `x86_64`) behind a Media3
    Session/Service/Player layer, plus Listen Phase 0 server domain & Subsonic
    bridge and Web queue engine / persistent MiniPlayer.
  - Cross-device preferences sync (`account.preferences.v1` with `If-Match` /
    ETag optimistic concurrency) and 6-tier per-language translation routing.
- **P0 Deep-Sweep Fixes (`7b45aee`):**
  - Fixed truncated-FLAC EOF panic, UTF-8 char-boundary subtitle panic, secret
    redactions on `TranslationPrefsUpdate`/`MetadataProviderConfigDto`/`HttpAuth`/
    `OpenMediaRequest`/`QueueItem`, `translation_cache` fingerprint+account
    scoping, server settings route-omission wipe, async blocking I/O & symlink
    guard in Listen artwork, per-account Subsonic `frequent`, `scrobble` batch
    cap & dedupe, MiniPlayer auth-switch clear, `_playSeq` race guard,
    `preferences_sync.js` UTF-8 overflow/409 handling, FLAC `wasted_bits`
    off-by-one, `AMediaCodec_flush`, gain double-multiply, AAudio linear
    resampling & disconnect reopen, decode starvation/pause spin, buffer leaks,
    Opus TOC code 3, ALAC MP4 sample entry, WAV `fmt ` cap, `MediaSession`
    external caller allowlist, same-origin credential guard, unique Watch
    `MediaSession` IDs, and `PlayerScreen`/`PlayerViewModel`/`PreferencesSyncManager`
    races.
- **AO3 Work & Tag Search Parity (`7b45aee`):**
  - Full Work Search fields (`title`, `creator`, `date`, `complete`,
    `crossover`, `single_chapter`, `words`, `language`, `warnings`,
    `categories`, `characters`, `relationships`, `tag`, `hits`, `kudos`,
    `comments`, `bookmarks`, `best_match` sort, `sort_direction`) and `Works | Tags`
    mode toggle on Web `/read/ao3`, synced with server & Android DTOs.
- **Listen 10-Format Audio Support (`7b45aee`):**
  - Unified `AUDIO_EXTENSIONS` covering MP3, FLAC, M4A, AAC, OGG, OGA, Opus,
    WMA, APE, WavPack, WAV, AIFF/AIF/AIFC, DSD; fixed `.ogg` container & lossless
    `"pcm"` classification; validated `ffprobe` fallback; on-demand FFmpeg
    transcode endpoint (`/api/v1/listen/stream/transcode/{id}` + automatic
    Subsonic fallback for `wma`/`ape`/`wv`); pure-Rust ADTS AAC & AIFF demuxers
    in `mobile/rust-core`.
- **Listen Library CRUD, Music Metadata Providers & Responsive M3 Admin UI (`f114c69`):**
  - Added full **Listen** (`music`) library support across Admin UI (`Add/Edit Library`,
    `spaceTone`/`kindsForSpace`, `sortLibraries`, ACL checklist & matrix, `auto_scan`,
    and `AdminOverview` `listen_libraries` / `listen_albums` / `listen_tracks` counters).
  - Added 7 opt-in SSRF-safe music metadata providers in `vundabar-types`,
    `vundabar-metadata`, `vundabar-server`, and Android DTOs (`MusicBrainz` with
    1 req/s `RateGovernor`, `Cover Art Archive`, `LRCLIB`, `iTunes Search`,
    `TheAudioDB`, `Discogs`, `Last.fm`), plus Listen album/artist identify & apply
    routes, `/api/v1/listen/tracks/{id}/lyrics`, and Listen auto-match wiring.
  - Redesigned Admin Metadata Providers (`metadata_providers.js` +
    `admin_providers.css`) as a responsive M3 tonal list with `All / Watch / Read / Listen`
    filter chips, API key status badges, saved-key removal (`clear_api_key`), and
    zero horizontal overflow down to 320px.
- **Historical APK Archive:**
  - All historical APKs (`v0.0.3` debug pre-release and `v0.0.4`–`v0.2.0` signed
    releases) are published on GitHub Releases and stripped from `.git` history
    (`156M` → `7.5M`). Future APKs are published exclusively on GitHub Releases.

### Server (Nix-first)

- Store path: `/nix/store/7bxn3i2dhrqdizjcf7jhjy8133flzl8p-vundabar-server-0.2.1`
- WASM assets: `/nix/store/mpm1xibzr0b53nij00x0vj7cyfrnkmhb-vundabar-wasm-assets-0.2.1`
  (`183,515` bytes raw, `78,831` bytes gzipped, `21.9%` of `350 KiB` gate — PASS).
- Smoke test (`VUNDABAR_CONFIG` temp YAML on `127.0.0.1:18522`):
  `/api/v1/health` returned `{"status":"ok","version":"0.2.1","git_rev":"f114c69-dirty",...}`;
  `/css/admin_providers.css` and `/js/admin/metadata_providers.js` served cleanly;
  `SIGTERM` exited cleanly with status `0`.

### Android (GitHub Releases — not committed to `.git`)

- `vundabar-mobile-v0.2.1-universal-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `21`, versionName `0.2.1`, 23,779,504 bytes, bundling
  `libvundabar_mobile_core.so` for all 4 ABIs).
- `vundabar-mobile-v0.2.1-universal-release.apk.sha256` — SHA-256
  `5bfef00fb7aafa296dcbbf3657aa17b0a7c3a7d551795b617c60b0976b7b07dc`.

Built from `f114c69` (rebuilt `0.2.1` artifact; `v0.2.1` tag moved per tag-move
policy) with `nix build .#mobile-release`
(`/nix/store/0p6pxn6s8zy93j8w4yh030yc57ki9sw7-vundabar-mobile-release-0.2.1`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26).

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`
— same keystore as `0.1.2`–`0.2.0` for seamless in-place upgrades). Back up
`.nix-state/release/` (with `release.env`, mode `0600`, gitignored).

**Verification (2027-01-02):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='21'`, `versionName='0.2.1'`,
`targetSdkVersion='36'`, `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`;
`unzip -l` confirmed `libvundabar_mobile_core.so` for all 4 ABIs; `sha256sum -c`
passed. No adb device was attached during this release run, so on-device
install/launch verification is pending.

## 0.2.0

Release `0.2.0` adopts Musika-standard bridge IPC framing, adds reproducible
Nix-based Docker Compose packaging, completes the full cross-stack `/inherit`
audit sweep (P0/P1/P2), and upgrades Read cover sizing/fallbacks to Mihon's
`2:3` portrait ratio:

- **Musika-Standard Bridge IPC (`4203ce2`):**
  - 8-byte LE frame header (`[len: u32 LE][kind: u8][flags: u8][version: u8][reserved: u8]`),
    `IPC_PROTOCOL_VERSION = 1`, explicit `FrameKind` (`Control`, `StreamChunk`,
    `StreamEof`, `ProtocolError`), clean EOF vs truncated-header detection, safe
    `SocketLock` (`File::try_lock()`), `accept()` exponential backoff (`50ms → 1s`),
    and server-side frame/chunk timeouts while keeping `#![forbid(unsafe_code)]`,
    `SO_PEERCRED`, and `0o660`.
- **Docker Compose Packaging (`77d99c3`):**
  - Reproducible Nix-based `Dockerfile`, `docker-compose.yml`, `.env.example`,
    `.dockerignore`, and `docs/docker.md`.
- **Cross-Stack `/inherit` Audit Sweep (`7d6eb27`, `05c5cdc`, `c77e77d`):**
  - Fixed P0 bugs and contract drift across Rust, Web, Mobile, and Nix/scripts
    (Watch ACL bypass check, backup filename validation, `remove_file_within`
    confinement, `require_space_library_access`, QR/ReadIdentify/Watch playback
    DTO sync, offline progress `client_updated_at`, `isAdminAuth`, `safeNextPath`,
    `createSearchRunner`, mobile failover `activeBaseUrl`, `AuthHeaders`,
    `AutoLoadMoreEffect` retry-storm guard, `SettingsViewModel.runAction`).
  - Consolidated shared pagination, ACL, IPC, HTTP, Web DOM/admin/reader/CSS,
    Mobile sync/scrubber/banner/format, Nix runner helpers, and feature-gated
    `vundabar-bridge-proto::runtime` (`init_tracing`, `shutdown_signal`).
  - Deleted dead Web search views and isolated `player_capabilities.test.mjs`
    module cache (`227/227` Web tests green). Net **`-1,073 LOC`** vs `77d99c3`.
- **Read Cover Ratio & Broken Chapter Fallback (`dd9c07b`):**
  - Applied Mihon `MangaCover.Book` (`2:3`) ratio with larger mobile hero covers
    on Web (`clamp(6.25rem, 31vw, 9.5rem)`) and Android (`124.dp` detail,
    `112.dp` series).
  - Fixed `copy_artwork` shared cache-file deletion bug, added server-side
    page-0 fallback for fixed-page works in `artwork_api.rs`, and added client
    current-page → `cover_url` → page `0` → monogram fallback on Web and Mobile.

### Server (Nix-first)

- Store path: `/nix/store/9xnnmfsln8b966c50hxc4nv4b2phh4jk-vundabar-server-0.2.0`
- WASM assets: `/nix/store/7xr3ys9ymmy65n9m5b4z1n8589xlpck9-vundabar-wasm-assets-0.2.0`
  (`78,830` bytes gzipped, `21.9%` of the `350 KiB` gate — PASS).
- Smoke test (`VUNDABAR_CONFIG` temp YAML on `127.0.0.1:18499`):
  `/api/v1/health` returned `{"status":"ok","version":"0.2.0","git_rev":"21d79b4",...}`;
  `/css/read.css` served `clamp(6.25rem, 31vw, 9.5rem)`; `SIGTERM` exited cleanly
  with status `0`.

### Android

- `vundabar-0.2.0-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `20`, versionName `0.2.0`, 6,375,129 bytes).
- `vundabar-0.2.0-mobile-release.apk.sha256` — SHA-256
  `d4454fd49d7466284002f69664b24129751d72d587ea28bed94f23f64bfd2965`.

Built from `21d79b4` with `nix build .#mobile-release`
(`/nix/store/xc2y235f28ijx832a04nz7vwffms9vix-vundabar-mobile-release-0.2.0`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26).

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`
— same keystore as `0.1.9`–`0.1.2` for seamless in-place upgrades). Back up
`.nix-state/release/` (with `release.env`, mode `0600`, gitignored) so future
releases can upgrade `0.2.0` in place.

**Verification (2026-12-30):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='20'`, `versionName='0.2.0'`,
`targetSdkVersion='36'`, `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`;
`sha256sum -c` passed. No adb device was attached during this release run, so
on-device install/launch verification is pending.

Previous `0.1.9` release artifacts remain in Git history at tag `v0.1.9`.

## 0.1.9

Release `0.1.9` delivers the end-to-end **Direct Play init time** optimization
sweep (with Linux 6.14+/7.3+ I/O groundwork), drops the retired Linux desktop
client (`vundabar-desktop`), and tightens Cargo/Nix runtime defaults:

- **Direct Play Streaming & Linux 6.14+/7.3+ I/O Groundwork:**
  - New `linux_io.rs` (`TCP_NODELAY` + best-effort `TCP_NOTSENT_LOWAT=65536` +
    `TCP_FASTOPEN=256` via `LowLatencyListener`, targeted `posix_fadvise`, and
    per-`dev_t` `preadv2(..., RWF_DONTCACHE)` with safe fallback to `pread` for
    large sequential video bodies while keeping MP4 `moov`/MKV Cues probes warm).
  - New `stream_io.rs` (`MediaReaderBackend`, open-once `open` + `fstat` +
    `seek` + `advise_range`, dynamic 64–256 KiB chunking) shared across
    `direct.rs`, `download.rs`, `hls.rs`, `subtitles.rs`, `subtitles_fonts.rs`,
    `internal_rpc/stream.rs`, and streaming `admin/backup.rs` downloads (replacing
    4 KiB `ReaderStream::new` defaults and unbounded `tokio::fs::read`).
  - Unified flexible HTTP byte-range parsing (suffix `-N`, case-insensitive
    `BYTES=`, whitespace trim) in `vundabar-bridge-proto`.
  - Opt-in zero-cost phase tracing (`VUNDABAR_PLAYBACK_TRACE=1`).
- **Zero-DB Direct Play Tickets & SQLite/HTTP Hot Path:**
  - Short-TTL (300s) HMAC-SHA256 `DirectPlayTickets` (`Zeroizing` 32-byte key,
    `openssl::memcmp::eq` constant-time verify, bounded 4 MiB / 4096-entry
    metadata cache, redacted `Debug`, fail-closed fallback) with instant
    `acl_epoch` invalidation on account/password/session/API-key/ACL/library/restore
    changes and `invalidate_media` on scanner updates and prunes.
  - Added migration `0009_direct_play_indexes.sql` (`idx_watch_files_item_id`),
    separate read-only `library_ro` SQLite pool (`query_only=ON`, 64 MiB
    `mmap_size`, closed before `TRUNCATE` checkpoint on shutdown), single-JOIN
    `load_authorized_media_file`, async `last_seen_at`/`last_used` updates,
    removed unused `password_hash` fetch from `resolve_session`, and zero-alloc
    `headers.rs` / `router.rs` hot paths.
- **Startup Contention, Web Waterfall & Build/Nix Optimizations:**
  - Merged `codec.rs` encoder probe into `ffmpeg_caps.rs` (parallel
    `std::thread::scope`, 5s timeout, `VAAPI_DEVICE`), skipped probing for plain
    SDR Direct Play in `planner.rs`, parallelized metadata loads with
    `tokio::try_join!`, deferred Direct Play `spawn_media_prewarm` by 3s, made
    `ensure_fresh_probe_nonblocking` asynchronous with a scanner-race guard, and
    added a bounded `mtime_ns`-keyed `read_dir` cache in `external.rs`.
  - Web player parallelizes `getItem` + `playback-info` (with `loadSeq` guard,
    `AbortController` timeout, and cached preferences), caches
    `probePlaybackCapabilities`, defers `trickplay.load()`, and prioritizes
    `startDirectSource` ahead of subtitle/font requests on HTTP/1.1.
  - Trimmed unused `sqlx/migrate`, `tower-http/{trace,timeout}`, and direct
    `zstd`/`flate2` deps; added `MALLOC_ARENA_MAX="2"` in `server/nix/module.nix`;
    precomputed FIPS 180-4 SHA-256 static asset ETags in `build.rs`; cleaned
    redundant `+avx512f` from local `.cargo/config.toml` (Nix stays portable);
    added `scripts/bench-direct-play.sh`.
- **Housekeeping (`4ec4ff9`):** dropped `vundabar-desktop` (WebUI is good enough).

### Android

- `vundabar-0.1.9-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `19`, versionName `0.1.9`, 6,358,745 bytes).
- `vundabar-0.1.9-mobile-release.apk.sha256` — SHA-256
  `a868093bb38c027a155ac920b157b83e807a53dbc70ef9e8a5ef50f7dc990b99`.

Built from `a60e752` with `nix build .#mobile-release`
(`/nix/store/28cnpqbw3b06ndb6fsmcznal5g817r37-vundabar-mobile-release-0.1.9`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26).

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`
— same keystore as `0.1.8`–`0.1.2` for seamless in-place upgrades). Back up
`.nix-state/release/` (with `release.env`, mode `0600`, gitignored) so future
releases can upgrade `0.1.9` in place.

**Verification (2026-12-30):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='19'`, `versionName='0.1.9'`,
`targetSdkVersion='36'`, `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`;
`sha256sum -c` passed. Installed in-place and cold-launched on `Smart TV Pro`
(Android 12, `armeabi-v7a`): `Success`, `LaunchState: COLD`, `TotalTime: 2848ms`,
zero `AndroidRuntime:E` / `FATAL EXCEPTION` errors in logcat.

Previous `0.1.8` release artifacts remain in Git history at tag `v0.1.8`.

### Server

The server binary is Nix-first (no standalone binary committed):

- `.#server`: `/nix/store/73pyhfwfnnh5dyyrp5490y7fc5hws9q9-vundabar-server-0.1.9`
- `.#wasm-assets`: `/nix/store/l45hz25nmbqdrka32dgqba6rqwwymscf-vundabar-wasm-assets-0.1.9`
  (raw `183,516` bytes, gzip `78,832` bytes / 21.9% of 350 KiB gate).

**Smoke test (2026-12-30):** launched `vundabar-server 0.1.9` (`git_rev`
`a60e752`) with a temp `VUNDABAR_CONFIG` and temp storage dirs: `/api/v1/health`
returned HTTP 200 with `"version":"0.1.9"`, `"git_rev":"a60e752"`, and persistent
`"instance_id"`; `/js/player/player_view.js` returned HTTP 200 with build-time
SHA-256 `ETag: "43fa78e633e92ca6fb67b6e8a124cd81"` and strict CSP (`If-None-Match`
returned HTTP `304`); `/css/reader_manga.css` returned HTTP 200; `SIGTERM` exited
cleanly with code `0` and truncated both WALs (no `-wal`/`-shm` left behind).

## 0.1.8

Release `0.1.8` adds the bidirectional LZ4-compressed progress sync ring,
Main/Secondary server URL failover with strict `instance_id` verification, and
server-brokered QR Code Quick Connect login across server, Web Shell, and Android:

- **LZ4 Sync Ring (`POST /api/v1/sync/progress`):**
  - Replaced serial N-RTT `TRACK_POOL` replay with a single bidirectional
    `application/vnd.vundabar.lz4` round-trip (`lz4_flex` on server, pure-Kotlin
    `Lz4BlockCodec` on Android — wire-compatible with `compress_prepend_size`),
    with optional `pull_since_ms` delta pull, `BEGIN IMMEDIATE` write
    transactions, batched `IN (...)` ACL/row loads, `DefaultBodyLimit::disable()`
    with capped JSON (8 MiB) / LZ4 (2 MiB) envelopes, 500-entry chunking, and
    404/405 serial fallback.
  - Switched Android `OfflineDatabase` to `PRAGMA synchronous = NORMAL` with
    cached `SQLiteStatement` enqueue and single-transaction `removePendingBatch`;
    moved `ProgressSyncManager.flush()` onto `Dispatchers.IO`.
- **Main / Secondary Server URL Failover:**
  - Persistent UUID v7 `instance_id` in server `library.db` `meta`, returned on
    `GET /api/v1/health`.
  - Android `ServerUrlsCard` under Settings → Account with `Main` / `Secondary`
    URLs and 2-option `Main` / `Secondary` preference toggle, short-timeout
    unauthenticated health probes, `ConnectivityManager.NetworkCallback`
    auto-failover/failback, hard-error `instance_id` + `/auth/me` verification
    before saving or ever sending credentials to a Secondary URL, live SSE
    restart on origin change, and `WatchDownloadManager` using `activeBaseUrl`.
  - `vundabar-external` `/api/v1/health` returns `{"status":"ok","instance_id":"<uuid>"}`
    (still hides `version`, `git_rev`, and `capabilities`) so an external bridge
    URL validates as the same instance; `ServerEndpointSelector` surfaces a clearer
    401/403 hint explaining that `vundabar-external` requires an `allow_external`
    API key rather than a password cookie session.
- **QR Code Quick Connect Login:**
  - Server `QrPairingStore` (`/api/v1/auth/qr/{start,lookup,approve,redeem}`):
    300s TTL, hashed `poll_secret` with constant-time compare, `require_browser_session`
    enforcement on approve (rejects API keys and admin `web` pairing without
    `include_admin`), redacted `Debug` DTOs, safe reverse-proxy path prefixes,
    defaults missing `client_kind` / `device_label` on `/start`,
    and single-use atomic redeem (mints revocable `vnd_...` API key + inherited
    `main_url`/`secondary_url`/`url_preference`/`server_instance_id` for `native`,
    or `HttpOnly` cookie session for `web`).
  - Web Shell `/login`: zero-dependency pure-JS ISO/IEC 18004 SVG QR encoder
    (`qr_svg.js`), `auth_qr.js` panel with `AbortController`, countdown, `429`
    backoff, `forced-color-adjust: none` on SVG, and `#icon-qr` sprite.
  - Android: CameraX `1.4.2` + ZXing `3.5.3` pinned offline in `mobile/deps.json`,
    `QrLoginStep` on `ConnectScreen` (enabled without pre-entering a URL via
    single-shot LAN/Tailscale `QrHandoffReceiver`, rejecting public IPs on the
    approving phone), explicit wire serialization of `client_kind`, `device_label`,
    and `url_preference`, and `QrScanLoginDialog` under Settings → Account (with
    6-char manual fallback, merged `Role.Checkbox` `toggleable` row, 2-button M3
    `AlertDialog`, and scrollable layout).
- **Watch Library Web-Parity Tabs & TV Reader D-pad (`b0f4ad0`):**
  - Series/Anime libraries default to `Series | Genres & Filters | Unwatched | Items`
    with adaptive series cards backed by `GET /api/v1/watch/libraries/{id}/series`
    (Films keep `Items` first); facets moved into `Genres & Filters`.
  - Tiered TV D-pad controls (`TOP_BAR` ↔ `SCRUBBER` ↔ `BOTTOM_ACTIONS`) across
    both Manga and Novel readers: TV defaults to retracted HUD, `CENTER` toggles
    HUD retract/extend, D-pad drives HUD/scrubber when extended and page/scroll
    (with RTL inversion) when retracted, and `BACK` closes sheet → retracts HUD → exits.
- **Watch/Read Switcher & Home Continue Refresh (`f15b2b4`):**
  - Fixed stale `::onSpaceSelected` / `::navigateTop` closures in `AppShell` by
    extracting pure `planSpaceSwitch(...)`, reading live `navController` route and
    `MutableState` holders, and wrapping callbacks with `rememberUpdatedState`.
  - Added silent background refresh on `ON_RESUME`, matching `SseEvent.LibraryUpdated`,
    and offline→online transitions in `WatchHomeViewModel` and `ReadHomeViewModel`
    so `Continue Watching`, `Next Up`, and `Continue Reading` stay current without
    blanking existing shelves.

### Android

- `vundabar-0.1.8-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `18`, versionName `0.1.8`, 6,358,745 bytes).
- `vundabar-0.1.8-mobile-release.apk.sha256` — SHA-256
  `29741fbc2fe3ae116b48e82267a5de57c3f4d16040461c369d9ad17364703300`.

Built from `f15b2b4` (rebuilt `0.1.8` artifact; `v0.1.8` tag moved per tag-move
policy) with `nix build .#mobile-release`
(`/nix/store/kqfxhh2f05l5q5fdwfqnlfpdqgxw5d8d-vundabar-mobile-release-0.1.8`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26). JVM unit tests passed via
`nix build .#mobile-tests --no-link`. Note: CameraX adds
`libimage_processing_util_jni.so` and `libsurface_util_jni.so` alongside
`libandroidx.graphics.path.so` across all four ABIs.

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`
— same keystore as `0.1.7`–`0.1.2` for seamless in-place upgrades). Back up
`.nix-state/release/` (with `release.env`, mode `0600`, gitignored) so future
releases can upgrade `0.1.8` in place.

**Verification (2026-12-30):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='18'`, `versionName='0.1.8'`,
`targetSdkVersion='36'`, `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`;
`sha256sum -c` passed. No `adb` device was attached during verification.

Previous `0.1.7` release artifacts remain in Git history at tag `v0.1.7`.

### Server

The server binary is Nix-first (no standalone binary committed):

- `.#server`: `/nix/store/dq0qk0lhj3w8mkq45gk4xm99hf3ayhj1-vundabar-server-0.1.8`
- `.#wasm-assets`: `/nix/store/6qqib77pd1d0vqd7az3d3ldsnna1b1qr-vundabar-wasm-assets-0.1.8`
  (raw `183,516` bytes, gzip `78,833` bytes / 21.9% of 350 KiB gate).

**Smoke test (2026-12-30):** launched `vundabar-server 0.1.8` (`git_rev`
`a6f7a10`) with a temp `VUNDABAR_CONFIG` and temp storage dirs: `/api/v1/health`
returned HTTP 200 with `"version":"0.1.8"`, `"git_rev":"a6f7a10"`, and persistent
`"instance_id"`; `POST /api/v1/auth/qr/start` with `{"device_label":"TCL Smart TV"}`
(omitted `client_kind`) returned HTTP 200 with `pair_id`, `user_code`, `poll_secret`,
and `ttl_secs: 300`; `SIGTERM` exited cleanly with code `0`.

## 0.1.7

Release `0.1.7` overhauls Watch and Read progress tracking end-to-end with an
fsync-backed write-ahead `TRACK_POOL`, strict timestamp conflict resolution,
3-page / 15s batching with lifecycle flushes, immediate server-overwrite
force-jumps, and removes the Watch player Play/Pause button background:

- **Server & shared crates:** added `client_updated_at` and `force_reset` to
  `ReadProgressUpdate` (matching `WatchProgressUpdate`), extracted shared strict
  `resolve_progress_timestamp` (`client_ts < stored_ts` → keep server; accept
  clamped to `server_now_ms`) in `vundabar-server::progress_sync`, closed the
  concurrent `POST /progress` TOCTOU window via conditional `ON CONFLICT DO UPDATE`
  (re-reading the winning row when `rows_affected() == 0`), and added unit +
  integration tests covering conflict resolution, `force_reset` + future
  timestamp clamping, and concurrent old/new races.
- **Android:**
  - `OfflineDatabase`: upgraded `pending_progress` to `PRAGMA synchronous = FULL`,
    added epoch-gated `checkpointIfDirty()` (`PRAGMA wal_checkpoint(PASSIVE)`),
    monotonic `enqueueProgress` (`WHERE excluded.queued_at >= pending_progress.queued_at`),
    and `removePendingIfNotNewer`.
  - `OfflineStore` / `SyncModels` / `ProgressSyncManager`: removed the 2s
    clock-skew tolerance for strict `<` reconciliation; added
    `ProgressBatchPolicy` (`READ_PAGE_BATCH_SIZE = 3`,
    `SCROLL_BLOCK_BATCH_SIZE = 3`, `MEDIA_INTERVAL_MS = 15_000L`),
    `ProgressResolution`, local-first write-ahead sync with monotonic call-site
    timestamps, non-cancelled app scope, atomic `POST` (no pre-POST `GET`),
    shared `resolvePendingOnOpen` / `writeAheadAndSend` / `enqueueAndSchedule` /
    `applyReadProgressToCard` (0..1 → 0..100 clamped) helpers, retry scheduling on
    401/5xx, and early `flush()` abort on `401`.
  - Readers & Player: 3-page / 3-block-or-15s Read batching with flushes on
    chapter change, neighbor navigation, `ON_PAUSE`/`ON_STOP`, back, and
    `onCleared`; fixed the Watch 5s reporting bug to strictly 15s while playing;
    routed double-tap ±10s, chapter jump, MediaSession seek, and PiP/dispose
    flushes through the non-cancelled scope; immediate force-jump on server
    overwrites with loopback suppression; split `PlayerGestures.kt` (dropping
    `PlayerScreen.kt` to 755 LOC); and removed the background from the Watch
    player Play/Pause button.

### Android

- `vundabar-0.1.7-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `17`, versionName `0.1.7`, 5,714,060 bytes).
- `vundabar-0.1.7-mobile-release.apk.sha256` — SHA-256
  `88900df94474dd91ac3b192115762690e65b4fcc023789957dbe93e070149611`.

Built with `nix build .#mobile-release`
(`/nix/store/951pjbwpg69fw0wdlg1hvq69bg1mavd6-vundabar-mobile-release-0.1.7`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26). JVM unit tests passed via
`gradle :app:testDebugUnitTest`.

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`
— same keystore as `0.1.6` / `0.1.5` / `0.1.4` / `0.1.3` / `0.1.2` for seamless
in-place upgrades). Back up `.nix-state/release/` (with `release.env`, mode `0600`,
gitignored) so future releases can upgrade `0.1.7` in place.

**Verification (2026-12-29):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='17'`, `versionName='0.1.7'`,
`targetSdkVersion='36'`, `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`;
`sha256sum -c` passed. No `adb` device was attached during verification.

Previous `0.1.6` release artifacts remain in Git history at tag `v0.1.6`.

### Server

The server binary is Nix-first (no standalone binary committed):

- `.#server`: `/nix/store/lxgxbyvsm0qdxfsnkq459j41iwzbv0hi-vundabar-server-0.1.7`
- `.#wasm-assets`: `/nix/store/kdb6x4wm4c5xsgw6nblywskbzpafqglp-vundabar-wasm-assets-0.1.7`
  (raw `183,516` bytes, gzip `78,831` bytes / 21.9% of 350 KiB gate).

**Smoke test (2026-12-29):** launched `vundabar-server 0.1.7` (`git_rev`
`9a64a4e`): `/api/v1/health` returned HTTP 200 with `"version":"0.1.7"`,
`/css/reader_manga.css` returned HTTP 200 with cached ETag + strict CSP, and
`SIGTERM` exited cleanly with status `0`. (Tracked `vundabar-data/*.db` restored
afterwards with `git checkout -- vundabar-data/`.)

## 0.1.6

Release `0.1.6` delivers the P1 throughput/memory/security batch, cross-crate
deduplication, the `GET /api/v1/watch/libraries/{id}/series` endpoint (removing
client-side multi-page merging in Web), and Desktop `mpv-state` push events:

- **Server & shared crates:** `CompressionLayer` (skipping SSE, media, images,
  ranges, and pre-compressed formats), cached static ETags, early `304` on
  artwork & trickplay tiles, global trickplay `Semaphore` + cursor pagination +
  batched stale deletes, `MAX_SESSIONS = 32` + tail-seek `ffmpeg.log`, bounded
  streaming subtitles/fonts, targeted `IN (...)` search artwork lookups, drop
  stale search index before rebuild, SQL prev/next Read neighbors, 64 MiB parser
  caps + byte-scanning `rtf.rs`, `KeyedRateLimiter::allow_ref` + idle sweep,
  reusable IPC chunk buffer, `Arc<CachedAuth>` + 4 MiB budget, O(1) theme role
  indexing, `serde_json`-free non-test `vundabar-wasm` (**78,834 B gzipped**,
  down from 89,184 B), `read_exact_at` in `vundabar-probe`, direct byte-slice
  JSON parsing & precomputed sort keys in `vundabar-metadata`, shared
  `client_for_provider`, single-pass `strip_html_to_text`, `ExternalError`
  aligned with `vundabar-types::ErrorCode`, and shared `ffmpeg_bin()`.
- **Web:** manga fetch dedup + `manga_worker.js` `ImageBitmap` leak fix +
  incremental `virtual_grid.js` + batched `offline_ledger.js` + bounded
  `offline_db.js` overlay + `warnOnce` import fix + `read/detail.js` download
  fixes + favorite rollback + zero-copy `Float64Array` in `wasm.js` +
  `ao3_hub.js` `AbortSignal` + `watch/library.js` `/series` endpoint +
  LRU `cssCache` in `theme.js`.
- **Android:** streamed atomic `OfflineStore` downloads, `COUNT(*)`/`latestPending`,
  WAL/cache PRAGMAs, ViewModel `Job` cancellation, async `NovelReaderScreen`
  pagination + `LazyColumn`, `MangaReaderScreen` `webtoon` toggle race fix,
  Coil cache caps (20% RAM / 128 MiB disk), and cached `DeviceMediaCapabilities`.
- **Desktop:** same-origin `get_bytes` auth guard, `on_navigation` origin
  restriction, persistent `mpv` IPC socket, bounded progress retry queue,
  cached SSE client, `mpv-state` Tauri push events (low-freq fallback),
  deduped `absolutize_url`/`check_response`, and stricter `normalize_origin`.

### Android

- `vundabar-0.1.6-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `16`, versionName `0.1.6`, 5,697,676 bytes).
- `vundabar-0.1.6-mobile-release.apk.sha256` — SHA-256
  `5b858ad0449d6782726a44117a605666802a0b4131ce2d09e974c05d82a9921c`.

Built with `nix build .#mobile-release`
(`/nix/store/747yvc718hb1w35x3p2dals841ypmfih-vundabar-mobile-release-0.1.6`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26). Unit tests passed via `nix build .#mobile-tests`
(`/nix/store/c20vg4wj49xgs83wv3pm7am0rbs7pa7h-vundabar-mobile-tests-0.1.6`).

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`
— same keystore as `0.1.5` / `0.1.4` / `0.1.3` / `0.1.2` for seamless in-place
upgrades). Back up `.nix-state/release/` (with `release.env`, mode `0600`,
gitignored) so future releases can upgrade `0.1.6` in place.

**Verification (2026-12-29):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='16'`, `versionName='0.1.6'`,
`targetSdkVersion='36'`, `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`;
`sha256sum -c` passed. No `adb` device was attached during verification.

Previous `0.1.5` release artifacts remain in Git history at tag `v0.1.5`.

### Server & Desktop

The server and desktop binaries are Nix-first (no standalone binaries committed):

- `.#server`: `/nix/store/rzl4p5rjsicaqqh03gw6vsz7w66nwr0k-vundabar-server-0.1.6`
- `.#desktop`: `/nix/store/vixhzvy3m3nnx2vqywvh955990f0qv58-vundabar-desktop-0.1.6`

**Smoke test (2026-12-29):** launched `vundabar-server 0.1.6` (`git_rev`
`19d5e20`, WASM gzip `78,834` bytes / 21.9% of 350 KiB gate) with an isolated temp
`VUNDABAR_CONFIG`: `/api/v1/health` returned HTTP 200 with `"version":"0.1.6"`,
`/css/reader_manga.css` returned HTTP 200 with compression + cached ETag, and
`SIGTERM` exited cleanly with status `0`. `vundabar-desktop --version` printed
`vundabar-desktop 0.1.6`.

## 0.1.5

Release `0.1.5` permits owner-isolated Watch HLS transcoding/remuxing and session
heartbeat/stop over the 3-tier external bridge (when `allowSubprocesses = true`),
allows non-`admin`-scoped `allow_external` API keys on admin accounts, and resolves
the P0 audit batch across server, shared crates, web readers, and Android (7z/EPUB/DOCX
streaming byte caps, DjVu RSS drop & concurrency cap, tool timeouts with kill-on-drop,
async `spawn_blocking` offloads, `list_library_series` SQL tag fix, `SafeHttpClient`
LRU client caching + `Content-Length` pre-check, WASM RGBA cap, AO3 `LazyLock`
selectors & single HTML parse, `io_uring` zero-copy header slices, `novel_flow.js`
`finite` import, `worker.js` `ImageBitmap` pinning/clear/budget guards, SSE 404/401/403
terminal state stopping 5s reconnect loops, offline cache deletion key fix, and
`ReaderViewModel` progress reconciliation & anchor deduplication).

### Android

- `vundabar-0.1.5-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `15`, versionName `0.1.5`, 5,697,676 bytes).
- `vundabar-0.1.5-mobile-release.apk.sha256` — SHA-256
  `3652f7a26dc4e71f52c069dab75b88d14d7700224ef9bb5e32c164cab3cc37e0`.

Built with `nix build .#mobile-release`
(`/nix/store/zhfkc0sxlddgx2c8q6zdradhyhirl8wh-vundabar-mobile-release-0.1.5`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26). Unit tests passed via `nix build .#mobile-tests`
(`/nix/store/y18y6a9zipm6fyaysmc8n89q2pqhkdzl-vundabar-mobile-tests-0.1.5`).

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`
— same keystore as `0.1.4` / `0.1.3` / `0.1.2` for seamless in-place upgrades). Back up
`.nix-state/release/` (with `release.env`, mode `0600`, gitignored) so future
releases can upgrade `0.1.5` in place.

**Verification (2026-12-28):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='15'`, `versionName='0.1.5'`,
`targetSdkVersion='36'`, `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`;
`sha256sum -c` passed. `adb devices` reported no attached devices.

Previous `0.1.4` release artifacts remain in Git history at tag `v0.1.4`.

### Server & Desktop

The server and desktop binaries are Nix-first (no standalone binaries committed):

- `.#server`: `/nix/store/65qj50m0mg817p6fr61j7c6125by046q-vundabar-server-0.1.5`
- `.#desktop`: `/nix/store/9n0d9cw7dlb6x4ckg5rz5n3glvzsg64f-vundabar-desktop-0.1.5`

**Smoke test (2026-12-28):** launched `vundabar-server 0.1.5` (`git_rev`
`01fe4eb`, WASM gzip `89,184` bytes / 24.8% of 350 KiB gate) with an isolated temp
`VUNDABAR_CONFIG`: `/api/v1/health` returned HTTP 200 with `"version":"0.1.5"`,
`/css/reader_manga.css` returned HTTP 200, and `SIGTERM` exited cleanly with
status `0`. `vundabar-desktop --version` printed `vundabar-desktop 0.1.5`.

## 0.1.4

Release `0.1.4` normalizes Retrofit transport, HTTP, and non-JSON errors into
`ApiException` at the single network boundary (fixing crashes on unreachable,
TLS, timeout, `502`/`520..530`, or HTML proxy responses), adds **Use External
Vundabar Login** (`GET /api/v1/health` + Bearer `GET /api/v1/auth/me`) with
automatic 404 fallback on mobile, adds the matching external-login button and
API-only `has_web_ui()` guard on desktop, and exposes the **Allow external
bridge access** (`allow_external`) toggle and **External** badge on Web and
Mobile API key management.

### Android

- `vundabar-0.1.4-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `14`, versionName `0.1.4`, 5,697,676 bytes).
- `vundabar-0.1.4-mobile-release.apk.sha256` — SHA-256
  `e8dc16d91d1165a998fdc6c90efd780caa1105a83bb72fd831f0ba07d191d8de`.

Built with `nix build .#mobile-release`
(`/nix/store/sxqh2xqa98f6gkigc7ig7gfvf3161sa9-vundabar-mobile-release-0.1.4`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26).

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`
— same keystore as `0.1.3` / `0.1.2` for seamless in-place upgrades). Back up
`.nix-state/release/` (with `release.env`, mode `0600`, gitignored) so future
releases can upgrade `0.1.4` in place.

**Verification (2026-12-28):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='14'`, `versionName='0.1.4'`,
`targetSdkVersion='36'`, `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`;
`sha256sum -c` passed. `adb devices -l` reported no attached devices.

Previous `0.1.3` release artifacts remain in Git history at tag `v0.1.3`.

### Server & Desktop

The server and desktop binaries are Nix-first (no standalone binaries committed):

- `.#server`: `/nix/store/w0mrchhp8zqxixxj8m0slm4h4ackbvi5-vundabar-server-0.1.4`
- `.#desktop`: `/nix/store/kr8rlhi41vimmj2crghr327fgg2f7idn-vundabar-desktop-0.1.4`

**Smoke test (2026-12-28):** launched `vundabar-server 0.1.4` (`git_rev`
`e53b55e-dirty`, WASM gzip `88,416` bytes) with an isolated temp
`VUNDABAR_CONFIG`: `/api/v1/health` returned HTTP 200 with `"version":"0.1.4"`,
`/css/reader_manga.css` returned HTTP 200, and `SIGTERM` exited cleanly with
status `0`. `vundabar-desktop --version` printed `vundabar-desktop 0.1.4`.

## 0.1.3

Release `0.1.3` replaces the Linux GPUI desktop shell with a standalone Tauri 2
WebKitGTK wrapper loading the live server Web UI plus native `mpv` JSON IPC
bridge, enables WebKitGTK hardware-accelerated smooth scrolling, fixes the
virtual grid double `topOffset` bug, optimizes DOM/CSS animations across
`desktop/` and `web/`, and adds AO3 special-character tag query routing.

### Android

- `vundabar-0.1.3-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `13`, versionName `0.1.3`, 5,697,676 bytes).
- `vundabar-0.1.3-mobile-release.apk.sha256` — SHA-256
  `61a5f0cb64d9cccc0b72d456aa2465a093e907462f6cd73486b28f2c6b028a05`.

Built with `nix build .#mobile-release`
(`/nix/store/rgc71h4h6k6iprm5ksqdhgzh6icn7977-vundabar-mobile-release-0.1.3`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26).

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`
— same keystore as `0.1.2` for seamless in-place upgrades). Back up
`.nix-state/release/` (with `release.env`, mode `0600`, gitignored) so future
releases can upgrade `0.1.3` in place.

**Verification (2026-12-28):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='13'`, `versionName='0.1.3'`,
`targetSdkVersion='36'`, `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`;
`sha256sum -c` passed. No `adb` binary/device was installed on this host.

Previous `0.1.2` release artifacts remain in Git history at tag `v0.1.2`.

### Server & Desktop

The server and desktop binaries are Nix-first (no standalone binaries committed):

- `.#server`: `/nix/store/vv5dbiyp7igk4gw8q3dhwb8hgwy6dhfy-vundabar-server-0.1.3`
- `.#desktop`: `/nix/store/pfjyl8jrkvan5maf5i309i8vvvsvwbxg-vundabar-desktop-0.1.3`

**Smoke test (2026-12-28):** launched `vundabar-server 0.1.3` (`git_rev`
`7e039e4`, WASM gzip `88,418` bytes) with an isolated temp `VUNDABAR_CONFIG`:
`/api/v1/health` returned HTTP 200 with `"version":"0.1.3","git_rev":"7e039e4"`,
`/css/components.css` and `/js/core/virtual_grid.js` returned HTTP 200, and
`SIGTERM` exited cleanly with status `0`. `vundabar-desktop --version` printed
`vundabar-desktop 0.1.3`.

## 0.1.2

Release `0.1.2` adds the 3-tier isolated external bridge (`vundabar-external` ↔
`vundabar-internal` ↔ `vundabar-server`) with opt-in `allowAdmin` support,
prev/next episode controls with up-next banner and force-landscape playback,
and cross-codebase `/inherit` deduplication and bug fixes across server, web,
and mobile.

### Android

- `vundabar-0.1.2-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `12`, versionName `0.1.2`, 5,697,676 bytes).
- `vundabar-0.1.2-mobile-release.apk.sha256` — SHA-256
  `26005e975bd8f3dde7e73750377666f003f0e3bcba293ead2b1037fa401f11c2`.
- Debug APK (`.#mobile`): `/nix/store/pdalb2yzf7r5a4332mxb9xqhi2v0l977-vundabar-mobile-0.1.2`

Built with `nix build .#mobile-release`
(`/nix/store/h1pqs5r8i5w0c1rvz8zpiwx70wijnv27-vundabar-mobile-release-0.1.2`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26).

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, 10,000 days, `CN=Vundabar, OU=Mobile, O=Vundabar`;
certificate SHA-256 `549fabf7cb7d1cfcf78ce42ceb6ed4bc9587b52fa139fbf320dccd5cb0645b72`).
This is a **new** keystore (the `0.0.4`–`0.1.1` key was absent on this host), so
devices with `0.1.1` installed must uninstall before installing `0.1.2`.
Back up `.nix-state/release/` (with `release.env`, mode `0600`, gitignored) so
future releases can upgrade `0.1.2` in place.

**Verification (2026-12-28):** `apksigner verify --verbose --print-certs` passed
(`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='12'`, `versionName='0.1.2'`,
`targetSdkVersion='36'`, `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`;
`sha256sum -c` passed. No `adb` binary/device was connected on this host.

Previous `0.1.1` release artifacts remain in Git history at tag `v0.1.1`.

### Server & External Bridge

The server and bridge binaries are Nix-first (no standalone binaries committed):

- `.#server`: `/nix/store/mxnk9cj241lp92pcyvcabg7pmzhczdqq-vundabar-server-0.1.2`
- `.#server-compat`: `/nix/store/j7m9x3zx8dzrirxb6vv3bf59maaiayd3-vundabar-server-compat-0.1.2`
- `.#vundabar-internal`: `/nix/store/l34pxmiy99wxifvdbxnp4734fpgm2132-vundabar-internal-0.1.2`
- `.#vundabar-external`: `/nix/store/sbmnr6xsin2sfp0k13hc1qcq6pcl3i3y-vundabar-external-0.1.2`

**Smoke test (2026-12-28):** launched `vundabar-server 0.1.2` (`git_rev`
`a5cc97d`) with an isolated temp `VUNDABAR_CONFIG`: `/api/v1/health` returned
HTTP 200 with `"version":"0.1.2","git_rev":"a5cc97d"`,
`/css/reader_manga.css`, `/js/core/api_helpers.js`, and
`/js/readers/reader_math.js` returned HTTP 200, and `SIGTERM` exited cleanly
with status `0`.

## 0.1.1

Release `0.1.1` patches Google TV / remote player HUD retraction: the player
overlay now auto-retracts after 5 seconds of playback idle (resetting on any
remote/touch input and returning focus cleanly to the player root), and pressing
**Down** from any button in the bottom player bar (`Next ch.`, `Subtitles`,
`Audio`, `Speed`, `Aspect`, `Settings`) retracts the HUD immediately.

### Android

- `vundabar-0.1.1-mobile-release.apk` — **signed** R8-minified,
  resource-shrunk universal release APK (`dev.vundabar.mobile`, versionCode
  `11`, versionName `0.1.1`, 5,652,620 bytes, including 6 bundled reading font
  families).
- `vundabar-0.1.1-mobile-release.apk.sha256` — SHA-256
  `e13b02d0272f18da02948fbde1ce2a2900c14b48e17ac39e8034418666a180df`.

Built with `nix build .#mobile-release` (`/nix/store/6fgh3il7659b8s024kgcaqk9ychwaadw-vundabar-mobile-release-0.1.1`),
then signed with `nix run .#publish-mobile-release` (APK Signature Scheme v2 + v3;
v1 is unused because minSdk is 26) using the local release keystore.

**Signing key (local, never committed):** `.nix-state/release/vundabar-release.jks`
(PKCS12, alias `vundabar`, RSA-4096, valid until 2054-05-13; certificate
SHA-256 `6d32df74444c9004f2eb1a59b5c900294cab16427172b6906870a80b017d7f1b` —
same key as `0.0.4`–`0.1.0` for seamless in-place upgrades).
The matching `VUNDABAR_RELEASE_*` variables live in
`.nix-state/release/release.env` (0600, gitignored):

```sh
source .nix-state/release/release.env
nix run .#publish-mobile-release      # signs and writes releases/<name>.apk + .sha256
```

**Back up `.nix-state/release/`**: losing this keystore means future release
APKs cannot upgrade this install in place (uninstall/reinstall would be
required).

**Verification (2026-12-27):** `gradle :app:testDebugUnitTest` passed
(189 tests across 19 classes, 0 failures); `apksigner verify --verbose --print-certs`
passed (`Verifies`, v2 + v3, RSA-4096); `aapt2 dump badging` confirmed
`dev.vundabar.mobile`, `versionCode='11'`, `versionName='0.1.1'`,
`native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`.
No USB adb device was connected at packaging time, so live `adb install` was
skipped for `0.1.1`.

### Server

The server is Nix-first: no standalone binary is committed here because the
`vundabar-server` package wraps runtime tools (ffmpeg, mupdf, djvulibre, unrar)
and libraries from the Nix store (runtime closure ≈ 409 MiB).

```sh
nix build .#server          # -> /nix/store/<hash>-vundabar-server-0.1.1
nix build .#server-compat   # -> /nix/store/<hash>-vundabar-server-compat-0.1.1
```

Release `v0.1.1` was built as:
- `.#server`: `/nix/store/8lcdlv1wv8m63hd128md2lym63jm1cqh-vundabar-server-0.1.1`
- `.#server-compat`: `/nix/store/cqh5a4zxm7vnznvl9a4r9y00b00d8623-vundabar-server-compat-0.1.1`

(`vundabar-server 0.1.1`, revision `dafbae0`, embedded Web Shell + WASM gzip
88,414 bytes) and smoke-tested with an isolated temp `VUNDABAR_CONFIG`:
`/api/v1/health` reported `{"status":"ok","version":"0.1.1","git_rev":"dafbae0",...}`,
`/css/reader_manga.css`, `/js/readers/novel_search.js`, and
`/js/player/hls_adapter.js` returned HTTP 200, and `SIGTERM` shut it down
cleanly (exit 0).

Previous `0.1.0` release artifacts remain in Git history at tag `v0.1.0`.
