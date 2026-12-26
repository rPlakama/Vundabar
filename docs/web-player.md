# Web Player Engineering Notes

This document records the behaviour research, design decisions, and module
layout behind the Watch player (`/watch/play/:id`). The API contract lives in
[docs/api.md](api.md); the Web Shell design rules live in
[docs/web-shell.md](web-shell.md).

The current implementation is the **full-timeline VOD HLS + `hls.js` +
`jassub`/libass** rework described in `WEB_PLAYER_REWORK_PLAN.md`. It replaces
the earlier hand-rolled MSE event-playlist loader (`hls_mse.js`) and the
browser `<track>` subtitle loader.

## 1. Research inputs and clean-room boundary

The original player work started from a behavioural study of how Jellyfin's
player and several open-source web players handle real-world playback:

- **Jellyfin (behavioural reference only):** server-side device/capability
  negotiation with structured fallback reasons; preferred audio/subtitle
  languages and subtitle modes; per-item track state and continuity; subtitle
  offset/appearance; Up Next countdown; Media Session and picture-in-picture;
  explicit session/progress lifecycle; typed HLS error handling. The
  full-timeline VOD HLS layout (`stream.m3u8`, `init.mp4`, `seg_NNNNN.m4s`,
  `-copyts`/`-start_at_zero`, `-start_number`, `SIGSTOP`/`SIGCONT` throttling,
  keyframe-aligned copy segments where possible) follows the same published
  behaviour.
- **Third-party runtime libraries (pinned, vendored, not copied into our
  source):**
  - **`hls.js` 1.7.5** (Apache-2.0) — MSE playback, fMP4 passthrough remuxing,
  buffer management, gap/stall recovery and retry policies.
  - **`jassub` 2.5.39** (libass WASM + Web Worker; LGPL-2.1-or-later and
  bundled font/WASM licences) — anime-grade ASS/SSA typesetting with MKV font
  attachments. 2.5.39 replaced the plan's 1.8.8: 1.8.8's classic worker uses
  embind `new Function`, which the strict CSP (`script-src 'self'
  'wasm-unsafe-eval'`, no `'unsafe-eval'`) blocks; 2.5.39's bundled worker
  runs under the unchanged CSP with both its modern (SIMD) and legacy WASM
  paths observed working in Chromium.
  Both are fetched by Nix with fixed SHA-256 hashes and staged at `/vendor/`
  (see `flake.nix` `web-vendor-assets`). No source, SQL, CSS, or JavaScript
  was copied from the local reference clones (`Luthesca/`, `ivikwe/`,
  `Musika/`, `jellyfin/`); all Vundabar-owned code is implemented against the
  existing primitives (`components.js`, `overlays.js`, M3 tokens,
  `PlaybackEngine` API/events).

## 2. Architecture

### 2.1 Server: full-timeline VOD HLS

`POST /api/v1/watch/items/{id}/playback-info` still negotiates the tier
(`direct_play`, `remux`, `audio_transcode`, `hw_transcode`, `sw_transcode`).
For every HLS tier the server creates a session under
`transcode_dir/<session_id>/` and returns:

- `hls.master_url` — static master playlist pointing at `stream.m3u8`;
- `hls.playlist_url` — a **pre-computed VOD media playlist** served
  immediately, before FFmpeg starts;
- `hls.session_id`, `hls.codecs`, `hls.segment_format = "fmp4"`;
- `hls_start_ms = 0` (retained for wire compatibility; the client now maps
  `video.currentTime` directly to movie time).

The VOD playlist uses a fixed **6-second target segment duration**:

```m3u8
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:6
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-PLAYLIST-TYPE:VOD
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-MAP:URI="init.mp4"
#EXTINF:6.000000,
seg_00000.m4s
...
#EXTINF:<remainder>,
seg_<last>.m4s
#EXT-X-ENDLIST
```

`total_segments = ceil(duration_ms / 6000)` and the final segment carries the
exact remainder, except that a tiny end-of-container tail up to **250 ms** is
folded into the previous segment. AAC priming routinely makes an exactly
30.0 s stream probe as 30.021 s, while FFmpeg's fMP4 muxer writes only five
segments; declaring a 21 ms sixth segment would make hls.js request a file
that never exists. 30.021 s therefore yields five 6.0 s segments; real
remainders (e.g. 160.021 s → 26 × 6 s + 4.021 s) stay exact. Playlists are
never rebased, so `video.currentTime` is the movie timestamp end-to-end.
`master.m3u8` and `stream.m3u8` never start FFmpeg and never wait for a
segment.

**On-demand segment runner (`watch/playback/vod_runner.rs`)** owns the FFmpeg
child per session:

- Requests for `init.mp4` and `seg_NNNNN.m4s` create the session directory's
  runner lazily. Existing complete segments are streamed from disk with
  `Cache-Control: private, max-age=3600`; `init.mp4` is small and read under
  the runner lock so a concurrent restart cannot expose a half-written file.
- A missing segment is produced by spawning FFmpeg with
  `-start_number N` and `-ss (N * 6)` before `-i` (and `-noaccurate_seek` for
  copy-video + AAC-audio). A request within the current run's lookahead window
  (`N >= active_start_seg && N <= highest_ready_seg + 3`) waits for the child
  and resumes it (`SIGCONT`) when the throttle had parked it. A seek outside
  the window, a forward gap, a hole, or an exited/parked child restarts FFmpeg
  at `N` (`-start_number N`). The wait is bounded (15 s) and maps to a typed
  `503 service_unavailable` with `details.state = "starting"` and
  `retry_after_ms`; capacity exhaustion maps to `details.state =
  "at_capacity"`; a non-zero FFmpeg exit maps to `details.state = "failed"`
  after the log tail is recorded server-side.
- **Segment completion safety:** FFmpeg runs with
  `-hls_flags independent_segments+temp_file` and writes its internal playlist
  to `{dir}/ffmpeg.m3u8`. A segment is served only once it is complete
  (`temp_file` rename landed; the runner additionally requires the internal
  playlist to list it, the next segment to exist, or a clean child exit). The
  internal playlist is never exposed; clients only see the pre-computed VOD
  playlist.
- **Timestamps (`ffmpeg.rs`):** `-copyts -avoid_negative_ts disabled` (plus
  `-start_at_zero` for video stream copy) keeps each segment on the real movie
  timeline: a run started at segment `N` writes PTS/DTS starting at `N * 6`
  seconds. `hls.js`'s fMP4 passthrough remuxer maps the playlist fragment
  start onto the segment `tfdt`, so B-frame DTS offsets and keyframe offsets
  stay aligned with the VOD timeline.
- **Video keyframes:** `libx264` uses `-sc_threshold 0`, `-x264-params
  open_gop=0` and `-force_key_frames expr:gte(t,n_forced*6)`; hardware
  encoders use a fixed 144-frame GOP (6 s at the 24 fps fallback; the DB does
  not store a per-stream frame rate yet) plus their IDR-forcing flags
  (`-forced-idr 1 -no-scenecut 1` on NVENC, `-idr_interval 0` on VAAPI), so
  transcoded segments are independently decodable on 6 s boundaries.
- **Throttling and pruning:** the 1 s sweeper computes
  `ahead = highest_ready_seg - last_requested_seg`. At 15 segments (~90 s)
  ahead it sends `SIGSTOP` to the FFmpeg child; at 8 segments (~48 s) or on a
  request near the head it sends `SIGCONT`. Segments with
  `K + 8 < last_requested_seg` are deleted, bounding `transcode_dir` to roughly
  150 s of media even for a multi-hour 4K remux. `init.mp4` is never deleted.
- **Two-tier idle expiry:** after **90 s without a segment/init request** the
  FFmpeg child is parked (killed, permit released) but the session metadata
  and on-disk segments stay alive for **30 minutes** (`SESSION_IDLE_TIMEOUT_MS`).
  A pause of 15 minutes therefore uses 0 % CPU and 0 encode slots; pressing
  Play transparently restarts FFmpeg at the next requested segment. Session
  metadata is reaped after 30 minutes without any session access; a heartbeat
  refreshes metadata only and does not keep the FFmpeg child alive.
- **Limits:** `COPY_CONCURRENCY = 4` (copy/audio-remux) and
  `ENCODE_CONCURRENCY = 2` (video encode); all temp files stay strictly under
  `transcode_dir/<session_id>/` (mode 0700). Library roots remain read-only.

### 2.2 Web player: `hls.js` on a single real timeline

The `PlaybackEngine` public API and event contract are unchanged (the M3
chrome, timeline, controls, shortcuts, stats, Up Next and menus still consume
the same events).

- **Modes:** `direct` (native MP4/WebM via `direct_url`), `hls-js`
  (`/vendor/hls.mjs` via `HlsJsAdapter`), and `hls-native` as a fallback only
  when MSE is unavailable while `canPlayType('application/vnd.apple.mpegurl')`
  is truthy (e.g. iOS Safari without MSE). Chromium may answer `"maybe"` to
  `canPlayType` even when it can play HLS natively; MSE availability wins so
  `hls.js` owns the full-timeline VOD path in Chromium.
- **`hls_adapter.js`** configures `hls.js` with `enableWorker: false` (no blob
  workers under the strict `worker-src 'self'` CSP), `startPosition` from the
  negotiated resume point, `maxBufferLength: 30`, `maxMaxBufferLength: 60`,
  `backBufferLength: 30`, `maxBufferSize: 60 MB`, and tuned
  `fragLoadPolicy`/`manifestLoadPolicy`/`playlistLoadPolicy` retries
  (`maxTimeToFirstByteMs` above the server's 15 s segment wait). Fatal HLS
  errors are classified: `404` → expired session (renegotiate at the exact
  current position), `401/403` → auth, transient network/5xx → bounded
  reconnect, `MEDIA_ERROR` → one `recoverMediaError()` attempt before a
  media/codec escalation. Recovery never mutates `currentTime` to fake a
  resume.
- **One timeline:** `getPositionMs()` is `video.currentTime * 1000` (only an
  in-flight explicit seek or renegotiation temporarily reports the requested
  target); `getDurationMs()` is `max(info.duration_ms, video.duration * 1000)`;
  `getBufferedEndMs()` is the contiguous buffered end at the playhead. All
  `baseMs`/`_mediaStartSec` rebasing, the custom gap bridge and the
  rebuffer-pause hack are gone; `hls.js` owns gap handling and eviction.
- **Pause/unpause is pure media state:** `pause()` calls `video.pause()`;
  `play()` calls `video.play()`. Neither tears down the source, touches
  `currentTime`, nor renegotiates while the source is healthy. The old
  "expired after 45 s → reconnect on play" jump is gone.
- **Seeking is one path for every mode:** set `video.currentTime = targetMs /
  1000`. For `direct`/`hls-native` this is the native seek; for `hls-js`,
  `hls.js` cancels the in-flight fragment, requests `seg_NNNNN.m4s`, and the
  server runner transparently restarts FFmpeg at `-start_number N` when needed.
  No new `PlaybackInfo`/session is created for a seek. Rapid ±10 s presses
  still accumulate against a pending target and commit with a short debounce.
- **Renegotiation is recipe-only:** initial mount, audio track selection,
  quality cap, burn-in subtitle selection/removal, fatal codec escalation
  (`_forceTranscode`/`_forceSoftware`) and manual retry. A renegotiation starts
  a new session at the current position.
- **Ended/replay:** ending flushes watched progress but keeps the session
  metadata; replay seeks to `0` and the runner transparently re-encodes from
  segment 0 if its files were pruned. Leaving the player (`prepareExit`) stops
  the session with a keepalive request.
- **Heartbeat:** `PlaybackSession` continues to beat every 15 s while the page
  is visible and stops when hidden; session metadata now survives 30 minutes,
  so pausing in a background tab does not burn a renegotiation on return.
  Normal background-tab resume relies on `hls.js`/the media element; only a
  real `video.error`, a closed adapter, or a `404` session expiry triggers a
  fresh negotiation at the recorded position.
- **Recovery policy:** `player_recovery.js` keeps the bounded decision matrix
  (hardware → software, copy → transcode, session renewal, transient reconnect,
  terminal error card) and now receives typed errors from the adapter. The
  recovery runner resumes from the live media position when available and
  falls back to the recorded target after teardown.

### 2.3 Subtitles: fast text, raw ASS + fonts, and image burn-in

- **Server extraction (`subtitles.rs`):** embedded text extraction and raw
  extraction run FFmpeg with `-vn -an -dn` (never decode video/audio while
  demuxing subtitles), a 120 s timeout, and single-flight deduplication per
  `(media_file_id, stream_index, format)` so concurrent requests share one
  FFmpeg process. Cache files live under `cache_dir/subtitles`; external
  siblings stay inside the canonical library root. The WebVTT sanitizer accepts
  BOM/CRLF, cue settings, `NOTE`/`STYLE`/`REGION` blocks and FFmpeg's
  ASS→WebVTT output while still stripping scripts and `on*` attributes.
- **DTO:** `SubtitleTrackDto` carries `codec`, `url` (WebVTT; used for
  fallback and text tracks), `raw_url` (`...?format=raw`, set for ASS/SSA) and
  `requires_burn_in`. `PlaybackInfo.fonts` lists MKV font attachments as
  `/api/v1/watch/fonts/{media_file_id}/{attachment_index}`.
- **SRT/WebVTT (`subtitle_fetch.js` + `player_tracks.js`):** the controller
  fetches `track.url` with same-origin credentials, retries transient
  `429/502/503/504`/network failures with backoff, parses WebVTT itself, and
  adds real `VTTCue` objects to a JS-created `TextTrack`
  (`video.addTextTrack('subtitles', …)`). This replaces `<track src>`: fetches
  are abortable, retries are possible, and cue timing offsets can be applied
  live. Cue offset is positive = later, clamped to ±10 s in 100 ms steps.
- **ASS/SSA (`ass_renderer.js`):** the first ASS selection lazily imports
  `/vendor/jassub.es.js`. Raw ASS is fetched from `raw_url` with the same
  retry policy and rendered by `libass` WASM. All JASSUB 2.5.39 worker/WASM
  URLs are passed explicitly: `workerUrl: /vendor/jassub-worker.js`,
  `wasmWorkerUrl: /vendor/jassub-worker-legacy.js` (classic WASM),
  `wasmUrl: /vendor/jassub-worker.wasm`, `modernWasmWorkerUrl:
  /vendor/jassub-worker-modern.js` and `modernWasmUrl:
  /vendor/jassub-worker-modern.wasm` (SIMD). No blob workers and no remote
  fetches are used. MKV font URLs are passed via `fonts`, with the vendored
  `default.woff2` as the `liberation sans` fallback (`queryFonts: false`
  avoids browser-local-font permission prompts). The renderer canvas is
  destroyed and the worker terminated on track switch/off/exit. A
  jassub/worker init failure falls back to the WebVTT URL, then to a track
  error.
  `jassub`'s `timeOffset` is added to `video.currentTime`, so the player passes
  `-offsetMs / 1000` to delay subtitles by a positive offset.
- **Image subtitles (PGS/VobSub/DVD/DVB):** `requires_burn_in: true` tracks are
  selectable in the picker. Selecting one renegotiates `PlaybackInfo` with
  `subtitle_stream_index`, which forces a video transcode and overlays the
  image subtitle into the encoded frames (`-filter_complex` overlay with
  hardware upload when applicable). Turning burn-in off or switching to a
  text track renegotiates back (`subtitle_stream_index = -1` or the text
  index), restoring DirectPlay/Remux when otherwise possible. Timing offset and
  caption style are disabled for burn-in because the server renders those
  cues; the picker shows `Burn-in · server transcode`.
- **Failure handling:** a text/ASS load failure is recorded per stream index
  and reported through `onError`; the engine clears the selection and shows a
  non-blocking notice, never a permanent `<track>` error lockout. Slow cold
  extractions surface a loading state (`subtitleLoading`) in the picker/OSD
  without blocking playback.
- **Selection rules:** explicit stream index > preferred language > default
  flags > first track; auto modes (`auto`, `always`, `forced`) never
  auto-select image subtitles. Explicit burn-in indices are accepted and
  force a transcode.

### 2.4 Preferences, Up Next, platform, chrome and accessibility

These surfaces are unchanged from the previous player and remain covered by
the existing audit/tests:

- **Account defaults** (`Settings → Playback`): preferred audio/subtitle
  language, subtitle mode, auto-play-next, stored in `account_settings` under
  `watch.playback.preferences`; no schema migration. **Device-local
  preferences:** volume/muted, quality cap, subtitle offset, caption style,
  stored in `localStorage`. Track choices carry across Up Next through a
  one-shot `sessionStorage` handoff.
- **Up Next:** non-modal pre-end card, 10 s cancelable countdown, Play now /
  Dismiss, ended card with Replay / Next / Details; Next writes the track
  handoff and calls `prepareExit` before navigating.
- **Platform:** Media Session metadata/actions, picture-in-picture from More,
  Wake Lock while playing/visible, fullscreen with the iOS native-video
  fallback; all feature-detected and cleaned up.
- **Chrome:** More menu (quality, chapters, Stats for Nerds, PiP, shortcuts),
  native `<dialog>` focus trap/restore, in-place stats updates, OSD pill,
  keyboard shortcuts (Space/K, arrows, Shift+arrows, M, F, C, P, G/H, speed,
  PageUp/PageDown, `?`, 0–9, Escape), automatic subtitle style presets and
  WCAG 2.2 AA touch/focus/reduced-motion behaviour.

## 3. Module map

| Module | Responsibility |
| :--- | :--- |
| `web/js/player/hls_adapter.js` | Dynamic `/vendor/hls.mjs` loader, strict-CSP config, typed error classification, retry policies. |
| `web/js/player/playback_engine.js` | Public state machine/API: play intent, real-timeline seek, source selection, subtitle burn-in switching, progress/session integration. |
| `web/js/player/player_negotiation.js` | `PlaybackInfo` request, capability/preference payload, direct/native-HLS/hls.js startup, stale-token handling. |
| `web/js/player/player_video_events.js` | `<video>` event bridge into engine state transitions. |
| `web/js/player/player_media_clock.js` | Pure buffered/time helpers on the single real timeline. |
| `web/js/player/player_media_waiters.js` | Abortable event waiters and direct/native-HLS/hls.js startup helpers. |
| `web/js/player/player_recovery.js` / `_runner.js` | Pure failure classification/decision matrix; bounded recovery and terminal errors. |
| `web/js/player/player_session.js` | PlaybackInfo transport, session adoption, visible-page heartbeat, keepalive stop. |
| `web/js/player/player_capabilities.js` | Feature/codec probes used for negotiation. |
| `web/js/player/player_preferences.js` | Account cache/load/save, device prefs, track handoff, option tables. |
| `web/js/player/subtitle_fetch.js` | Same-origin fetch with retry/abort, WebVTT parser, cue-offset helpers. |
| `web/js/player/player_tracks.js` | `TrackController`: VTT `VTTCue`, ASS→jassub dispatch with VTT fallback, burn-in marking, cue offset/error/loading state. |
| `web/js/player/ass_renderer.js` | Lazy `jassub` 2.5.39 wrapper with explicit `/vendor/` worker/wasm URLs (modern + legacy), fonts, offset sign, teardown. |
| `web/js/player/track_picker.js` | Audio/subtitle dialog; burn-in selectable with meta note and disabled timing/style. |
| `web/js/player/player_actions.js` | Preferences/quality/subtitle timing/chapters/speed, More/chapter/shortcut dialogs, track picker, Up Next handoff. |
| `web/js/player/player_stage.js` | Loading/error/ended presentation, state labels, announcements, stats rendering. |
| `web/js/player/player_view.js` | Route lifecycle and controller wiring. |
| `web/js/player/player_controls.js` | Transport/control listeners, speed menu, touch tap semantics, overlay idle. |
| `web/js/player/player_shortcuts.js` | Global keyboard shortcuts and target guards. |
| `web/js/player/player_timeline.js` / `trickplay.js` | Scrub/seek UI, chapter markers, previews. |
| `web/js/player/player_next_up.js` | Pre-end card, ended countdown, ended actions. |
| `web/js/player/player_platform.js` | Media Session, PiP, Wake Lock, fullscreen fallback. |
| `web/js/player/player_a11y.js` | Live announcer and first-focus helper. |
| `web/js/player/player_chrome.js` / `player_stats.js` | Static DOM and in-place stats updates. |
| `web/js/player/player_menus.js` | More menu, chapters dialog, shortcut reference dialog. |
| `web/css/player.css` | Player chrome/caption styles; existing M3 tokens only. |

Server-side modules live in
`server/crates/vundabar-server/src/watch/playback/`: `planner.rs`,
`selection.rs`, `hls.rs` (VOD playlist + routes), `vod_runner.rs` (on-demand
FFmpeg runner, throttle, pruning), `sessions.rs` (registry, sweeper, two-tier
idle), `ffmpeg.rs` (flags/keyframes/burn-in overlay), `subtitles.rs`
(extraction/cache/raw/fonts), `external.rs` (track discovery), `codec.rs`,
`direct.rs`, `download.rs`, `preferences.rs`.

Vendored runtime assets are supplied by the Nix `web-vendor-assets`
derivation and staged into `server/crates/vundabar-server/build.rs` → embedded
`/vendor/`:

```text
/vendor/hls.mjs                 hls.js 1.7.5 ESM build
/vendor/jassub.es.js            jassub 2.5.39 ESM wrapper (esbuild bundle)
/vendor/jassub-worker.js        jassub module worker entry (esbuild bundle)
/vendor/jassub-worker-legacy.js classic worker for the non-SIMD WASM path
/vendor/jassub-worker.wasm      libass WASM (legacy/non-SIMD)
/vendor/jassub-worker-modern.js modern worker (SIMD)
/vendor/jassub-worker-modern.wasm libass WASM (SIMD)
/vendor/default.woff2           fallback font ("liberation sans")
/vendor/licenses/…              upstream licence texts + third-party notices
```

They are never committed to Git; `scripts/check-modularity.sh` therefore never
sees them, and `web/vendor/*` is excluded from its file scan.

## 4. Decisions and non-goals

- **`hls.js` instead of a hand-rolled MSE stack:** the previous loader owned
  buffering, eviction, gap detection, MSE timebase rebasing and recovery; the
  event-playlist + `baseMs` design produced forward jumps, 2–10 s seek drift
  and expensive failure modes. `hls.js` is a mature, pinned, self-hosted
  dependency whose fMP4 passthrough path matches the server's full-timeline
  VOD output. `enableWorker: false` keeps strict CSP (`worker-src 'self'`) with
  negligible cost for fMP4 passthrough; no CDN or blob workers are used.
- **Server-side full-timeline VOD:** playlists are deterministic from
  `duration_ms`, so seeks, pause/unpause and background-tab resumes never
  rebase the media clock. Segment generation is lazy and bounded so startup
  does not wait for a full transcode.
- **`jassub` for ASS/SSA:** libass is the only credible way to render anime
  typesetting (styles, positioning, karaoke, embedded fonts). WebVTT remains
  the fallback and the representation for SRT/WebVTT. Common text subtitles
  stay on native `VTTCue` (no WASM cost).
- **Burn-in for image subtitles:** PGS/VobSub cannot be represented as WebVTT;
  selecting one forces a server transcode and overlay. The picker makes the
  cost explicit.
- **No new database migration:** playback preferences, session metadata and
  subtitle caches continue to use existing tables/dirs.
- **No adaptive multi-rendition HLS / ABR:** the planner still emits one
  rendition per session; the quality ceiling renegotiates a new session.
  `hls.js` is configured for a single level.
- **Known limitation — sparse-GOP stream copy:** stream copy cannot cut a
  non-keyframe boundary. The VOD playlist assumes 6 s boundaries, so sources
  whose keyframes do not land on 6 s multiples (e.g. constant 5 s GOP) can
  produce longer first fragments when remuxing. Files with 1–2 s or otherwise
  6 s-aligned keyframes remux exactly; transcode tiers always force 6 s IDR
  boundaries. This matches the plan's Jellyfin-style fixed-6 s VOD contract
  and is called out for future keyframe-aware playlist work.
- **Known limitation — trailing audio beyond video:** the VOD playlist is
  derived from the container duration. If audio continues more than 250 ms
  past the last video frame, FFmpeg's fMP4 HLS muxer cleanly exits without
  writing that final audio-only segment; requesting it returns `404` with
  `details.state = "end_of_stream"` instead of respawning. The browser
  adapter currently treats every `404` as an expired session, so such a file
  can end with a recovery error rather than the ended card. Media whose
  remainder is real content (e.g. 160.021 s → 4.021 s tail) produces the tail
  segment normally. A dedicated client-side `end_of_stream` → ended path is a
  follow-up; the server contract is already tested.
- **Other non-goals:** HDR tone-mapping controls, per-item track memory,
  SyncPlay/remote/cast/mini-player, gesture-based volume/seek, and client-side
  subtitle muxing. Direct Play remains the browser's native pipeline.

## 5. Verification

- **Full quality gate:** `nix develop -c bash scripts/check-all.sh` (fmt,
  clippy `-D warnings`, JS `node --check` + unit tests, workspace `cargo test`,
  modularity, WASM size, visual/WCAG audit). Fast run:
  `nix develop -c bash scripts/check-all.sh --no-visual`.
- **Nix packaging:** `nix build .#web-vendor-assets`, `nix build .#server`,
  `nix flake check`. The server package embeds both `web/` and the pinned
  `/vendor/` assets; `localLibTest` wraps the packaged binary.
- **Web unit tests (`tests/web/`):** `player_engine_state.test.mjs` covers
  pause/unpause without currentTime mutation or renegotiation, real-timeline
  seeks without source restart, ended/replay session retention and play
  rejection handling; `player_engine_startup.test.mjs` covers `chooseHlsMode`
  (MSE → `hls-js` even when Chromium reports native HLS), direct/native/hls.js
  startup, pending targets, 404 renegotiation and ended-during-startup;
  `player_engine_subtitles.test.mjs` covers burn-in renegotiation/removal and
  retryable track errors; `player_hls_adapter.test.mjs` covers hls.js
  config/error classification/retry classification; `player_tracks.test.mjs`,
  `player_tracks_retry.test.mjs`, `player_track_picker.test.mjs`,
  `subtitle_fetch.test.mjs`, `player_ass.test.mjs` cover WebVTT parsing,
  fetch retry/backoff/abort, `VTTCue` creation, cue offset sign/mutation,
  ASS→jassub options, `timeOffset` sign, font URL filtering, fallback and
  teardown; `player_recovery*.test.mjs` cover the bounded failure matrix and
  paused/background deferral; existing capability/preferences/shortcut tests
  remain.
- **Server integration tests:** `watch_playback.rs` (VOD playlist immediately
  declaring full duration + ENDLIST; segment cache headers; seek/restart with
  `-start_number`; segment pruning; direct Range; burn-in planner/args),
  `watch_playback_sessions.rs` (30-minute lease heartbeat, 90-second child
  park vs 30-minute metadata expiry via the test clock hook,
  expired-session 404, ACL/CSRF), `watch_playback_contract.rs` (explicit
  burn-in selection forces transcode; auto modes skip burn-in),
  `watch_subtitles.rs` (`-vn -an -dn` args, raw ASS, single-flight
  deduplication, tolerant sanitizer, fonts, ACL), plus the units in
  `ffmpeg.rs`/`selection.rs`/`subtitles*`.
- **Live browser verification (real FFmpeg + headless Chromium):** with the
  packaged server against a generated multi-minute media library
  (generate it once with `nix develop .# -c bash
  scripts/verify-player-media.sh`; then `VUNDABAR_LOCAL_WATCH_PATH=/tmp/vnd-player-verify/library nix run
  .#localLibTest` or `cargo run` with a temp `env.yaml`), verify: continuous
  playback across multiple 6 s segments with monotonic `currentTime`;
  pause/unpause ×10 and after background-tab wait with zero drift and no new
  `PlaybackInfo`; seeks to 0/mid/85 %/±10 s landing accurately; SRT/VTT cue
  rendering and offset; ASS canvas/typesetting with MKV fonts and no CSP
  violations; PGS/VobSub burn-in renegotiation and restoration; network audit
  of `/vendor/*`, `/stream/hls/*`, `/subtitles`, `/fonts`; and bounded
  `transcode_dir` usage under the SIGSTOP throttle/pruning. The script is
  `scripts/verify-web-player.mjs` (see its header for usage; it also
  auto-attaches CDP to the jassub module worker to observe
  `/vendor/jassub-worker-*.wasm` and `/watch/fonts/*` requests). A longer
  continuous play soak — crossing the 30 s `hls.js` buffer bound and several
  `SIGSTOP`/`SIGCONT` cycles — is `VND_VERIFY_HLS_PLAY_MS=140000 node
  scripts/verify-web-player.mjs --only hls`. The existing
  `scripts/lib/audit-player.mjs` visual flow also exercises direct play, HLS
  episode startup, track picker, quality renegotiation, Up Next, replay, and
  track handoff.

## 6. Operational notes

- **Vendor assets:** `/vendor/*` is served from the embedded staged assets
  with `public, max-age=86400`; MIME types are explicitly `application/
  javascript; charset=utf-8` (`.mjs`/`.js`), `application/wasm` (`.wasm`) and
  `font/woff2` (`.woff2`). The strict CSP already allows `'self'` workers,
  WASM evaluation and same-origin fetches/fonts; do not relax it. For plain
  `cargo build` outside Nix, `nix develop` syncs the pinned assets into
  `<repo>/.nix-state/vendor` and exports `VUNDABAR_VENDOR_DIR`; a missing
  vendor dir only produces a build warning and a player that cannot load
  `hls.js`/`jassub`.
- **Disk:** `transcode_dir` is bounded to roughly 150 s of media per active
  session by throttle + pruning; at most 4 copy/audio-remux and 2 video-encode
  children run at once. Segments older than the 8-segment behind-playhead
  window are deleted; `init.mp4` is retained. Session directories are removed
  on stop, metadata expiry, or server shutdown; the cache-cleanup task also
  removes stale transcode dirs.
- **Idle/park:** a paused visible tab continues heartbeating metadata every
  15 s but stops requesting segments, so FFmpeg parks after 90 s; metadata
  survives 30 minutes. A hidden tab stops heartbeat; the session remains valid
  for 30 minutes, and after that the next segment/heartbeat returns `404`
  (`details.state = "expired"`), which the player treats as a normal
  renegotiation at the current position. Proxies must not rewrite that body.
- **Burn-in cost:** selecting a PGS/VobSub track starts an H.264/AAC video
  transcode for the whole session (one of the two encode slots). Turning it
  off renegotiates back to DirectPlay/Remux when the source permits. Hardware
  encoders overlay in software frame space and upload to VAAPI; software uses
  `libx264`.
- **Subtitles:** cold embedded extraction can take seconds on very large MKVs;
  the 120 s timeout and single-flight lock mean the first request warms the
  cache and concurrent requests wait rather than spawning duplicate FFmpeg
  scans. Raw ASS/font extraction is cached under `cache_dir`. Subtitle tracks
  and fonts are ACL-checked through the owning Watch item like all other
  media reads.
- **Diagnostics:** the stats overlay shows tier/reason, playback mode, HLS
  codecs/segment format, session id, buffer ahead and the original output
  width/height. FFmpeg stderr goes only to the session's `ffmpeg.log` (tail
  logged server-side on failure; never returned to clients). Segment responses
  carry `Cache-Control: private, max-age=3600`; API errors remain `no-store`.
