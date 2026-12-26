# Vundabar Web Player Rework — Implementation Plan

> Status: **Proposed Implementation Plan** (authored via `/grill-me` design alignment; no code modified yet)  
> Scope: Full rework of the Watch Web playback engine, server HLS segment runner, and subtitle pipeline while preserving the existing Material Design 3 player chrome (`player_chrome.js`, `player_timeline.js`, `player_controls.js`, `player_shortcuts.js`, `player_view.js`).

---

## 1. Agreed Architectural Decisions

1. **Core Streaming & MSE Engine**: Vendor pinned **`hls.js`** (self-hosted via Nix under `/vendor/`, zero CDN, strict CSP compliant) paired with a **Jellyfin-style full-timeline VOD HLS** server pipeline (pre-declared VOD `stream.m3u8`, real movie timestamps from `0` to `duration`, zero `baseMs` rebasing).
2. **Server Pacing & Segment Lifecycle**: On-demand FFmpeg segment runner with **`-start_number N`** restart on out-of-window seeks, **`SIGSTOP`/`SIGCONT` throttling** (~90 s runway ahead of the latest requested segment), **behind-playhead segment pruning** to protect `transcode_dir`/tmpfs, and **two-tier idle expiry** (park idle FFmpeg child after ~90 s while keeping lightweight session metadata alive for ~30 min).
3. **Full Anime-Grade Subtitle Stack**:
   - Fast server-side extraction (`-vn -an -dn`, single-flight deduplication per `(media_file_id, stream_index)`, 120 s timeout, optional warm-up on `playback-info`).
   - **ASS/SSA**: Vendored **`jassub` (`libass` WASM + Web Worker)** served on `'self'` under `/vendor/`, fed raw `.ass` bytes + MKV font attachments (`/api/v1/watch/fonts/...`).
   - **SRT/WebVTT**: Client `fetch()` + retry/backoff into `video.addTextTrack()` + `VTTCue` (replacing brittle `<track src>` elements).
   - **PGS/VobSub (image subtitles)**: Server-side FFmpeg `overlay` burn-in when selected by the user.
4. **UI Scope**: Keep the existing M3 player chrome, timeline, shortcuts, stats overlay, Up-Next, and menus; replace the playback engine, subtitle renderer, and server HLS/subtitle backend underneath the existing `PlaybackEngine` event contract.

---

## 2. Postmortem: Why the Current Web Player Fails

| Observed Failure | Root Cause in Current Architecture | How the Rework Eliminates It |
| :--- | :--- | :--- |
| **Jumps forward to end of buffer when buffer runs out** | Hand-rolled `hls_mse.js` + `event` playlist + `baseMs` rebasing + custom gap-skipper (`player_video_events.js`) + `SourceBuffer.remove()` evicting active GOPs. Every session restart/recovery rebases `video.currentTime` to `0` while `baseMs` snaps to a different keyframe `K` (2–10 s off). | `hls.js` owns MSE buffering, GOP-safe eviction, and stall/gap recovery; full-timeline VOD HLS keeps `video.currentTime === movieTime` end-to-end with zero `baseMs` rebasing. |
| **Pausing & unpausing jumps seconds (or errors after background tab)** | Idle HLS session gets reaped after 45 s (`SESSION_IDLE_TIMEOUT_MS`); unpausing triggers `needsSourceReconnect` -> fresh `PlaybackInfo` -> FFmpeg `-ss` keyframe snap -> timeline shift. Background tabs also suspend `MediaSource` decoders while heartbeats pause. | Pausing/unpausing is pure `video.pause()` / `video.play()`. Server parks only the FFmpeg child after 90 s while keeping session metadata alive 30 min; the next `seg_NNNNN.m4s` request transparently respawns FFmpeg at `-start_number N` with zero player reload and zero jump. |
| **Subtitles fail to load almost every time** | 1) `subtitles.rs` runs `ffmpeg -i huge.mkv -map 0:X -c:s webvtt` **without `-vn -an`** under a **20 s timeout** — scanning a 15–40 GB Blu-ray MKV routinely times out.<br>2) `<track src>` never retries on transient failure and permanently marks the track broken.<br>3) In HLS after seeking (`baseMs > 0`), `<track>` uses absolute movie timestamps while `<video>` starts at `0:00` — subtitles are offset by `baseMs` (e.g. 38 min off).<br>4) Image subtitles (PGS/VobSub on Blu-rays) are rejected with `requires_burn_in = true`. | 1) `-vn -an -dn`, single-flight dedup, 120 s timeout.<br>2) `fetch()` with retry/backoff + `VTTCue` / `jassub`.<br>3) Full-timeline VOD HLS means `video.currentTime` matches subtitle timestamps natively.<br>4) PGS/VobSub trigger FFmpeg burn-in transcode cleanly. |
| **WASM suspicion** | Confirmed **not involved** (`vundabar-wasm` only contains grid, reader geometry, and HCT theme; zero player code imports it). | No changes needed to `vundabar-wasm` (stays well under 350 KiB gzipped). |

---

## 3. Target Architecture Overview

```mermaid
flowchart LR
  subgraph Client["Web Shell (Strict CSP, 'self' only)"]
    PV["player_view.js + M3 Chrome<br/>(unchanged UI contract)"]
    PE["PlaybackEngine<br/>(thin state machine, real timeline)"]
    HLS["HlsJsAdapter<br/>(/vendor/hls.mjs)"]
    SUB["SubtitleController<br/>(VTTCue fetch + /vendor/jassub)"]
    VID["&lt;video id='video-el'&gt;<br/>currentTime == movieTime"]
  end

  subgraph Server["vundabar-server (Linux / Nix)"]
    PLAN["planner.rs<br/>DirectPlay / Remux / Transcode / Burn-in"]
    VOD["hls.rs + vod_runner.rs<br/>Full VOD stream.m3u8 + on-demand seg_NNNNN.m4s"]
    FF["ffmpeg.rs<br/>-copyts -start_number N + SIGSTOP/SIGCONT"]
    SUBS["subtitles.rs<br/>-vn -an single-flight VTT + raw ASS + fonts"]
  end

  PV <--> PE
  PE --> HLS --> VID
  PE --> SUB --> VID
  PE -->|POST playback-info| PLAN
  HLS -->|GET stream.m3u8 / init.mp4 / seg_NNNNN.m4s| VOD
  VOD --> FF
  SUB -->|GET subtitles / ?format=raw / fonts| SUBS
```

---

## 4. Phased Implementation Plan

### Phase 1 — Reproducible Nix Vendor Pipeline (`hls.js` + `jassub`) & CSP Compliance

**Goal**: Ship pinned, self-hosted, offline-reproducible `hls.js` and `jassub` assets with zero CDN dependencies, zero Git bloat, and zero CSP regressions.

1. **Pin vendor artifacts in `flake.nix`** (new package `web-vendor-assets`):
   - Fetch pinned release tarballs via `pkgs.fetchurl` with fixed SHA-256 hashes (e.g., `hls.js` ESM production build `hls.mjs` + `jassub` ESM build `jassub.es.js`, `jassub-worker.js`, `jassub-worker.wasm`, `default.woff2` fallback font).
   - Assemble into `$out/vendor/` containing only the required runtime files (no source maps, tests, or docs).
   - Expose `VUNDABAR_VENDOR_DIR` in `devshell.nix`, `server` package build, and `localLibTest`.
2. **Stage vendor assets in [build.rs](file:///home/rplakama/Projects/vundabar/server/crates/vundabar-server/build.rs)**:
   - Mirror `VUNDABAR_WASM_PKG_DIR` with `VUNDABAR_VENDOR_DIR` -> `$OUT_DIR/assets/vendor/`.
   - Local fallback: `<repo>/.nix-state/vendor` (populated by `nix develop` shellHook) so plain `cargo test`/`cargo build` works seamlessly.
3. **Serve `/vendor/*` in [assets.rs](file:///home/rplakama/Projects/vundabar/server/crates/vundabar-server/src/assets.rs)**:
   - Add `else if rel.starts_with("vendor/") { "public, max-age=86400" }` (same caching tier as `/wasm/`).
   - Confirm MIME types: `.mjs` / `.js` -> `application/javascript; charset=utf-8`, `.wasm` -> `application/wasm`, `.woff2` -> `font/woff2`.
4. **Verify Strict CSP** ([headers.rs](file:///home/rplakama/Projects/vundabar/server/crates/vundabar-server/src/http/headers.rs)):
   - Existing policy: `script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; media-src 'self' blob:; connect-src 'self'; font-src` (note: `default-src 'self'` already allows `'self'` fonts and fetches).
   - Configure `jassub` explicitly with `workerUrl: '/vendor/jassub-worker.js'` and `wasmUrl: '/vendor/jassub-worker.wasm'` (never `blob:` workers) and `hls.js` with `enableWorker: false` (or a dedicated `'self'` worker script if desired — `enableWorker: false` avoids blob worker CSP violations with negligible CPU overhead for fMP4 transmux-free playback since our segments are already fMP4!).
5. **Modularity Gate**: Because `/vendor/` is staged from Nix into `$OUT_DIR/assets/vendor/` and never tracked in Git, [check-modularity.sh](file:///home/rplakama/Projects/vundabar/scripts/check-modularity.sh) stays 100% clean (every tracked source file `< 800` LOC).

---

### Phase 2 — Server: Jellyfin-Style Full-Timeline VOD HLS Pipeline

**Goal**: Eliminate `event` playlist rebasing, eliminate seek/pause jumps, cap `transcode_dir` disk usage, and make background-tab resume seamless.

#### 2.1 Deterministic Full-Timeline VOD Playlist (`hls.rs`)
- Choose a fixed target segment duration: **`HLS_SEGMENT_SECONDS = 6`** (or `4` — 6 s matches Jellyfin's battle-tested fMP4 cadence, cuts segment boundary count by 3× vs original 2 s, and keeps startup fast).
- Given `media.duration_ms`, compute `total_segments = ceil(duration_ms / (SEG_SEC * 1000))`, with the final segment carrying the exact remainder duration `rem_sec`.
- Serve a **pre-computed VOD `stream.m3u8`** immediately (no waiting for FFmpeg just to return the playlist!):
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
- `PlaybackInfo.hls_start_ms` is no longer a rebasing offset (set to `0` or keep `start_position_ms` purely as the initial resume position the client seeks to via `hls.startPosition`!).

#### 2.2 On-Demand Segment Runner (`watch/playback/vod_runner.rs` — new `< 500` LOC module)
Split the FFmpeg lifecycle cleanly out of [sessions.rs](file:///home/rplakama/Projects/vundabar/server/crates/vundabar-server/src/watch/playback/sessions.rs) so both files stay well under 800 LOC:
- Track per-session runner state:
  - `active_start_seg: u32` — the `-start_number` where the current FFmpeg process started.
  - `highest_ready_seg: Option<u32>` — highest completed segment index on disk (a segment `N` is considered **complete** once `seg_{N+1}.m4s` exists OR `ffmpeg` exited cleanly OR FFmpeg's `temp_file` rename landed and `seg_N.m4s` is non-empty — checking `seg_{N+1}.m4s` / `temp_file` guarantees zero partial reads).
  - `last_requested_seg: u32` — updated on every `GET seg_NNNNN.m4s`.
  - `paused_pid: bool` — whether the FFmpeg child is currently `SIGSTOP`-throttled.
- **Request Handling for `GET /api/v1/watch/stream/hls/{session_id}/seg_{N:05}.m4s`**:
  1. Touch session (`last_seen_ms = now`, `last_requested_seg = N`).
  2. If `seg_N.m4s` is already complete on disk (and `init.mp4` exists) -> stream immediately (`Cache-Control: private, max-age=3600`).
  3. Otherwise, acquire per-session runner lock:
     - **Case A (Already running & in-window)**: FFmpeg is running, `N >= active_start_seg`, and `N <= highest_ready_seg.unwrap_or(active_start_seg) + 3` -> if `paused_pid`, send `SIGCONT` (`nix`/`libc::kill(pid, SIGCONT)`), then wait for `seg_N.m4s` (up to `15 s` timeout, returning retryable `503` with `retry_after_ms: 400` if still encoding).
     - **Case B (Parked/stopped or out-of-window seek)**: `N < active_start_seg` or `N > head + 3` or no child running -> cleanly kill+wait previous FFmpeg (preserving its permit or re-acquiring cleanly), spawn FFmpeg starting at **`-start_number N`** and **`-ss <N * SEG_SEC>`**, wait for `init.mp4` (if not yet present) + `seg_N.m4s`, then stream!
- **Request Handling for `GET .../init.mp4`**:
  - If `init.mp4` exists on disk -> stream immediately.
  - Otherwise ensure FFmpeg is started (at `plan.initial_seg`, derived from `start_position_ms / SEG_MS`) and wait until `init.mp4` + `seg_{initial_seg}.m4s` are written (avoiding serving a half-written `init.mp4`).

#### 2.3 FFmpeg VOD Timestamp Alignment (`watch/playback/ffmpeg.rs`)
- Follow Jellyfin's proven fMP4 VOD flags:
  - Input seek: `-ss <N * SEG_SEC>` (with `-noaccurate_seek` when `VideoMode::Copy` + `AudioMode::Aac`) BEFORE `-i`.
  - **`-copyts -avoid_negative_ts disabled`** (+ `-start_at_zero` when `VideoMode::Copy` so MKVs with non-zero initial container timestamps still start at `0` while keeping real movie PTS across seeks!).
  - Output HLS flags:
    - `-f hls -hls_time <SEG_SEC> -hls_segment_type fmp4`
    - `-hls_segment_options movflags=+frag_discont+skip_sidx`
    - `-hls_flags independent_segments+temp_file`
    - `-hls_fmp4_init_filename init.mp4`
    - `-start_number <N>`
    - `-hls_segment_filename {dir}/seg_%05d.m4s`
    - Write FFmpeg's internal playlist to `{dir}/ffmpeg.m3u8` (used only to confirm segment completion; clients always read the pre-computed VOD `stream.m3u8`!).
  - Video transcode keyframes:
    - `libx264`: `-sc_threshold 0 -x264-params open_gop=0 -force_key_frames expr:gte(t,n_forced*<SEG_SEC>)`
    - `h264_nvenc` / `h264_qsv` / `h264_vaapi`: dynamic GOP from probed stream FPS (`ceil(fps * SEG_SEC)`, defaulting to `24 * SEG_SEC`), `-forced-idr 1` on NVENC, `-idr_interval 0` on VAAPI.
  - Keep `-max_muxing_queue_size 2048 -max_delay 5000000`, no `aresample=async=1`.
  - **Key Verification Note**: Test `-copyts -start_at_zero` vs real MKVs with `ffprobe` on `seg_00000.m4s` and `seg_00060.m4s` to verify `tfdt` / `start_time` matches `N * SEG_SEC` within keyframe tolerance (and `hls.js` handles small keyframe offsets natively via `tfdt`!).

#### 2.4 Throttling, Segment Pruning & Two-Tier Idle Expiry
- **Runway Throttling (`SIGSTOP` / `SIGCONT`)**:
  - Background monitor (1 s tick while child is alive): compute `ahead_segs = highest_ready_seg - last_requested_seg`.
  - When `ahead_segs >= 15` (~90 s at 6 s/seg): send `SIGSTOP` to FFmpeg child (`paused_pid = true`).
  - When `ahead_segs <= 8` (~48 s) or on any incoming segment request near the head: send `SIGCONT` (`paused_pid = false`).
  - Always send `SIGCONT` before `SIGKILL` in `shutdown_session` so zombie/stopped processes exit cleanly.
- **Behind-Playhead Segment Pruning**:
  - Delete `seg_K.m4s` where `K + 8 < last_requested_seg` (keeps ~48 s behind playhead for instant ±10 s / ±30 s rewind without restarting FFmpeg, while keeping total `transcode_dir` footprint bounded to ~150 s of media even for a 3-hour 4K Blu-ray!).
  - Never delete `init.mp4`.
- **Two-Tier Session Lifecycle**:
  - **Child process idle timeout**: `90 s` without a segment request -> kill FFmpeg child & release semaphore permit, **keeping `Session` metadata in `DashMap`**.
  - **Session metadata idle timeout**: `30 min` without heartbeat/segment request -> remove `Session` and delete `transcode_dir/<session_id>`.
  - Result: pausing for 15 minutes in a background tab uses **0% CPU and 0 encode slots**, and pressing Play seamlessly respawns FFmpeg at `-start_number N` on the very next segment request!

---

### Phase 3 — Server: Fast, Reliable Subtitle Pipeline & Image Burn-In

**Goal**: Make text subtitles load reliably on every MKV (including 40 GB Blu-rays), deliver raw ASS + fonts for `jassub`, and support PGS/VobSub burn-in.

1. **Fast Embedded Extraction (`subtitles.rs`)**:
   - Add **`-vn -an -dn`** to both `cached_convert_vtt` and `resolve_subtitle_raw` FFmpeg commands so FFmpeg never decodes/buffers video or audio packets while demuxing subtitles.
   - Increase `FFMPEG_TIMEOUT` from `20 s` -> **`120 s`**.
   - Add **in-flight single-flight deduplication** (`DashMap<(i64, i32, bool), Arc<tokio::sync::Notify>>` or `tokio::sync::Mutex` per key) so concurrent requests for the same subtitle wait on the single active FFmpeg extraction instead of spawning duplicate full-file scans.
   - Tolerant `sanitize_webvtt`: ensure FFmpeg's ASS->WebVTT output (including `STYLE` blocks, cue settings, BOM, CRLF) is normalized cleanly without falsely rejecting valid WebVTT as "invalid WebVTT".
   - Optional background warm-up: when `plan_playback` picks a default text subtitle track (`selected_subtitle_index`), fire a bounded background task to warm its cache so the file is already ready or mid-extraction by the time the player mounts.
2. **DTO & Contract Updates (`vundabar-types` + `planner.rs`)**:
   - Ensure `SubtitleTrackDto` exposes `codec` (already present), `url` (WebVTT), and `raw_url` (`/api/v1/watch/subtitles/{media_id}/{index}?format=raw` for `ass`/`ssa`), plus `requires_burn_in` (`true` for PGS/VobSub/DVBSub).
   - Ensure `PlaybackInfo.fonts` returns `/api/v1/watch/fonts/{media_file_id}/{attachment_index}` for all MKV font attachments (already implemented in `planner.rs` + `subtitles.rs`!).
3. **Server-Side Burn-In for Image Subtitles (`planner.rs` + `ffmpeg.rs`)**:
   - When `PlaybackInfoRequest.subtitle_stream_index` explicitly selects a `requires_burn_in` track (PGS / VobSub / DVBSub):
     - Do **not** reject it in `selection.rs`! Instead, mark `burn_in_subtitle_ordinal: Option<u32>` on `SessionPlan` and force video transcode (`needs_video_transcode = true`, skipping Direct Play/Remux).
     - In `ffmpeg.rs`, build the `-filter_complex` overlay pipeline:
       - Software (`libx264`): `[0:V:0][0:s:<ord>]overlay=eof_action=pass[v]` (with optional `,scale=-2:<height>`).
       - VAAPI / QSV / NVENC: burn overlay in software frame space (`[0:V:0][0:s:<ord>]overlay=eof_action=pass[,scale=-2:<h>],format=nv12,hwupload[v]` for VAAPI; CPU overlay + GPU encode for QSV/NVENC).
     - Note: With `-copyts`, FFmpeg's `overlay` aligns PGS/VobSub PTS directly to the video stream even after `-ss` seeks!

---

### Phase 4 — Client: `hls.js` Playback Engine Rewrite

**Goal**: Delete our brittle 740-LOC hand-rolled MSE loader and custom gap-skipper; make `PlaybackEngine` a clean, rock-solid state machine on a single real timeline.

1. **Delete / Retire**:
   - Remove `web/js/player/hls_mse.js` (replaced by `hls_adapter.js`).
   - Remove `findSmallBufferGapTargetSec`, `applyControlledGapBridge`, `scheduleBufferGapBridge`, `handleMediaWaiting` rebuffer-pause hack, and all `baseMs` / `_mediaStartSec` rebasing math.
2. **New `web/js/player/hls_adapter.js` (`~180 LOC`)**:
   - Imports `Hls` from `/vendor/hls.mjs`.
   - Configures `new Hls({ ... })`:
     - `enableWorker: false` (strict `worker-src 'self'` CSP, zero blob workers).
     - `startPosition: startPositionMs / 1000` (loads directly at resume position on the real VOD timeline!).
     - `maxBufferLength: 30`, `maxMaxBufferLength: 60`, `backBufferLength: 30`, `maxBufferSize: 60 * 1000 * 1000`.
     - `xhrSetup` / custom fetch loader with `credentials: 'same-origin'` and retry handling for our typed `503` `{ retry_after_ms }` responses (`fragLoadPolicy`, `manifestLoadPolicy`).
     - Clean `Hls.Events.ERROR` classification -> maps fatal `MEDIA_ERROR` (try `hls.recoverMediaError()` once before escalating to transcode/SW), fatal `NETWORK_ERROR` (retry with backoff, never jump timeline), and `404 expired` (clean renegotiation at exact `video.currentTime * 1000`).
     - Exposes `load(playlistUrl, startSec)`, `stop()` / `destroy()`.
3. **Simplified `PlaybackEngine` (`playback_engine.js`, `player_negotiation.js`, `player_video_events.js`, `player_media_clock.js`)**:
   - **Single Real Timeline**:
     - `getPositionMs()` is simply `video.currentTime * 1000` (with `_pendingTargetMs` only while an explicit user seek/renegotiation is in flight).
     - `getDurationMs()` is `Math.max(info.duration_ms, video.duration * 1000)`.
     - `getBufferedEndMs()` reads `bufferedContiguousEndSec(video.buffered, video.currentTime) * 1000`.
   - **Deterministic Pause / Unpause**:
     - `pause()` -> `video.pause()`, `playIntent = false`, state = `'paused'`. Never tears down source or touches `currentTime`.
     - `play()` -> `video.play()`, `playIntent = true`. Only renegotiates if `video.error` is non-null or `hls` is destroyed (never on normal pause/unpause or tab switch!).
   - **Deterministic Seeking**:
     - Direct Play, Native HLS, and `hls.js` VOD HLS ALL use the **exact same single path**: `video.currentTime = targetMs / 1000`!
     - No session restart on seek! `hls.js` automatically cancels old segment fetches and requests `seg_NNNNN.m4s`, while the server's VOD runner transparently restarts FFmpeg at `-start_number N` if outside the window.
   - **Only renegotiate `PlaybackInfo` when the stream recipe changes**:
     - Initial mount (`init`), audio track change (`selectAudio`), quality cap change (`setQualityCap`), PGS/VobSub burn-in subtitle toggle (`selectSubtitle` to/from `requires_burn_in`), or fatal codec escalation (`_forceTranscode` / `_forceSoftware`).
   - **Keep `PlaybackEngine` public API & events 100% compatible** with `player_view.js`, `player_timeline.js`, `player_controls.js`, `player_actions.js`, `player_shortcuts.js`, `player_stage.js`, `player_stats.js`, `player_progress.js`, and `player_next_up.js`.

---

### Phase 5 — Client: Anime-Grade Subtitle Controller (`JASSUB` + `VTTCue` + Burn-In)

**Goal**: Zero dropped/failed subtitles, full ASS/SSA anime typesetting with embedded MKV fonts, and selectable PGS/VobSub burn-in.

1. **New `web/js/player/ass_renderer.js` (`~150 LOC`)**:
   - Lazy-loads `/vendor/jassub.es.js` only when an `ass`/`ssa` track is selected.
   - Fetches raw ASS text from `track.raw_url` with retry/backoff (showing non-blocking OSD/status if extraction takes >1.5 s).
   - Passes `video`, `subContent`, `fonts: fontUrls` (from `PlaybackInfo.fonts`), `fallbackFont: '/vendor/default.woff2'`, `workerUrl: '/vendor/jassub-worker.js'`, `wasmUrl: '/vendor/jassub-worker.wasm'`, and `timeOffset: cueOffsetMs / 1000`.
   - Cleanly destroys the worker and removes the overlay `<canvas>` when switching to Off, switching to a VTT/burn-in track, or exiting the player.
2. **Reworked `web/js/player/player_tracks.js` (`~220 LOC`)**:
   - **ASS/SSA tracks**: route to `AssRenderer` (`jassub`) with automatic fallback to WebVTT `fetch` if WebAssembly/Worker initialization fails.
   - **SRT/WebVTT tracks**: replace `<track src="...">` with `fetch(track.url, { credentials: 'same-origin', signal })` with retry (3 attempts, backoff on 503/network), parse cues with a compact WebVTT cue parser into `video.addTextTrack('subtitles', label, lang)` + `new VTTCue(start, end, text)`!
     - Benefits: abortable on track switch/exit, clean loading indicator while cold MKV extraction runs, live `setCueOffset(ms)` without browser `<track>` lockouts, and zero permanent `error` lockout on transient timeouts.
   - **Image tracks (PGS/VobSub, `requires_burn_in: true`)**:
     - Do not create a text track; signal `PlaybackEngine.selectSubtitle()` to renegotiate `PlaybackInfo` at `video.currentTime * 1000` with `subtitle_stream_index = index` (and renegotiate back to `subtitle_stream_index = -1` when turned off or switched to a text track, restoring Direct Play / Remux!).
3. **Update `web/js/player/track_picker.js`**:
   - Allow selecting `requires_burn_in` tracks instead of disabling them, with a clear `Burn-in` badge/meta note so users know it will transcode video.

---

### Phase 6 — `/inherit` Cleanup, Modularity & Verification Plan

#### Files Summary & Modularity Budget (`< 800` LOC each)
| File | Action | Purpose |
| :--- | :--- | :--- |
| `flake.nix`, `server/nix/devshell.nix`, `server/crates/vundabar-server/build.rs`, `assets.rs` | Edit | Pin & stage `hls.js` + `jassub` under `/vendor/` |
| `server/crates/vundabar-server/src/watch/playback/vod_runner.rs` | New (~400 LOC) | On-demand VOD segment runner, `-start_number N`, `SIGSTOP`/`SIGCONT` throttle, segment pruning |
| `server/crates/vundabar-server/src/watch/playback/hls.rs` | Edit (~320 LOC) | Deterministic VOD `stream.m3u8`, delegate `init.mp4` / `seg_NNNNN.m4s` to `vod_runner.rs` |
| `server/crates/vundabar-server/src/watch/playback/sessions.rs` | Edit (~420 LOC) | Two-tier idle expiry (90 s child park / 30 min session metadata), integrate `vod_runner` |
| `server/crates/vundabar-server/src/watch/playback/ffmpeg.rs` | Edit (~320 LOC) | `-copyts -start_at_zero`, `-start_number N`, PGS/VobSub `overlay` burn-in filtergraph |
| `server/crates/vundabar-server/src/watch/playback/planner.rs`, `selection.rs` | Edit | Allow `requires_burn_in` selection -> trigger transcode + burn-in; expose `raw_url` |
| `server/crates/vundabar-server/src/watch/playback/subtitles.rs` | Edit (~750 LOC) | `-vn -an -dn`, 120 s timeout, single-flight extraction lock, robust VTT sanitizer |
| `web/js/player/hls_mse.js` | **Delete** | Retired hand-rolled MSE loader |
| `web/js/player/hls_adapter.js` | New (~180 LOC) | Thin `hls.js` wrapper with strict CSP & typed 503 retry |
| `web/js/player/ass_renderer.js` | New (~150 LOC) | Lazy `jassub` ASS/SSA renderer with MKV fonts & clean teardown |
| `web/js/player/playback_engine.js`, `player_negotiation.js`, `player_video_events.js`, `player_media_clock.js`, `player_media_waiters.js`, `player_recovery_runner.js` | Rewrite/Simplify | Single real timeline, pure pause/play, no `baseMs` rebasing, no custom gap-skipper |
| `web/js/player/player_tracks.js`, `track_picker.js` | Edit | `fetch`+`VTTCue`, `jassub` dispatch, selectable burn-in tracks |

#### Verification Matrix (Must All Pass Before Merge)
1. **Automated Quality Gates**:
   - `nix develop -c bash scripts/check-all.sh --no-visual` (`fmt`, `clippy -D warnings`, `js` syntax + unit tests, `cargo test --workspace`, `check-modularity.sh`, `check-wasm-size.sh`).
   - `nix build .#server` & `nix flake check` (verifies pinned `/vendor/` assets build cleanly in Nix sandbox with zero network).
2. **New Automated Regression Tests**:
   - **Server (`tests/watch_playback.rs`, `tests/watch_subtitles.rs`)**:
     - Pre-computed VOD `stream.m3u8` declares full duration & `#EXT-X-ENDLIST` immediately.
     - Requesting `seg_00000.m4s`, then jumping to `seg_00020.m4s` restarts FFmpeg at `-start_number 20` and serves valid fMP4 bytes with monotonic `tfdt`.
     - Two-tier idle expiry: parking FFmpeg child keeps session ID valid and transparently respawns on next segment request.
     - Single-flight subtitle extraction deduplicates concurrent requests and uses `-vn -an -dn`.
     - Selecting a PGS/VobSub subtitle forces burn-in transcode with `overlay` filter.
   - **Web JS (`tests/web/`)**:
     - `PlaybackEngine` pause/unpause never mutates `currentTime` or renegotiates.
     - WebVTT parser + `fetch` retry loads cues cleanly after a transient 503 and shifts offsets accurately.
     - `hls_adapter` error classification & retry behavior.
3. **Mandatory Live Browser Verification (Real Multi-GB MKVs via `nix run .#localLibTest` + Chromium)**:
   - Play a real MKV film (H.264/HEVC + AC3/DTS/TrueHD + PGS/SRT) and a real anime MKV (ASS + embedded fonts):
     - Play continuously past buffer boundary (3+ minutes): verify **zero autonomous time jumps** (`currentTime` advances monotonically 1 s/s).
     - Pause & unpause 10× rapidly and after 2+ minutes in a background tab: verify **0.0 s drift**, no error dialog, instant resume.
     - Scrub to `00:00`, `38:22`, `85%`, and `±10 s` rapid taps: verify exact landing without bouncing back or skipping forward.
     - Toggle SRT/WebVTT, ASS/SSA (verify styled typesetting + fonts render), and PGS burn-in subtitles at `38:22`: verify sync within `< 100 ms` and zero CSP console errors.
     - Inspect `transcode_dir` disk usage during a 2-hour movie remux: verify `SIGSTOP` throttling + behind-playhead pruning keep disk usage bounded (`< 250 MiB`).
