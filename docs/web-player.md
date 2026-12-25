# Web Player Engineering Notes

This document records the behaviour research, design decisions, and module
layout behind the Watch player improvements (`/watch/play/:id`). The API
contract lives in [docs/api.md](api.md); the Web Shell design rules live in
[docs/web-shell.md](web-shell.md).

## 1. Research inputs and clean-room boundary

The work started from a behavioural study of how Jellyfin's player and several
open-source web players handle real-world playback, not from their source:

- **Jellyfin (behavioural reference only):** server-side device/capability
  negotiation with structured fallback reasons; preferred audio/subtitle
  languages and subtitle modes; per-item track state and continuity; subtitle
  offset/appearance; Up Next countdown; Media Session and picture-in-picture;
  explicit session/progress lifecycle; typed HLS error handling.
- **Open-source players surveyed:** media-chrome, ArtPlayer, Vidstack, Plyr,
  Video.js 10, and Shaka Player. The recurring constraints were strict CSP
  (no inline scripts/styles), a zero-bundler Web Shell, avoiding a second
  playback stack beside the custom fMP4/MSE loader, and WCAG 2.2 AA chrome.

Reference clones in the repository are read-only behavioural specifications.
No source, SQL, CSS, or JavaScript was copied from them; all code here is
implemented from the existing Vundabar primitives (`components.js`,
`overlays.js`, M3 tokens) and the in-house `PlaybackEngine`.

## 2. Scope delivered

### 2.1 Capability negotiation and quality

- The client probes what the browser can decode (`player_capabilities.js`):
  video codecs (`h264`, `hevc`, `hevc_main10`, `vp9`, `av1`), audio codecs
  (`aac`, `mp3`, `opus`, `vorbis`), direct containers, native HLS, MSE,
  `SourceBuffer` codecs, and secure context.
- `PlaybackInfoRequest` now carries:
  `supported_video_codecs`, `supported_audio_codecs`, `force_transcode`,
  `force_software_transcode`, `preferred_audio_language`,
  `preferred_subtitle_language`, and `subtitle_mode`.
- The server planner honours the capability lists when choosing direct play,
  remux, audio transcode, hardware transcode, or software transcode. Video
  transcoding falls back to software when a configured hardware encoder is
  unavailable, and again at runtime if hardware decode/encode fails.
- **Quality ceiling:** the More menu offers Original / Up to 1080p / 720p /
  480p. The choice is device-local and re-negotiates immediately (a new HLS
  session starts at the current position) while playback is active; choosing
  it at the ended state stores it and applies on the next player start or
  renegotiation. Stats-for-Nerds shows the actual output resolution, source
  resolution, current tier, quality cap, and HLS buffer state.
- A failed hardware or media path is classified and repaired by
  `player_recovery.js`: switch to software transcode, force H.264/AAC, renew
  an expired HLS session, or retry transient network/timeout failures with
  bounds. Terminal failures show an actionable card with Retry and an
  in-language explanation.

### 2.2 Playback sessions and resilience

- HLS sessions are leased for 45 seconds. `PlaybackSession`
  (`player_session.js`) heartbeats every 15 seconds while the page is visible
  (playing, buffering, or paused, so a paused visible player keeps its
  session alive), stops heartbeating while hidden, and stops the session with
  a keepalive request when leaving or ending playback (direct play has no
  session).
- The server re-checks the idle lease on every playlist/segment/init/session
  access, reaps expired sessions, and returns `404` with
  `details.state = "expired"`. The MSE loader recognizes that state and the
  engine renews at the last known position instead of showing a generic
  network error. Native HLS (Safari) cannot read an HTTP error body; expiry
  there falls through the bounded media/network recovery path like any other
  stream failure.
- The MSE loader (`hls_mse.js`) has real backpressure (ahead target bounded by
  both time and bytes, default budget 48 MiB), a 15-second request deadline, a
  45-second startup deadline, five bounded fetch attempts with server
  `retry_after_ms` support (sleeps capped at 2 seconds), periodic played-media
  trimming, and quota
  recovery. Its timebase mapping is unit-tested independently
  (`player_media_clock.js`).
- Progress saves remain throttled (10 s while playing, 600 ms debounce after
  pause/seek). An explicit seek back to zero is still flushed on exit because
  the touched-position flag prevents it from being mistaken for "never
  played"; the ended transition force-beacons the watched reset, and
  page-hide/exit use `sendBeacon`.

### 2.3 Preferences, tracks, and continuity

- **Account defaults** (`Settings → Playback`): preferred audio language,
  preferred subtitle language, subtitle mode (`auto`, `always`, `forced`,
  `off`), and auto-play-next. They are stored server-side in
  `account_settings` under `watch.playback.preferences` (no migration) through
  `GET|PUT /api/v1/watch/playback/preferences`. Language tags are normalized
  to lowercase BCP-47-like tags. Account defaults apply to any future client.
- **Device-local preferences** (`player_preferences.js`): volume/muted,
  quality ceiling, subtitle offset (±10 s in 100 ms steps), and caption style
  (`system`, `large`, `contrast`). These intentionally stay out of the account
  payload because they describe the current screen/device.
- Explicit track choices beat language preferences, which beat default flags,
  which beat the first track. The auto-selection rules for each subtitle mode
  are documented in the API contract.
- Subtitle timing and style are available from the track picker and with
  `G` / `H`. Offset changes shift cues in place without reloading the track.
  Account/device choices carry across Up Next transitions through a one-shot
  `sessionStorage` handoff: manual audio/subtitle selections are preserved,
  while absent keys stay absent so account defaults continue to apply.
- Image subtitle codecs are listed with `requires_burn_in: true`; they are
  never auto-selected and are disabled in the picker. Text tracks are WebVTT.

### 2.4 Up Next, platform integration, and chrome

- **Up Next** (`player_next_up.js`) is non-modal and applies only to items at
  least 10 minutes long: it starts at an outro marker no more than 60 seconds
  before the end, or at the final 20 seconds when no outro is reported. It
  then becomes a 10-second cancelable countdown when an episode ends with
  auto-play-next enabled. "Play now" and "Dismiss" are always available, and
  the ended card separately offers Next episode / Replay / Details. Following
  any next path writes the track handoff and prepares the session before
  navigating.
- **Platform integration** (`player_platform.js`): Media Session metadata and
  action handlers (play/pause/seek/next episode), picture-in-picture from the
  More menu, screen Wake Lock while playing and visible, and fullscreen with
  an iOS native-video fallback. All are feature-detected and cleaned up.
- **Chrome and navigation:** the More menu contains quality, Chapters, Stats
  for Nerds, PiP, and Keyboard shortcuts; chapters and shortcut help are real
  `<dialog>` surfaces with focus restoration to More. Stats update in place
  instead of rebuilding the DOM every tick. A Shortcuts help overlay replaces
  hidden glyph-only discoverability.
- **Keyboard:** Space/K play/pause, ←/→ seek 10 s, Shift+←/→ seek 30 s, ↑/↓
  volume, M mute, F fullscreen, C subtitles, P PiP, G/H subtitle offset,
  `<`/`>` speed, PageUp/PageDown chapters, `?` shortcut help, `0`–`9` seek
  percentage; Escape exits fullscreen first, then closes stats, then leaves
  the player. Inputs, buttons, links, and open menus/dialogs keep their native
  keyboard behaviour; Space and Enter on a focused button activate that
  button. When `#player-timeline` itself has focus, its own handler takes
  ←/→/↑/↓ as ±5 s seeks and Home/End as start/end, which the shortcut help
  dialog lists separately.
- **Accessibility:** polite live announcements for play/pause/buffering,
  loading-mode transitions, and Up Next; terminal errors are focused
  `role="alert"` cards with Retry/Back; quick adjustments use the OSD
  `role="status"` pill. Focus is captured into error cards and ended actions;
  background chrome is marked `inert` during errors; reduced-motion disables
  spinner/idle transitions; default caption style follows the system/OS, with
  explicit high-contrast and large presets; touch first-tap reveals controls
  instead of toggling playback. No inline style attributes or inline scripts
  were added.

## 3. Module map

| Module | Responsibility |
| :--- | :--- |
| `playback_engine.js` | Play intent, seek machine, direct/HLS source choice, track/subtitle state, progress integration, public control API. |
| `player_video_events.js` | `<video>` event bridge into engine state transitions and recovery suppression during teardown. |
| `player_media_waiters.js` | Abortable event waiters and bounded direct/native-HLS/MSE source startup helpers. |
| `player_negotiation.js` | PlaybackInfo request shape, capability/preference wiring, direct/native-HLS/MSE startup, stale-token handling. |
| `player_session.js` | PlaybackInfo transport, session adoption, visible-page heartbeat, keepalive stop, exit preparation. |
| `hls_mse.js` | fMP4 event-playlist loader, bounded fetch/timeout behavior, backpressure, trimming, MSE timebase. |
| `player_media_clock.js` | Pure time/buffer mapping helpers shared by loader, engine, and tests. |
| `player_recovery.js` / `_runner.js` | Pure failure classification and bounded decisions; applies retries, fallbacks, terminal errors. |
| `player_capabilities.js` | Feature/codec probes used to build the negotiation request. |
| `player_preferences.js` | Account cache/load/save, device prefs, track handoff, speed/style/mode/quality option tables. |
| `player_actions.js` | Preferences/quality/subtitle timing/chapter/speed actions, More menu, chapter/shortcut dialogs, track picker, Up Next handoff. |
| `player_stage.js` | Loading/error/ended presentation, state labels, announcements, focus handoff, stats rendering. |
| `player_view.js` | Route lifecycle and wiring of the controllers above. |
| `player_controls.js` | Transport/control listeners, speed menu, touch tap semantics, overlay idle wiring. |
| `player_shortcuts.js` | Global keyboard shortcuts and target guards (editable inputs, buttons, links, dialogs, menus). |
| `player_timeline.js` / `trickplay.js` | Scrub/seek UI, chapter markers, skip segments, preview thumbnails. |
| `player_tracks.js` / `track_picker.js` | `<track>` lifecycle, WebVTT cue offset, subtitle error tracking, dialog UI. |
| `player_next_up.js` | Pre-end card, ended countdown, ended actions. |
| `player_platform.js` | Media Session, PiP, Wake Lock, fullscreen fallback. |
| `player_a11y.js` | Live announcer and first-focus helper. |
| `player_chrome.js` / `player_stats.js` | Static DOM and in-place stats updates. |
| `player_menus.js` | More menu, chapters dialog, shortcut reference dialog. |
| `core/settings_playback.js` | Settings → Playback account-defaults form. |

The published Web build keeps the zero-bundler constraint: ES modules are
served as-is with no runtime dependencies, and the player CSS remains scoped
to `player.css` plus the existing M3 tokens.

## 4. Decisions and non-goals

- **No hls.js / Shaka / media-chrome / Video.js:** the server currently
  produces a single HLS rendition per session. The custom MSE stack already
  handles fMP4, backpressure, recovery, and strict CSP without a second
  framework or worker. If the planner later emits adaptive multi-rendition
  HLS, this decision should be revisited with measured bundle/memory costs.
- **Server remains authoritative:** codecs/capabilities are hints; the server
  decides the tier and returns a structured reason. The client never selects a
  transcode tier directly beyond the documented force flags.
- **No new schema migration:** account playback defaults use the existing
  `account_settings` table. Device-local state stays in `localStorage`.
- **System captions by default:** rather than forcing a black-box cue style,
  the default leaves caption rendering to the browser/OS for users who rely
  on platform caption preferences. The `high contrast` and `large` presets are
  explicit, external-CSS-only overrides.
- **MKV font attachments are not registered in the Web player:** the API still
  exposes them, but ASS/SSA styling is flattened to WebVTT, so registering
  extracted fonts would have no effect on cues. Fonts become relevant when
  ASS rendering/burn-in lands.
- **Deferred to a later phase:** ASS/PGS burn-in rendering, stream-copy
  keyframe-aligned seek for direct/remux paths, HDR/tone-mapping controls,
  per-item track memory/session state lists, SyncPlay/remote/cast/mini-player,
  adaptive multi-rendition HLS, and gesture-based volume/seek.

## 5. Verification

- **JavaScript unit tests:** `tests/web/player_recovery.test.mjs`,
  `player_capabilities.test.mjs`, `player_hls.test.mjs`,
  `player_preferences.test.mjs`, `player_engine_state.test.mjs`,
  `player_recovery_runner.test.mjs`, `player_shortcuts.test.mjs`, and
  `player_tracks.test.mjs` cover pure classification/decision logic, engine
  pause/seek/play-rejection state guards, recovery runner target/intent
  bookkeeping, capability mapping, MSE clock/backpressure/timebase math,
  preference normalization/device merge/handoff composition, shortcut target
  guards, and subtitle `<track>` lifecycle/cue offset/error reporting.
- **Browser audit:** `scripts/lib/audit-player.mjs` runs the real server and
  headless Chromium through direct-play start, Space-on-focused-button,
  back-scroll restoration, Escape exit, HLS/MSE episode startup, Media Session
  metadata, track picker/caption style, More menu, chapters, stats, shortcut
  help, quality ceiling re-negotiation (fresh HLS session plus `max_height`
  request assertion), Up Next countdown, dismiss, replay, and Next episode
  navigation with a manual subtitle choice asserted in the next episode's
  PlaybackInfo request (track handoff). Settings → Playback is exercised by
  the theme/settings audit (`audit-interactions.mjs`). The audit clears the
  cached account preferences
  between the Settings and player flows so it tests the seeded values. Run the
  full gate with:

  ```sh
  nix develop -c bash scripts/check-all.sh
  ```

- **Server tests:** `watch_playback_contract`, `watch_playback_preferences`,
  `watch_playback_sessions`, and the existing playback/security suites cover
  the wire contract, preference validation/persistence, session heartbeat and
  expiry, capability/track selection, and burn-in rejection.

## 6. Operational notes

- Account preferences are read once at player mount with a short timeout; a
  cached copy starts playback immediately and a background refresh updates the
  cache. A settings save updates the cache synchronously before navigation, so
  the next player start sees the new defaults.
- HLS session expiry is deliberately surfaced as `404` with
  `details.state: "expired"`. Proxies should not rewrite that body. The
  player's recovery path depends on recognizing it.
- Clients should heartbeat sessions every ~15 s while the page is visible
  (including pauses). A heartbeat after the 45 s lease has already elapsed
  returns `404`. The heartbeat is
  best-effort; the next HLS request drives renegotiation from the current
  position, so a paused/hidden player can briefly hold an expired session id
  until playback resumes.
