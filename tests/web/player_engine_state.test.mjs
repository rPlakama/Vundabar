import test from 'node:test';
import assert from 'node:assert/strict';

import { PlaybackEngine } from '../../web/js/player/playback_engine.js';

function abortError() {
  return Object.assign(new Error('aborted'), { name: 'AbortError' });
}

test('pausing during a pending play() settles the loading state to paused', async () => {
  const engine = {
    destroyed: false,
    state: 'loading',
    playIntent: false,
    _loading: false,
    _seeking: false,
    _seekDebounceTimer: 0,
    _recoveryTimer: 0,
    video: { play: () => Promise.reject(abortError()) },
    _setState(next) {
      this.state = next;
    },
  };
  await PlaybackEngine.prototype._tryPlay.call(engine);
  assert.equal(engine.state, 'paused');
});

test('a play rejection during scheduled recovery does not clear the resume intent', async () => {
  const engine = {
    destroyed: false,
    state: 'loading',
    playIntent: true,
    _loading: true,
    _seeking: false,
    _seekDebounceTimer: 0,
    _recoveryTimer: { pending: true },
    video: { play: () => Promise.reject(Object.assign(new Error('decode failed'), { name: 'NotSupportedError' })) },
    _setState(next) {
      this.state = next;
    },
  };
  await PlaybackEngine.prototype._tryPlay.call(engine);
  assert.equal(engine.playIntent, true);
  assert.equal(engine.state, 'loading');
});

test('autoplay rejection without recovery still lands paused and clears intent', async () => {
  const engine = {
    destroyed: false,
    state: 'loading',
    playIntent: true,
    _loading: false,
    _seeking: false,
    _seekDebounceTimer: 0,
    _recoveryTimer: 0,
    video: { play: () => Promise.reject(Object.assign(new Error('autoplay blocked'), { name: 'NotAllowedError' })) },
    _setState(next) {
      this.state = next;
    },
  };
  await PlaybackEngine.prototype._tryPlay.call(engine);
  assert.equal(engine.playIntent, false);
  assert.equal(engine.state, 'paused');
});

test('a seek during source loading renegotiates instead of sharing the in-flight startup', async () => {
  const engine = {
    destroyed: false,
    info: { tier: 'direct_play' },
    state: 'loading',
    completed: false,
    _positionTouched: false,
    _loading: true,
    mode: 'direct',
    selectedAudio: 1,
    playIntent: true,
    _lastPositionMs: 0,
    _pendingTargetMs: 0,
    _clearSeekDebounce() {},
    _nextSeekEpoch() {
      return 7;
    },
    _emit() {},
    _timePayload(positionMs) {
      return { positionMs };
    },
    _subtitleRequestValue() {
      return -1;
    },
    async _negotiate(options) {
      this.negotiated = options;
    },
    async _seekWithinCurrentSource() {
      this.usedCurrentSource = true;
    },
    getDurationMs() {
      return 100_000;
    },
  };
  await PlaybackEngine.prototype.seek.call(engine, 30_000);
  assert.equal(engine.usedCurrentSource, undefined);
  assert.equal(engine.negotiated.startPositionMs, 30_000);
  assert.equal(engine.negotiated.epoch, 7);
  assert.equal(engine.negotiated.reason, 'seek');
});
