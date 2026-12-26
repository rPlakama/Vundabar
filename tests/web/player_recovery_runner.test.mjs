import test from 'node:test';
import assert from 'node:assert/strict';

import { createRecoveryAttempts, playbackError } from '../../web/js/player/player_recovery.js';
import {
  handlePlaybackFailure,
  isAfterBackgroundReturn,
  needsSourceReconnect,
  recordedPositionMs,
} from '../../web/js/player/player_recovery_runner.js';

function fail(message, extra = {}) {
  return Object.assign(new Error(message), extra);
}

function fakeAdapter({ closed = false } = {}) {
  return {
    isClosed: closed,
    isRecovering: false,
    destroyed: 0,
    destroy() {
      this.destroyed += 1;
      this.isClosed = true;
    },
  };
}

function fakeEngine(overrides = {}) {
  const engine = {
    destroyed: false,
    exited: false,
    state: 'paused',
    mode: 'hls-js',
    info: { tier: 'remux' },
    _forceTranscode: false,
    _forceSoftware: false,
    _recoveryAttempts: createRecoveryAttempts(),
    _recoveryTimer: 0,
    _videoErrorTimer: 0,
    _lastPositionMs: 60_000,
    playIntent: true,
    selectedAudio: 1,
    calls: [],
    tornDown: 0,
    tornDownAdapterDestroyed: null,
    stopped: 0,
    errors: [],
    _hlsAdapter: fakeAdapter(),
    _needsReconnectOnPlay: false,
    _sessionExpired: false,
    _subtitleRequestValue: () => -1,
    _session: {
      stop: () => {
        engine.stopped += 1;
        return Promise.resolve();
      },
    },
    // Simulates the media element being torn down: the visible position is 0
    // even though the request targeted 60s (the regression this guards).
    getPositionMs: () => 0,
    _clearSeekDebounce() {},
    _clearVideoErrorTimer() {
      if (this._videoErrorTimer) {
        clearTimeout(this._videoErrorTimer);
        this._videoErrorTimer = 0;
      }
    },
    _teardownSource() {
      this.tornDown += 1;
      if (this._hlsAdapter && typeof this._hlsAdapter.destroy === 'function') {
        this.tornDownAdapterDestroyed = this._hlsAdapter.destroyed;
        this._hlsAdapter.destroy();
      }
      this._needsReconnectOnPlay = false;
      this._sessionExpired = false;
      this._pendingTargetMs = null;
    },
    _emit(type, payload) {
      if (type === 'error') this.errors.push(payload);
    },
    _setState(next) {
      this.state = next;
    },
    _timePayload(positionMs) {
      return { positionMs };
    },
    _negotiate: async (options) => {
      engine.calls.push(options);
    },
    _clearRecoveryTimer() {
      if (this._recoveryTimer) {
        clearTimeout(this._recoveryTimer);
        this._recoveryTimer = 0;
      }
    },
    ...overrides,
  };
  return engine;
}

test('recovery resumes from the live position when the media element is still attached', async () => {
  const engine = fakeEngine({ _lastPositionMs: 60_000, getPositionMs: () => 61_234 });
  handlePlaybackFailure(engine, playbackError('session', 'expired', { status: 404, details: { state: 'expired' } }));
  assert.equal(engine.calls.length, 0, 'negotiation is deferred until the recovery timer fires');
  assert.equal(engine.tornDown, 1);
  assert.equal(engine.tornDownAdapterDestroyed, 0, 'the adapter is destroyed during teardown');
  await new Promise((resolve) => setTimeout(resolve, 15));
  assert.equal(engine.calls.length, 1);
  assert.equal(engine.calls[0].startPositionMs, 61_234, 'exact currentTime wins over the stale recorded position');
  assert.equal(engine.calls[0].reason, 'session-expired');
  assert.equal(engine.calls[0].play, true);
  assert.equal(engine._recoveryAttempts.sessionRenewals, 1);
  assert.equal(engine.state, 'loading');
});

test('recovery falls back to the recorded target after teardown (media clock at 0)', async () => {
  const engine = fakeEngine({ _lastPositionMs: 60_000, getPositionMs: () => 0 });
  handlePlaybackFailure(engine, playbackError('session', 'expired', { status: 404, details: { state: 'expired' } }));
  await new Promise((resolve) => setTimeout(resolve, 15));
  assert.equal(engine.calls.length, 1);
  assert.equal(engine.calls[0].startPositionMs, 60_000);
  assert.equal(engine.calls[0].reason, 'session-expired');
  assert.equal(engine.calls[0].play, true);
});

test('recordedPositionMs prefers the live clock and falls back safely', () => {
  assert.equal(recordedPositionMs({ getPositionMs: () => 61_234, _lastPositionMs: 60_000 }), 61_234);
  assert.equal(recordedPositionMs({ getPositionMs: () => 0, _lastPositionMs: 60_000 }), 60_000);
  assert.equal(recordedPositionMs({ getPositionMs: () => Number.NaN, _lastPositionMs: 12_345 }), 12_345);
  assert.equal(recordedPositionMs({ getPositionMs: () => 0, _lastPositionMs: 0 }), 0);
});

test('recovery uses the current play intent after a user pause during the delay', async () => {
  const engine = fakeEngine({ _lastPositionMs: 12_000, getPositionMs: () => 12_000 });
  handlePlaybackFailure(engine, playbackError('session', 'expired', { status: 404 }));
  engine.playIntent = false;
  await new Promise((resolve) => setTimeout(resolve, 15));
  assert.equal(engine.calls[0].play, false);
  assert.equal(engine.calls[0].startPositionMs, 12_000);
});

test('terminal auth failures tear down the source and keep retry disabled', () => {
  const engine = fakeEngine();
  handlePlaybackFailure(engine, fail('forbidden', { status: 403 }));
  assert.equal(engine.calls.length, 0);
  assert.equal(engine.state, 'error');
  assert.equal(engine.tornDown, 1);
  assert.equal(engine.stopped, 1);
  assert.equal(engine.errors.length, 1);
  assert.equal(engine.errors[0].retryable, false);
  assert.equal(engine.playIntent, false);
});

test('aborts are ignored without touching state or tearing down', () => {
  const engine = fakeEngine();
  const abort = fail('aborted', { name: 'AbortError' });
  handlePlaybackFailure(engine, abort);
  assert.equal(engine.tornDown, 0);
  assert.equal(engine.state, 'paused');
});

test('paused expired session defers renewal until play() instead of erroring', () => {
  const engine = fakeEngine({ playIntent: false, state: 'paused', getPositionMs: () => 42_000, _lastPositionMs: 41_000 });
  engine._hlsAdapter.isClosed = true;
  handlePlaybackFailure(engine, playbackError('session', 'expired', { status: 404, details: { state: 'expired' } }));
  assert.equal(engine.state, 'paused');
  assert.equal(engine.errors.length, 0);
  assert.equal(engine.tornDown, 0, 'the paused source stays attached for a fast play() reconnect');
  assert.equal(engine.calls.length, 0);
  assert.equal(engine._needsReconnectOnPlay, true);
  assert.equal(engine._sessionExpired, true);
  assert.equal(engine._lastPositionMs, 42_000);
  assert.equal(needsSourceReconnect(engine), true);
});

test('paused-during-startup session expiry tears down the in-flight startup', () => {
  const engine = fakeEngine({
    playIntent: false,
    state: 'loading',
    _loading: true,
    getPositionMs: () => 30_000,
    _lastPositionMs: 0,
  });
  engine._hlsAdapter.isClosed = true;
  handlePlaybackFailure(engine, playbackError('session', 'expired', { status: 404, details: { state: 'expired' } }));
  assert.equal(engine.state, 'paused');
  assert.equal(engine.tornDown, 1, 'no pending startup may resolve after the pause/session failure');
  assert.equal(engine._loading, false);
  assert.equal(engine._sessionExpired, true);
  assert.equal(engine._needsReconnectOnPlay, true);
  assert.equal(engine._lastPositionMs, 30_000);
  assert.equal(engine.calls.length, 0);
  assert.equal(needsSourceReconnect(engine), true);
});

test('paused media failure right after a background return defers with a teardown', () => {
  const engine = fakeEngine({
    playIntent: false,
    state: 'paused',
    _returnedFromHiddenAt: Date.now(),
    getPositionMs: () => 0,
    _lastPositionMs: 33_000,
  });
  handlePlaybackFailure(engine, fail('decode failed', { kind: 'media', name: 'MediaError' }));
  assert.equal(engine.state, 'paused');
  assert.equal(engine.errors.length, 0);
  assert.equal(engine.calls.length, 0);
  assert.equal(engine.tornDown, 1, 'the invalidated decoder is torn down');
  assert.equal(engine._needsReconnectOnPlay, true);
  assert.equal(engine._lastPositionMs, 33_000);
});

test('hidden-tab failures defer recovery until the tab is visible again', () => {
  const previous = globalThis.document;
  globalThis.document = {
    visibilityState: 'hidden',
    addEventListener() {},
    removeEventListener() {},
  };
  try {
    const engine = fakeEngine({ getPositionMs: () => 61_500, _lastPositionMs: 60_000 });
    handlePlaybackFailure(engine, playbackError('network', 'dropped', { status: 0 }));
    assert.equal(engine.calls.length, 0, 'no retries are burned while hidden');
    assert.equal(engine.errors.length, 0);
    assert.equal(engine.tornDown, 1);
    assert.equal(engine.state, 'buffering');
    assert.deepEqual(engine._deferredRecovery, { resumeAt: 61_500, reason: 'reconnect' });
    assert.equal(engine._needsReconnectOnPlay, true);
    assert.equal(engine._lastPositionMs, 61_500);
  } finally {
    if (previous === undefined) delete globalThis.document;
    else globalThis.document = previous;
  }
});

test('active network failures reconnect once through the recovery timer', () => {
  const engine = fakeEngine({ playIntent: true, getPositionMs: () => 30_000 });
  handlePlaybackFailure(engine, playbackError('network', 'dropped', { status: 503 }));
  assert.equal(engine.calls.length, 0);
  assert.equal(engine.state, 'loading');
  assert.equal(engine.tornDown, 1);
  assert.equal(engine._recoveryAttempts.reconnects, 1);
  assert.ok(engine._recoveryTimer !== 0, 'a delayed reconnect is scheduled');
  assert.equal(engine._lastPositionMs, 30_000);
  engine._clearRecoveryTimer();
  assert.equal(engine._recoveryTimer, 0);
});

test('media failures escalate to transcode; hardware transcode failures escalate to software', async () => {
  const engine = fakeEngine({ info: { tier: 'remux' } });
  handlePlaybackFailure(engine, fail('decode failed', { kind: 'media', name: 'MediaError' }));
  assert.equal(engine._forceTranscode, true);
  assert.equal(engine._recoveryAttempts.transcodeFallbacks, 1);
  await new Promise((resolve) => setTimeout(resolve, 15));
  assert.equal(engine.calls.length, 1);
  assert.equal(engine.calls[0].reason, 'transcode-fallback');
  assert.equal(engine.calls[0].play, true);

  const hw = fakeEngine({ info: { tier: 'hw_transcode' } });
  handlePlaybackFailure(hw, fail('encode failed', { kind: 'media', name: 'MediaError' }));
  assert.equal(hw._forceSoftware, true);
  assert.equal(hw._forceTranscode, false);
  assert.equal(hw._recoveryAttempts.softwareFallbacks, 1);
  hw._clearRecoveryTimer();
});

test('isAfterBackgroundReturn only matches a recent return', () => {
  const now = 1_000_000;
  assert.equal(isAfterBackgroundReturn({ _returnedFromHiddenAt: now - 5_000 }, now), true);
  assert.equal(isAfterBackgroundReturn({ _returnedFromHiddenAt: now - 60_000 }, now), false);
  assert.equal(isAfterBackgroundReturn({ _returnedFromHiddenAt: 0 }, now), false);
  assert.equal(isAfterBackgroundReturn(null, now), false);
});

test('needsSourceReconnect only reconnects for real failures, not evicted buffers or low readyState', () => {
  const healthy = {
    info: { tier: 'remux' },
    mode: 'hls-js',
    _needsReconnectOnPlay: false,
    _sessionExpired: false,
    _hlsAdapter: { isClosed: false },
    video: { error: null, readyState: 0, currentTime: 0, buffered: { length: 0 } },
  };
  // A paused hls.js source whose buffer was evicted / readyState dropped is
  // still healthy: play() must not renegotiate or restart the session.
  assert.equal(needsSourceReconnect(healthy), false);
  assert.equal(needsSourceReconnect({ ...healthy, video: { ...healthy.video, readyState: 4, buffered: { length: 1 } } }), false);

  assert.equal(needsSourceReconnect({ ...healthy, _hlsAdapter: { isClosed: true } }), true);
  assert.equal(needsSourceReconnect({ ...healthy, _hlsAdapter: { isClosed: () => true } }), true);
  assert.equal(needsSourceReconnect({ ...healthy, _hlsAdapter: null }), true);
  assert.equal(needsSourceReconnect({ ...healthy, video: { ...healthy.video, error: { code: 3 } } }), true);
  assert.equal(needsSourceReconnect({ ...healthy, _needsReconnectOnPlay: true }), true);
  assert.equal(needsSourceReconnect({ ...healthy, _sessionExpired: true }), true);

  // Direct/native sources have no adapter to inspect.
  assert.equal(needsSourceReconnect({ ...healthy, mode: 'direct', _hlsAdapter: null }), false);
  assert.equal(needsSourceReconnect({ ...healthy, mode: 'hls-native', _hlsAdapter: null }), false);
  assert.equal(needsSourceReconnect({ ...healthy, info: null }), false);
  assert.equal(needsSourceReconnect(null), false);
});
