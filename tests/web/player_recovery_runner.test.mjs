import test from 'node:test';
import assert from 'node:assert/strict';

import { createRecoveryAttempts } from '../../web/js/player/player_recovery.js';
import {
  handlePlaybackFailure,
  needsSourceReconnect,
} from '../../web/js/player/player_recovery_runner.js';

function fail(message, extra = {}) {
  return Object.assign(new Error(message), extra);
}

function fakeEngine(overrides = {}) {
  const engine = {
    destroyed: false,
    exited: false,
    state: 'paused',
    mode: 'hls-mse',
    info: { tier: 'remux' },
    _forceTranscode: false,
    _forceSoftware: false,
    _recoveryAttempts: createRecoveryAttempts(),
    _recoveryTimer: 0,
    _lastPositionMs: 60_000,
    playIntent: true,
    selectedAudio: 1,
    calls: [],
    tornDown: false,
    stopped: 0,
    errors: [],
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
    _teardownSource() {
      this.tornDown = true;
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

test('recovery resumes from the recorded target, not the torn-down media clock', async () => {
  const engine = fakeEngine();
  handlePlaybackFailure(engine, fail('expired', { kind: 'session', status: 404 }));
  assert.equal(engine.calls.length, 0, 'negotiation is deferred until the recovery timer fires');
  await new Promise((resolve) => setTimeout(resolve, 15));
  assert.equal(engine.calls.length, 1);
  assert.equal(engine.calls[0].startPositionMs, 60_000);
  assert.equal(engine.calls[0].reason, 'session-expired');
  assert.equal(engine.calls[0].play, true);
  assert.equal(engine._recoveryAttempts.sessionRenewals, 1);
  assert.equal(engine.state, 'loading');
});

test('recovery uses the current play intent after a user pause during the delay', async () => {
  const engine = fakeEngine({ _lastPositionMs: 12_000 });
  handlePlaybackFailure(engine, fail('expired', { kind: 'session', status: 404 }));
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
  assert.equal(engine.tornDown, true);
  assert.equal(engine.stopped, 1);
  assert.equal(engine.errors.length, 1);
  assert.equal(engine.errors[0].retryable, false);
  assert.equal(engine.playIntent, false);
});

test('aborts are ignored without touching state or tearing down', () => {
  const engine = fakeEngine();
  const abort = fail('aborted', { name: 'AbortError' });
  handlePlaybackFailure(engine, abort);
  assert.equal(engine.tornDown, false);
  assert.equal(engine.state, 'paused');
});

test('paused expired session defers renewal until play() instead of erroring', () => {
  const engine = fakeEngine({ playIntent: false, state: 'paused' });
  handlePlaybackFailure(engine, fail('expired', { kind: 'session', status: 404 }));
  assert.equal(engine.state, 'paused');
  assert.equal(engine.errors.length, 0);
  assert.equal(engine._needsReconnectOnPlay, true);
  assert.equal(engine._sessionExpired, true);
  assert.equal(needsSourceReconnect(engine), true);
});

test('needsSourceReconnect detects closed MediaSource, empty buffer, and video errors', () => {
  const healthy = {
    info: { tier: 'remux' },
    mode: 'hls-mse',
    _needsReconnectOnPlay: false,
    _sessionExpired: false,
    _mseLoader: { isClosed: () => false },
    video: { error: null, readyState: 4, currentTime: 12, buffered: { length: 1 } },
    _isBufferedMediaSec: () => true,
  };
  assert.equal(needsSourceReconnect(healthy), false);
  assert.equal(needsSourceReconnect({ ...healthy, _mseLoader: { isClosed: () => true } }), true);
  assert.equal(needsSourceReconnect({ ...healthy, video: { ...healthy.video, buffered: { length: 0 } } }), true);
  assert.equal(needsSourceReconnect({ ...healthy, video: { ...healthy.video, error: { code: 3 } } }), true);
});
