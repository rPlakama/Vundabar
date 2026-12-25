// Vundabar Web Shell — applies the pure recovery policy to a live
// PlaybackEngine: schedules a bounded reconnect/transcode/software retry, or
// moves the public player state to its terminal error state.

import { isAbortName } from './hls_mse.js';
import { RECOVERY_ACTIONS, classifyPlaybackFailure, decideRecovery, failureMessage } from './player_recovery.js';

const BACKGROUND_RETURN_GRACE_MS = 12_000;

function isDocumentHidden() {
  return typeof document !== 'undefined' && document.visibilityState === 'hidden';
}

function recordedPositionMs(engine) {
  const recorded = Number(engine._lastPositionMs);
  const fallback = Number(engine.getPositionMs());
  return Math.max(0, Math.round(Number.isFinite(recorded) ? recorded : Number.isFinite(fallback) ? fallback : 0));
}

/** True when returning to a previously backgrounded tab may have evicted the decoder/buffer. */
export function isAfterBackgroundReturn(engine, now = Date.now()) {
  const returnedAt = Number(engine && engine._returnedFromHiddenAt) || 0;
  return returnedAt > 0 && now - returnedAt <= BACKGROUND_RETURN_GRACE_MS;
}

/**
 * True when resuming playback via `engine.play()` must cleanly negotiate a
 * fresh source/session (e.g. expired HLS session, evicted MSE buffer, closed
 * MediaSource, or deferred background-tab error while paused).
 */
export function needsSourceReconnect(engine) {
  if (!engine || !engine.info) return false;
  if (engine._needsReconnectOnPlay || engine._sessionExpired) return true;
  const video = engine.video;
  if (video && video.error) return true;
  if (engine.mode === 'hls-mse') {
    if (!engine._mseLoader || (typeof engine._mseLoader.isClosed === 'function' && engine._mseLoader.isClosed())) {
      return true;
    }
    const ranges = video && video.buffered;
    if (!ranges || ranges.length === 0) return true;
    const cur = Number.isFinite(video.currentTime) ? video.currentTime : 0;
    if (video.readyState < 2 && typeof engine._isBufferedMediaSec === 'function' && !engine._isBufferedMediaSec(cur)) {
      return true;
    }
  }
  return false;
}

/** Track tab visibility so backgrounded paused sessions recover cleanly on return. */
export function bindPlayerVisibility(engine) {
  if (typeof document === 'undefined' || typeof document.addEventListener !== 'function') {
    return () => {};
  }
  const onVisibilityChange = () => {
    if (engine.destroyed || engine.exited) return;
    if (document.visibilityState === 'hidden') {
      engine._hiddenAtMs = Date.now();
      return;
    }
    if (engine._hiddenAtMs > 0) {
      engine._returnedFromHiddenAt = Date.now();
      engine._hiddenAtMs = 0;
    }
    if (engine._deferredRecovery && !engine._loading && engine.state !== 'error') {
      const pending = engine._deferredRecovery;
      engine._deferredRecovery = null;
      if (engine.playIntent) {
        void engine._negotiate({
          startPositionMs: pending.resumeAt,
          audioIndex: engine.selectedAudio,
          subtitleIndex: engine._subtitleRequestValue(),
          play: true,
          reason: pending.reason || 'reconnect',
        });
      } else {
        engine._needsReconnectOnPlay = true;
      }
    }
  };
  document.addEventListener('visibilitychange', onVisibilityChange);
  return () => {
    document.removeEventListener('visibilitychange', onVisibilityChange);
  };
}

export function handlePlaybackFailure(engine, error) {
  if (engine.destroyed || engine.exited || engine.state === 'error' || engine._recoveryTimer) return;
  if (isAbortName(error)) return;
  const kind = classifyPlaybackFailure(error);
  const resumeAt = recordedPositionMs(engine);

  // While the tab is hidden (especially when paused), Chromium can evict GPU
  // decoders or the server can reap an idle HLS session. Defer recovery until
  // the user returns to the tab instead of burning retry budgets in the dark.
  if (isDocumentHidden() && kind !== 'auth' && kind !== 'http' && kind !== 'abort') {
    engine._clearSeekDebounce();
    engine._teardownSource();
    engine._loading = false;
    engine._seeking = false;
    engine._pendingTargetMs = null;
    engine._lastPositionMs = resumeAt;
    engine._deferredRecovery = { resumeAt, reason: kind === 'session' ? 'session-expired' : 'reconnect' };
    engine._needsReconnectOnPlay = true;
    if (!engine.playIntent && engine.state !== 'ended') engine._setState('paused');
    return;
  }

  // If the user is paused and the HLS session expired (or Chromium invalidated
  // the paused decoder right after returning from a background tab), defer
  // renewal until Play instead of spawning an idle ffmpeg process or erroring.
  if (!engine.playIntent && (kind === 'session' || (isAfterBackgroundReturn(engine) && kind !== 'auth' && kind !== 'http'))) {
    if (kind === 'session') engine._sessionExpired = true;
    else engine._teardownSource();
    engine._needsReconnectOnPlay = true;
    if (engine.state !== 'ended') engine._setState('paused');
    return;
  }

  const decision = decideRecovery(error, {
    tier: engine.info && engine.info.tier,
    forceTranscode: engine._forceTranscode,
    attempts: engine._recoveryAttempts,
    afterBackgroundReturn: isAfterBackgroundReturn(engine),
  });
  if (decision.action === RECOVERY_ACTIONS.IGNORE) return;
  if (decision.action === RECOVERY_ACTIONS.FAIL) {
    finalizeFailure(engine, error, decision.kind);
    return;
  }

  const attempts = engine._recoveryAttempts;
  if (decision.action === RECOVERY_ACTIONS.TRANSCODE) {
    engine._forceTranscode = true;
    attempts.transcodeFallbacks += 1;
  } else if (decision.action === RECOVERY_ACTIONS.SOFTWARE) {
    engine._forceSoftware = true;
    attempts.softwareFallbacks += 1;
  } else if (decision.kind === 'session') {
    attempts.sessionRenewals += 1;
  } else {
    attempts.reconnects += 1;
  }

  engine._clearSeekDebounce();
  engine._teardownSource();
  engine._loading = true;
  engine._seeking = false;
  engine._pendingTargetMs = resumeAt;
  engine._lastPositionMs = resumeAt;
  engine._emit('loading', { reason: decision.reason || 'recovery' });
  engine._setState('loading');
  engine._emit('time', engine._timePayload(resumeAt));
  engine._recoveryTimer = setTimeout(() => {
    engine._recoveryTimer = 0;
    if (engine.destroyed || engine.exited) return;
    void engine._negotiate({
      startPositionMs: resumeAt,
      audioIndex: engine.selectedAudio,
      subtitleIndex: engine._subtitleRequestValue(),
      play: engine.playIntent,
      reason: decision.reason || 'recovery',
    });
  }, Math.max(0, Number(decision.delayMs) || 0));
}

function finalizeFailure(engine, error, kind) {
  engine._clearRecoveryTimer();
  engine.playIntent = false;
  engine._loading = false;
  engine._seeking = false;
  engine._pendingTargetMs = null;
  engine.error = {
    message: failureMessage(kind),
    kind,
    status: (error && error.status) || 0,
    detail: error && error.message ? String(error.message) : '',
    retryable: kind !== 'auth' && kind !== 'http',
  };
  // Release the failed source (loader, object URL/blob, pending fetches) so a
  // terminal error never leaves a background request or MediaSource alive.
  engine._teardownSource();
  void engine._session.stop({ keepalive: false });
  engine._setState('error');
  engine._emit('error', engine.error);
}

export default handlePlaybackFailure;
