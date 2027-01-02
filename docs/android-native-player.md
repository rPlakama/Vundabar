# Android Native Player — Media3 Jetpack layer + in-house Rust/NDK engine

Status: implemented on `master` (Android client, Listen server backend and Nix/NDK
packaging). This document records the architecture, the public contracts and the
verification evidence for the self-hosted player work.

## Direction

Vundabar's Android client keeps **Media3 as the Jetpack media layer** and uses the
in-house Rust crate `mobile/rust-core` as the **only actual playback backend**
(demux, decode, AAudio output, queueing, clock and recovery). Media3 is not removed:

- `Player` / `SimpleBasePlayer` is the public player contract;
- `MediaSession` / `MediaSessionService` owns the platform session, media keys,
  external controllers, foreground `mediaPlayback` lifecycle and media notification;
- `PlayerView` is the video surface on Watch;
- ExoPlayer remains only as the Watch fallback when the native library is absent
  from the APK (it is never used by Listen and is never the native Watch decoder).

The Rust core is built for all four Android ABIs (`arm64-v8a`, `armeabi-v7a`,
`x86_64`, `x86`) and packaged into debug/release APKs through Nix.

## Runtime architecture

```
Compose screens / HUD / mini player
        │
        ├─ Watch: Media3 PlayerView ── WatchMedia3Player (SimpleBasePlayer)
        │         Media3 MediaSession ── WatchPlayerActions ──┐
        │                                                      │
        └─ Listen: Media3 MediaSessionService                  │
                  ├─ MediaSession + default MediaStyle         │
                  │  notification (ListenMedia3NotificationProvider)
                  └─ ListenMedia3Player (SimpleBasePlayer)     │
                           │ commands/state                    │
                           └─ ListenPlaybackController ────────┤
                                                               ▼
                                         RustPlayerBridge (JNI)
                                                               │
                                      libvundabar_mobile_core.so
                           ┌───────────────────────────────────┴──────────────┐
                           │ source/reader/http → demux (MP4/MKV/MP3/FLAC/   │
                           │ OGG/WAV/HLS) → AMediaCodec → PCM ring → AAudio   │
                           │ queue state machine / sync / recovery             │
                           └──────────────────────────────────────────────────┘
```

### Rust core (`mobile/rust-core`)

- **Streaming source layer** (`player/source.rs`, `reader.rs`, `http.rs`): bounded
  local `pread`, HTTP Range random access with auth headers/CSRF, retry and
  ETag/If-Range, plus HLS fMP4 segments; no whole-file buffering and no 2 MiB
  truncation.
- **Pure-Rust demuxers** (`demux_mp4.rs`, `mp4_file.rs`, `mkv_stream.rs`,
  `demux_mkv.rs`, `demux_mp3.rs`, `demux_flac.rs`, `flac_bitstream.rs`,
  `demux_ogg.rs`, `demux_wav.rs`, `demux_hls.rs`, `demux.rs`): MP4/M4A, MKV,
  MP3, FLAC (16/24-bit), Ogg Vorbis/Opus, WAV and fMP4/CMAF HLS. `AMediaExtractor`
  is intentionally not required because its custom data source is API 28 while
  `minSdk` is 26.
- **Android output** (`android_pipeline.rs`, `android_decode.rs`, `android_codec.rs`,
  `ndk_ffi.rs`, `ndk_media.rs`): `AMediaCodec` video/audio decode to `Surface` /
  PCM ring; `AAudio` low-latency callback output with underrun recovery; audio
  master clock and video scheduling; explicit EOS, seek flush, input/output
  backpressure and A/V re-sync. All JNI/NDK FFI is wrapped in safe Rust with
  documented `SAFETY` blocks.
- **Queue** (`queue.rs`, `engine_queue.rs`): pure Rust state machine shared by
  host tests and JNI. Queue order, shuffle order, repeat `off/all/one`, next/prev
  with the 3 s restart threshold, enqueue, play-next, remove, move, play-index,
  set-queue, clear and auto-advance/preload; behaviour matches
  `web/js/listen/audio_engine.js`.
- **Sync/recovery** (`sync.rs`, `engine.rs`, `engine_session.rs`, `pipeline.rs`,
  `host_pipeline.rs`): state machine, preloading the next item, error state
  recovery, deterministic host test pipeline and Android pipeline selection.
- **JNI contract** (`jni_bridge.rs`): reuses the existing `RustPlayerBridge`
  methods and adds
  `nativeQueueCommand(handle: Long, commandJson: String): Boolean`.
  `nativeOpen` remains compatible for Watch. Snapshot additions are
  `queue_index` (original items index, `-1` for empty), `queue_len`, `shuffle`,
  `repeat`, `current_title/artist/album/cover_url`, `is_audio_only`.

### Watch

- `PlayerScreen` keeps the existing Compose HUD, gestures, subtitles, OSD and TV
  D-pad behaviour.
- Native path: `PlayerVideoSurface` hosts a Media3 `PlayerView`
  (`useController=false`, resize mode mapped from `PlayerAspectMode`) bound to a
  `WatchMedia3Player` (`SimpleBasePlayer`). `handleSetVideoOutput` forwards the
  `SurfaceView`/`SurfaceHolder`/`Surface` to `RustPlayerBridge.nativeSetSurface`;
  first-frame events retire the shutter, with a transparent shutter as a safety
  net. Commands/media keys route through `WatchPlayerActions` back into the
  existing ViewModel/Rust bridge. `PlayerMediaSession` publishes the Media3
  `MediaSession` and keeps the PiP lease (`ActivityPipLeaseRegistry`/`PipStateHolder`).
- Fallback path: when `libvundabar_mobile_core.so` is not loaded,
  `PlayerFallbackExo` creates the tuned ExoPlayer and the same media layer binds
  to it; behaviour is unchanged.

### Listen

- `ListenPlaybackController` remains the single source of truth for queue and
  transport and the only caller of the native engine. It implements
  `ListenMedia3Target` (`currentState`, `play/pause`, `seekTo`, `next/previous`,
  `playIndex`, `replaceQueue`, `enqueue`, `removeAt`, `move`, `setRepeat`,
  `setShuffle`, `clear`).
- `ListenMedia3Player` (`SimpleBasePlayer`) projects controller state into a
  Media3 timeline (queue → `MediaItem`s, metadata/artwork, buffering/playing/
  ended/error, position/duration, repeat/shuffle, commands). Commands are mapped
  by `ListenMedia3Commands`; next/previous go through the engine's shuffle and
  repeat rules; queue edits replay single-item `enqueue`/`move`/`removeAt`.
- `ListenPlaybackService` is a Media3 `MediaSessionService` (Hilt
  `@AndroidEntryPoint`) with `MediaSession`, `ListenMedia3NotificationProvider`
  (`DefaultMediaNotificationProvider` with "Artist · Album" copy), a
  `ListenArtworkBitmapLoader` reusing the shared Coil/ImagePipeline, and a
  foreground-start placeholder + 3.5 s watchdog so a failed/empty start cannot
  leave `startForegroundService` without `startForeground`. The service keeps
  the `EXTRA_OPEN_ROUTE="listen/now"` content intent consumed by `MainActivity`.
- Audio focus (duck/transient loss + resume/permanent loss),
  `ACTION_AUDIO_BECOMING_NOISY` and the partial wake lock live in
  `ListenPlaybackAudioSession` (Media3 does not manage focus for custom players).
- Listen UI (`feature/listen/ui/**`, `ListenDtos.kt`, `VundabarApi`) includes
  Home, library albums/tracks, album/artist/track details, likes, history,
  Now Playing (responsive phone/landscape/tablet layouts, queue moves/removes,
  D-pad focus, accessible semantics), mini player, progress throttling/reporting
  to `POST /api/v1/listen/tracks/{id}/progress`, and notification deep-link
  routing to `listen/now`.
- `AppViewModel` clears Listen playback on session invalidation, sign-out and
  server switch (in addition to the controller's own queue mirror).

### Server Listen backend

- `server/crates/vundabar-server/src/listen/**`: scanning (`vundabar_probe::audio`
  for FLAC/WAV/MP3/OGG/Opus), incremental/idempotent upsert/prune, embedded and
  folder artwork with palette cache, keyset-paginated home/libraries/albums/
  artists/tracks, likes, progress/history, HTTP Range streaming with ETag/
  If-Range/ACL, `space=listen` FTS search, and a Subsonic-compatible subset
  (`/rest/ping|getMusicFolders|getAlbumList2|getAlbum|getArtist|stream|scrobble|getCoverArt`).
- `CAP_LISTEN` is advertised in the default capability list.

## Build and packaging

- `mobile/package.nix` fetches the official Rust 1.98.1 host compiler and
  matching Android target stds (`aarch64-linux-android`,
  `armv7-linux-androideabi`, `x86_64-linux-android`, `i686-linux-android`,
  plus the host std), merged into a `rustc` sysroot with `autoPatchelf` support.
  The pinned nixpkgs NDK `29.0.14206865` provides API 26 clang wrappers.
- `rustCoreFor` builds each ABI with vendored Cargo sources
  (`rustPlatform.importCargoLock`), linking with the NDK clang/`llvm-ar`.
  `mobileCoreJni` collects `jniLibs/<abi>/libvundabar_mobile_core.so` for all
  four ABIs. `VUNDABAR_JNI_LIBS` is passed to Gradle and added as a `jniLibs`
  source directory; `proguard-rules.pro` keeps the JNI bridge package.
- The APK install check asserts the four `libvundabar_mobile_core.so` entries.
- Updated Gradle lockfile entries: `androidx.media3:media3-session:1.8.0` and
  `androidx.media:media:1.7.0` (transitive of Media3 Session) in
  `mobile/deps.json`; `media3-exoplayer`, `media3-exoplayer-hls`, `media3-ui`
  and `media3-common` remain.
- Because Nix flakes only copy tracked/staged files into the store, new source
  files must be `git add`ed before `nix build`.

Commands:

```sh
export XDG_CACHE_HOME="$PWD/.nix-cache" XDG_STATE_HOME="$PWD/.nix-state"
nix build .#mobile-rust-core      # four ABI .so
nix build .#mobile-tests          # Android JVM tests in sandbox
nix build .#mobile                # debug APK (native libs included)
nix build .#mobile-release        # R8/lintVital unsigned release APK
```

## Verification evidence

| Check | Result |
| :--- | :--- |
| Rust host tests (`cargo test` in `mobile/rust-core`) | 120 passed / 0 failed (run repeatedly) |
| Rust modularity + secret scan | PASS, every `.rs` <800 LOC, no non-test unwrap/expect/panic |
| Android JVM tests | 511 tests / 47 classes / 0 failures (listen.playback 146; watch.player 79) |
| Android debug/release builds | `:app:testDebugUnitTest :app:assembleDebug` + `:app:assembleRelease` (R8 + lintVital) succeed |
| Nix Android tests | `nix build .#mobile-tests` succeeds offline (511 tests) |
| Nix debug + release APKs | `nix build .#mobile .#mobile-release` succeed: 46 MB debug / 23 MB unsigned R8 release; both contain all four ABI `.so`; `aapt2` reports `native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'`, debug/release package ids and Leanback launcher intact |
| APK native libs | arm64 4.4 MB, armeabi-v7a 3.0 MB, x86 4.6 MB, x86_64 4.9 MB (unstripped sizes reported by `unzip -l`) |
| APK Media3/JNI classes | debug DEX contains `ListenMedia3Player`, `WatchMedia3Player`, `MediaSessionService`, `DefaultMediaNotificationProvider`, `SimpleBasePlayer` and `nativeQueueCommand`; obsolete platform notification class is absent; release keeps service/session classes and JNI entry points after R8 |
| Server Listen tests | `listen::` 35 passed; `vundabar-server --lib` 333 passed; `vundabar-types` 34; `vundabar-probe` 32; targeted integration tests pass |
| Formatting / Clippy | `cargo fmt --all --check` passes (pre-existing dense-format baseline cleaned; `audio` and `translation_resolver` split into <800 LOC modules); `cargo clippy --all-targets --no-deps -- -D warnings` passes workspace-wide |
| Modularity | `scripts/check-modularity.sh` PASS |

Two stale integration expectations inherited from `d705398` were aligned while
running the full workspace suite: (1) `read_reflowable` now expects the
normalized lowercase `translated_lang` (`pt-br`) that `d705398` introduced, and
(2) `watch_playback_preferences` now inspects the unified
`account.preferences.v1` document (the legacy playback endpoint writes through
the unified store); additionally a failed translation job's retry now clears
its endpoint/model/fingerprint snapshot so the retry resolves the account's
current preferences instead of replaying a stale failing endpoint.

Known pre-existing / follow-up items:

- Real-device/emulator playback has not been run in this environment: surface
  lifecycle/PiP, `AMediaCodec`/`AAudio` output, audio focus/ducking, notification
  actions, Bluetooth/AVRCP keys and Android Auto controllers are validated only
  by cross-compile/link, static APK checks and JVM/unit tests.
- Media3 Listen uses the default notification/session lifecycle: notifications
  stay after natural end/error (play restarts), and paused foreground service
  lifetime is Media3's user-engaged timeout (~10 minutes). Listen queue is
  in-memory; process-death resumption is not persisted.
- HLS support is fMP4/CMAF only; server-side transcoding/remux and WMA/MPEG-TS
  HLS remain future work. M4A/AAC are not scanned into the Listen library yet
  (probe supports FLAC/WAV/MP3/OGG/Opus).
- The full `scripts/check-all.sh` visual/WASM gates are not affected by this
  round; the Rust/Android gates were run individually (fmt, clippy, JS syntax,
  tests, modularity) and are green.
- Listen collections/playlists and `space=all` search inclusion are not
  implemented; `space=listen` and the Listen UI cover albums/artists/tracks,
  likes, history and now playing.
