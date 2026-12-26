// Vundabar Web Shell — `<video>` event bridge for the Watch playback engine.
//
// The engine now runs on a single real timeline: `video.currentTime` is the
// movie time end to end, so this bridge only maps raw HTMLMediaElement events
// onto the public state machine. There is no gap-skipper, no buffer-gap bridge
// and no rebuffer-pause hack — hls.js owns MSE buffering and stall recovery.
//
// `_pendingTargetMs` is the only position override: it is held while an
// explicit seek or a source-start seek is in flight and released as soon as
// `video.currentTime` reaches it (`seeked`, or `playing`/`timeupdate`).
//
// `bindVideoEvents(engine, video)` returns an unbind function.

import { attemptPlay, cancelWaiters } from './player_media_waiters.js';

const PENDING_TOLERANCE_MS = 1500;
const VIDEO_ERROR_FALLBACK_MS = 900;
const PAUSE_GUARD_MS = 500;

export const PLAYER_VIDEO_EVENTS = [
  'timeupdate', 'durationchange', 'loadedmetadata', 'progress',
  'play', 'playing', 'pause', 'waiting', 'canplay', 'canplaythrough',
  'seeking', 'seeked', 'ended', 'error', 'volumechange', 'ratechange', 'stalled',
];

function isLocked(engine) {
  if (typeof engine._isSeekingOrLoading === 'function') return engine._isSeekingOrLoading();
  return !!(engine._loading || engine._seeking || engine._seekDebounceTimer);
}

function hasPendingTarget(engine) {
  return engine._pendingTargetMs !== null && engine._pendingTargetMs !== undefined;
}

function currentMs(video) {
  const raw = Number(video && video.currentTime);
  return Number.isFinite(raw) && raw > 0 ? raw * 1000 : 0;
}

/** Release the pending position lock once `video.currentTime` reaches it. */
function settlePending(engine, video, toleranceMs = PENDING_TOLERANCE_MS) {
  if (!hasPendingTarget(engine)) return false;
  if (video.seeking) return false;
  if (Math.abs(currentMs(video) - Number(engine._pendingTargetMs)) > toleranceMs) return false;
  engine._pendingTargetMs = null;
  return true;
}

function syncLastPosition(engine, video) {
  if (typeof engine._syncLastPosition === 'function') {
    engine._syncLastPosition();
    return;
  }
  const position = Math.round(currentMs(video));
  if (Number.isFinite(position)) engine._lastPositionMs = position;
}

export function clearVideoErrorTimer(engine) {
  if (engine && engine._videoErrorTimer) {
    clearTimeout(engine._videoErrorTimer);
    engine._videoErrorTimer = 0;
  }
}

/**
 * In hls.js mode a media element `error` is usually followed by a fatal
 * `Hls.Events.ERROR` (or an automatic `recoverMediaError()` that resets
 * `video.error`). Give the adapter a short window before failing, so the
 * single media recovery attempt is not pre-empted by the engine.
 */
export function scheduleVideoErrorFallback(engine) {
  if (!engine || engine._videoErrorTimer) return;
  const delay = Number(engine._videoErrorFallbackMs) > 0 ? Number(engine._videoErrorFallbackMs) : VIDEO_ERROR_FALLBACK_MS;
  engine._videoErrorTimer = setTimeout(() => {
    engine._videoErrorTimer = 0;
    if (engine.destroyed || engine.state === 'error' || engine._recoveryTimer) return;
    if (!(engine.video && engine.video.error)) return;
    engine._fail(typeof engine._mediaError === 'function' ? engine._mediaError() : engine.video.error);
  }, delay);
  if (engine._videoErrorTimer && typeof engine._videoErrorTimer.unref === 'function') engine._videoErrorTimer.unref();
}

/**
 * @param {import('./playback_engine.js').PlaybackEngine} engine
 * @param {HTMLVideoElement} video
 * @returns {() => void}
 */
export function bindVideoEvents(engine, video) {
  const handler = (event) => {
    if (engine.destroyed) return;
    switch (event.type) {
      case 'timeupdate': {
        if (engine._seekDebounceTimer) break;
        settlePending(engine, video);
        const pending = hasPendingTarget(engine);
        if (!pending) {
          syncLastPosition(engine, video);
          if (
            !video.paused &&
            !video.seeking &&
            engine.playIntent &&
            video.readyState >= 3 &&
            (engine.state === 'buffering' || engine.state === 'loading')
          ) {
            engine._setState('playing');
          }
        }
        engine._emit('time', engine._timePayload());
        if (engine.state === 'playing' && !video.paused && engine._progress && typeof engine._progress.notePlaying === 'function') {
          engine._progress.notePlaying();
        }
        break;
      }
      case 'loadedmetadata':
      case 'durationchange': {
        if (!engine.info) break;
        const duration = engine.getDurationMs();
        if (duration > 0) engine.durationMs = Math.max(engine.durationMs, Math.round(duration));
        if (!isLocked(engine)) engine._emit('time', engine._timePayload());
        break;
      }
      case 'progress': {
        engine._emit('buffer', engine._bufferPayload());
        break;
      }
      case 'play': {
        if (engine._internalPause) break;
        if (!engine.playIntent) {
          if (typeof engine._pauseInternal === 'function') engine._pauseInternal();
          break;
        }
        if (isLocked(engine)) break;
        if (video.readyState >= 3) engine._setState('playing');
        else engine._setState('buffering');
        break;
      }
      case 'playing': {
        if (engine._internalPause) break;
        if (!engine.playIntent) {
          if (typeof engine._pauseInternal === 'function') engine._pauseInternal();
          if (engine.state !== 'ended' && engine.state !== 'error') engine._setState('paused');
          break;
        }
        if (isLocked(engine)) break;
        settlePending(engine, video);
        if (hasPendingTarget(engine) || video.seeking) {
          // hls.js began at the playlist start or is still seeking to the
          // resume target; playback is not at the target position yet.
          engine._setState('buffering');
          break;
        }
        syncLastPosition(engine, video);
        engine._setState('playing');
        engine._emit('time', engine._timePayload());
        break;
      }
      case 'canplay':
      case 'canplaythrough': {
        if (engine._internalPause) break;
        settlePending(engine, video);
        engine._emit('buffer', engine._bufferPayload());
        if (isLocked(engine) || !engine.playIntent) break;
        if (hasPendingTarget(engine)) break;
        if (video.paused) {
          if (video.readyState >= 2 && engine.state === 'buffering') void attemptPlay(engine);
        } else if (!video.seeking && video.readyState >= 3 && engine.state === 'buffering') {
          engine._setState('playing');
        }
        break;
      }
      case 'waiting':
      case 'stalled': {
        if (engine._internalPause || isLocked(engine)) break;
        if (!engine.playIntent) break;
        if (event.type === 'stalled' && video.readyState >= 3) break;
        if (engine.state === 'playing' || engine.state === 'buffering') {
          if (video.readyState < 3 || hasPendingTarget(engine)) engine._setState('buffering');
        }
        break;
      }
      case 'pause': {
        if (engine._internalPause || engine.completed) break;
        if (isLocked(engine) || engine._seeking) break;
        if (engine.state === 'loading' || engine.state === 'error' || engine.state === 'ended' || engine.state === 'idle') break;
        if (engine._pauseGuard && Date.now() - engine._pauseGuard < PAUSE_GUARD_MS) break;
        if (engine._hlsAdapter && engine._hlsAdapter.isRecovering) break;
        // `engine.pause()` already set playIntent=false + paused before the
        // media element fired `pause`; only external pauses reach this point.
        if (!engine.playIntent) break;
        engine.playIntent = false;
        syncLastPosition(engine, video);
        engine._setState('paused');
        if (engine._progress && typeof engine._progress.schedule === 'function') engine._progress.schedule();
        break;
      }
      case 'seeking': {
        if (engine._internalPause) break;
        engine._emit('time', engine._timePayload());
        break;
      }
      case 'seeked': {
        if (engine._internalPause) break;
        settlePending(engine, video);
        if (engine._tracks && typeof engine._tracks.sync === 'function') engine._tracks.sync();
        if (!engine._loading && !engine._seeking) {
          syncLastPosition(engine, video);
          engine._emit('time', engine._timePayload());
          if (engine._progress && typeof engine._progress.schedule === 'function') engine._progress.schedule();
        }
        // A seek that outlived the pending-lock timeout: data has now arrived
        // (`seeked`), so resume buffering/playing without an error state.
        if (!engine._seeking && !engine._loading && engine.playIntent && engine.state === 'buffering' && !hasPendingTarget(engine)) {
          if (video.paused) {
            if (video.readyState >= 2) void attemptPlay(engine);
          } else if (video.readyState >= 3) {
            engine._setState('playing');
          }
        }
        break;
      }
      case 'ended': {
        // Even during startup the natural end must win; `applySourceInfo`
        // detects `completed`/`state === 'ended'` and stops overriding it.
        if (engine._internalPause) break;
        handleEnded(engine);
        break;
      }
      case 'error': {
        if (engine._suppressVideoError || engine._internalPause) break;
        const hasAttr = typeof video.getAttribute === 'function';
        const hasSource = hasAttr ? !!video.getAttribute('src') || !!video.srcObject : true;
        if (!hasSource) break;
        if (engine.mode === 'hls-js' && engine._hlsAdapter && !engine._hlsAdapter.isClosed) {
          scheduleVideoErrorFallback(engine);
          break;
        }
        engine._fail(typeof engine._mediaError === 'function' ? engine._mediaError() : null);
        break;
      }
      case 'volumechange': {
        engine._emit('volume', {
          volume: video.muted ? 0 : video.volume,
          muted: !!video.muted,
          rawVolume: video.volume,
        });
        break;
      }
      default:
        break;
    }
  };
  for (const type of PLAYER_VIDEO_EVENTS) video.addEventListener(type, handler);
  return () => {
    for (const type of PLAYER_VIDEO_EVENTS) video.removeEventListener(type, handler);
  };
}

/**
 * Natural end of playback: flush watched progress, move to `ended`, and keep
 * the HLS session metadata alive so `replay()` can seek back to 0 and restart
 * FFmpeg transparently. The session is only stopped on prepareExit()/destroy().
 */
export function handleEnded(engine) {
  engine.completed = true;
  engine.playIntent = false;
  engine._clearSeekDebounce?.();
  engine._clearRecoveryTimer?.();
  engine._clearVideoErrorTimer?.();
  engine._seeking = false;
  engine._loading = false;
  // A `seeked`/`canplay` waiter for a seek-to-end or a short-media startup will
  // never settle after `ended`; release them so nothing waits on the timeouts.
  if (engine._waiters && typeof engine._waiters[Symbol.iterator] === 'function') cancelWaiters(engine._waiters);
  if (engine._seekWaiters && typeof engine._seekWaiters[Symbol.iterator] === 'function') cancelWaiters(engine._seekWaiters);
  engine._deferredRecovery = null;
  engine._needsReconnectOnPlay = false;
  engine._sessionExpired = false;
  engine._pendingTargetMs = null;
  const duration = engine.getDurationMs();
  if (duration > 0) engine._lastPositionMs = duration;
  else if (typeof engine._syncLastPosition === 'function') engine._syncLastPosition();
  engine._setState('ended');
  engine._emit('time', engine._timePayload(duration));
  engine._emit('ended', {});
  void engine._progress.flush({ positionMs: 0, watched: true, force: true, beacon: true });
}

export default bindVideoEvents;
