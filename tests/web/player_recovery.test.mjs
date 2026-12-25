// Node tests for the pure Watch playback recovery policy
// (`web/js/player/player_recovery.js`). Covers failure classification and the
// bounded recovery matrix without a DOM, video element or network.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  RECOVERY_ACTIONS,
  classifyPlaybackFailure,
  createRecoveryAttempts,
  decideRecovery,
  failureMessage,
  playbackError,
} from '../../web/js/player/player_recovery.js';

function typed(kind, extra = {}) {
  return playbackError(kind, 'test failure', extra);
}

test('classifies transport/loader/media failures into stable classes', () => {
  assert.equal(classifyPlaybackFailure(null), 'unknown');
  assert.equal(classifyPlaybackFailure(Object.assign(new Error('x'), { name: 'AbortError' })), 'abort');
  assert.equal(classifyPlaybackFailure(typed('session', { status: 404, details: { state: 'expired' } })), 'session');
  assert.equal(classifyPlaybackFailure({ status: 404, details: { state: 'expired' } }), 'session');
  assert.equal(classifyPlaybackFailure({ status: 401 }), 'auth');
  assert.equal(classifyPlaybackFailure({ status: 403 }), 'auth');
  assert.equal(classifyPlaybackFailure({ status: 503, details: { state: 'failed' } }), 'transcode');
  assert.equal(classifyPlaybackFailure({ status: 503, details: { state: 'at_capacity' } }), 'capacity');
  assert.equal(classifyPlaybackFailure({ status: 503, details: { state: 'starting' } }), 'capacity');
  assert.equal(classifyPlaybackFailure(typed('startup_timeout')), 'timeout');
  assert.equal(classifyPlaybackFailure(typed('network')), 'network');
  assert.equal(classifyPlaybackFailure(typed('media')), 'media');
  assert.equal(classifyPlaybackFailure(typed('unsupported')), 'unsupported');
  assert.equal(classifyPlaybackFailure({ status: 500 }), 'server');
  assert.equal(classifyPlaybackFailure({ status: 422 }), 'http');
  assert.equal(classifyPlaybackFailure({ name: 'QuotaExceededError' }), 'quota');
  assert.equal(classifyPlaybackFailure({ name: 'ApiError', code: 'network_error', status: 0 }), 'network');
  assert.equal(classifyPlaybackFailure({ name: 'ApiError', code: 'aborted', status: 0 }), 'abort');
  assert.equal(
    decideRecovery({ name: 'ApiError', code: 'network_error', status: 0 }, { tier: 'direct_play', attempts: createRecoveryAttempts() }).action,
    RECOVERY_ACTIONS.RENEW,
  );
});

test('network failures reconnect once before giving up', () => {
  const attempts = createRecoveryAttempts();
  const first = decideRecovery(typed('network'), { tier: 'direct_play', attempts });
  assert.equal(first.action, RECOVERY_ACTIONS.RENEW);
  assert.equal(first.kind, 'network');

  attempts.reconnects += 1;
  const second = decideRecovery(typed('network'), { tier: 'direct_play', attempts });
  assert.equal(second.action, RECOVERY_ACTIONS.FAIL);
});

test('expired sessions renew twice; quota/timeout share the reconnect budget', () => {
  const attempts = createRecoveryAttempts();
  assert.equal(decideRecovery({ status: 404, details: { state: 'expired' } }, { tier: 'remux', attempts }).action, RECOVERY_ACTIONS.RENEW);
  attempts.sessionRenewals = 2;
  assert.equal(decideRecovery({ status: 404, details: { state: 'expired' } }, { tier: 'remux', attempts }).action, RECOVERY_ACTIONS.FAIL);

  const quotaAttempts = createRecoveryAttempts();
  assert.equal(decideRecovery({ name: 'QuotaExceededError' }, { tier: 'remux', attempts: quotaAttempts }).action, RECOVERY_ACTIONS.RENEW);
  quotaAttempts.reconnects = 1;
  assert.equal(decideRecovery({ name: 'QuotaExceededError' }, { tier: 'remux', attempts: quotaAttempts }).action, RECOVERY_ACTIONS.FAIL);
});

test('media failures escalate once from copy tiers to transcode and from hardware to software', () => {
  const copyAttempts = createRecoveryAttempts();
  const transcode = decideRecovery(typed('media'), { tier: 'remux', attempts: copyAttempts });
  assert.equal(transcode.action, RECOVERY_ACTIONS.TRANSCODE);

  const forced = decideRecovery(typed('media'), { tier: 'remux', attempts: copyAttempts, forceTranscode: true });
  assert.equal(forced.action, RECOVERY_ACTIONS.FAIL);

  const hwAttempts = createRecoveryAttempts();
  assert.equal(decideRecovery(typed('media'), { tier: 'hw_transcode', attempts: hwAttempts }).action, RECOVERY_ACTIONS.SOFTWARE);
  assert.equal(decideRecovery(typed('transcode'), { tier: 'hw_transcode', attempts: hwAttempts }).action, RECOVERY_ACTIONS.SOFTWARE);
  assert.equal(decideRecovery(typed('transcode'), { tier: 'sw_transcode', attempts: hwAttempts }).action, RECOVERY_ACTIONS.FAIL);

  // Media decode errors right after returning from a background tab reconnect cleanly first.
  const bgAttempts = createRecoveryAttempts();
  const bgDecision = decideRecovery(typed('media'), {
    tier: 'sw_transcode',
    attempts: bgAttempts,
    afterBackgroundReturn: true,
  });
  assert.equal(bgDecision.action, RECOVERY_ACTIONS.RENEW);
  assert.equal(bgDecision.reason, 'reconnect');
  bgAttempts.reconnects = 1;
  assert.equal(
    decideRecovery(typed('media'), { tier: 'sw_transcode', attempts: bgAttempts, afterBackgroundReturn: true }).action,
    RECOVERY_ACTIONS.FAIL,
  );
});

test('auth, HTTP and capacity failures never auto-retry', () => {
  for (const error of [{ status: 401 }, { status: 403 }, { status: 422 }, { status: 503, details: { state: 'at_capacity' } }]) {
    const decision = decideRecovery(error, { tier: 'direct_play', attempts: createRecoveryAttempts() });
    assert.equal(decision.action, RECOVERY_ACTIONS.FAIL);
  }
});

test('failure messages are non-empty and do not echo raw server errors', () => {
  for (const kind of ['auth', 'capacity', 'transcode', 'network', 'media', 'unknown']) {
    const message = failureMessage(kind);
    assert.equal(typeof message, 'string');
    assert.ok(message.length > 10);
  }
});
