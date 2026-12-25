// Vundabar Web Shell — applies the pure recovery policy to a live
// PlaybackEngine: schedules a bounded reconnect/transcode/software retry, or
// moves the public player state to its terminal error state.

import { isAbortName } from './hls_mse.js';
import { RECOVERY_ACTIONS, decideRecovery, failureMessage } from './player_recovery.js';

export function handlePlaybackFailure(engine, error) {
  if (engine.destroyed || engine.exited || engine.state === 'error' || engine._recoveryTimer) return;
  if (isAbortName(error)) return;
  const decision = decideRecovery(error, {
    tier: engine.info && engine.info.tier,
    forceTranscode: engine._forceTranscode,
    attempts: engine._recoveryAttempts,
  });
  if (decision.action === RECOVERY_ACTIONS.IGNORE) return;
  if (decision.action === RECOVERY_ACTIONS.FAIL) {
    finalizeFailure(engine, error, decision.kind);
    return;
  }

  // The negotiation/seek paths clear `_pendingTargetMs` (and the media element
  // may already be torn down) before reporting a failure, so `getPositionMs()`
  // can no longer see the position we were resuming to. `_lastPositionMs` is
  // maintained by the negotiate/seek/time paths specifically for this.
  const recorded = Number(engine._lastPositionMs);
  const fallback = Number(engine.getPositionMs());
  const resumeAt = Math.max(0, Math.round(Number.isFinite(recorded) ? recorded : Number.isFinite(fallback) ? fallback : 0));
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
