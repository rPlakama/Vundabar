// Vundabar Web Shell — applies the pure recovery policy to a live
// PlaybackEngine: schedules a bounded reconnect/transcode/software retry, or
// moves the public player state to its terminal error state.
//
// Recovery reconnects only for real failures (video error, closed hls.js
// adapter, expired session, deferred background-tab error). A paused healthy
// hls.js source is never torn down just because its buffers were evicted or
// its `readyState` dropped while the tab was hidden: pausing/unpausing is pure
// `video.pause()` / `video.play()`, and a parked server child respawns on the
// next segment request.

import { isAbortName } from './hls_adapter.js';
import { RECOVERY_ACTIONS, classifyPlaybackFailure, decideRecovery, failureMessage } from './player_recovery.js';

const BACKGROUND_RETURN_GRACE_MS = 12_000;

function isDocumentHidden() {
  return typeof document !== 'undefined' && document.visibilityState === 'hidden';
}

/**
 * Precise resume position for recovery/retry: prefer the live media clock
 * (`getPositionMs()` — `video.currentTime` or the pending seek target) while the
 * source is still attached, and only fall back to the last recorded position
 * once the media element was torn down (e.g. a deferred background-tab error).
 */
export function recordedPositionMs(engine) {
  let live = NaN;
  try {
    live = Number(engine.getPositionMs());
  } catch {
    live = NaN;
  }
  const recorded = Number(engine && engine._lastPositionMs);
  // In the terminal error state the source was already torn down (and the
  // media element may report currentTime 0 or a stale pause position); trust
  // the position `_fail()` captured before teardown.
  if (engine && engine.state === 'error' && Number.isFinite(recorded) && recorded > 0) {
    return Math.max(0, Math.round(recorded));
  }
  if (Number.isFinite(live) && live > 0) return Math.max(0, Math.round(live));
  if (Number.isFinite(recorded) && recorded > 0) return Math.max(0, Math.round(recorded));
  return Math.max(0, Math.round(Number.isFinite(live) ? live : 0));
}

/** True when returning to a previously backgrounded tab may have evicted the decoder/buffer. */
export function isAfterBackgroundReturn(engine, now = Date.now()) {
  const returnedAt = Number(engine && engine._returnedFromHiddenAt) || 0;
  return returnedAt > 0 && now - returnedAt <= BACKGROUND_RETURN_GRACE_MS;
}

function adapterClosed(engine) {
  const adapter = engine && engine._hlsAdapter;
  if (!adapter) return true;
  if (typeof adapter.isClosed === 'function') return !!adapter.isClosed();
  return !!adapter.isClosed;
}

/**
 * True when resuming playback via `engine.play()` must cleanly negotiate a
 * fresh source/session: deferred background-tab error, expired HLS session,
 * media element error, or a closed/missing hls.js adapter.
 */
export function needsSourceReconnect(engine) {
  if (!engine || !engine.info) return false;
  if (engine._needsReconnectOnPlay || engine._sessionExpired) return true;
  const video = engine.video;
  if (video && video.error) return true;
  if (engine.mode === 'hls-js' && adapterClosed(engine)) return true;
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

  // While the tab is hidden, Chromium can evict GPU decoders or the network can
  // drop. Defer recovery until the user returns to the tab instead of burning
  // retry budgets in the dark; `bindPlayerVisibility` resumes on return.
  if (isDocumentHidden() && kind !== 'auth' && kind !== 'http' && kind !== 'abort') {
    engine._clearSeekDebounce();
    engine._clearVideoErrorTimer?.();
    engine._teardownSource();
    engine._loading = false;
    engine._seeking = false;
    engine._pendingTargetMs = null;
    engine._lastPositionMs = resumeAt;
    engine._deferredRecovery = { resumeAt, reason: kind === 'session' ? 'session-expired' : 'reconnect' };
    engine._needsReconnectOnPlay = true;
    if (engine.playIntent) engine._setState('buffering');
    else if (engine.state !== 'ended') engine._setState('paused');
    return;
  }

  // If the user is paused and the session expired (or Chromium invalidated the
  // paused decoder right after returning from a background tab), defer renewal
  // until Play instead of spawning an idle ffmpeg process or erroring. A paused
  // hls.js source stays attached so the paused frame remains visible; `play()`
  // renegotiates at `resumeAt`. A startup that was already loading is torn down
  // so it cannot resolve later and override the paused state.
  if (!engine.playIntent && (kind === 'session' || (isAfterBackgroundReturn(engine) && kind !== 'auth' && kind !== 'http'))) {
    engine._clearSeekDebounce();
    engine._clearVideoErrorTimer?.();
    if (kind === 'session') {
      if (engine._loading) engine._teardownSource();
      engine._sessionExpired = true;
    } else {
      engine._teardownSource();
    }
    engine._loading = false;
    engine._seeking = false;
    engine._pendingTargetMs = null;
    engine._lastPositionMs = resumeAt;
    engine._needsReconnectOnPlay = true;
    // An in-flight paused seek waiter is cancelled so it cannot linger for the
    // 20 s seek timeout after the source stopped loading.
    if (typeof engine._nextSeekEpoch === 'function' && engine._seekWaiters && engine._seekWaiters.size > 0) engine._nextSeekEpoch();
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
  engine._clearVideoErrorTimer?.();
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
  engine._clearVideoErrorTimer?.();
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
  // Release the failed source (hls.js instance, pending fetches, waiters) so a
  // terminal error never leaves a background request or MSE instance alive.
  engine._teardownSource();
  void engine._session.stop({ keepalive: false });
  engine._setState('error');
  engine._emit('error', engine.error);
}

export default handlePlaybackFailure;
