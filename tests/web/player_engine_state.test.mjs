import test from 'node:test';
import assert from 'node:assert/strict';

import { PlaybackEngine } from '../../web/js/player/playback_engine.js';
import {
  bindVideoEvents,
  clearGapBridgeTimer,
  handleMediaWaiting,
  maybeResumeFromRebuffer,
} from '../../web/js/player/player_video_events.js';
import {
  bufferedAheadSec,
  bufferedContiguousEndSec,
  findSmallBufferGapTargetSec,
  isBufferedMediaSec,
  mediaBufferedEndMs,
} from '../../web/js/player/player_media_clock.js';

function fakeRanges(pairs) {
  return {
    length: pairs.length,
    start: (i) => pairs[i][0],
    end: (i) => pairs[i][1],
  };
}

function fakeVideo(overrides = {}) {
  const listeners = new Map();
  return {
    paused: false,
    seeking: false,
    readyState: 2,
    currentTime: 0,
    buffered: fakeRanges([]),
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, new Set());
      listeners.get(type).add(fn);
    },
    removeEventListener(type, fn) {
      if (listeners.has(type)) listeners.get(type).delete(fn);
    },
    emit(type) {
      for (const fn of listeners.get(type) || []) fn({ type });
    },
    ...overrides,
  };
}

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

test('playing and timeupdate events clear loading/buffering once _loading is false', () => {
  const video = fakeVideo({ paused: false, readyState: 2, currentTime: 0.5 });
  const events = [];
  const engine = {
    destroyed: false,
    state: 'loading',
    playIntent: true,
    _loading: false,
    _seeking: false,
    _seekDebounceTimer: 0,
    _rebuffering: false,
    _internalPause: false,
    _lastObservedMediaSec: 0.1,
    _progress: { notePlaying() {}, schedule() {} },
    _isSeekingOrLoading() {
      return PlaybackEngine.prototype._isSeekingOrLoading.call(this);
    },
    _setState(next) {
      this.state = next;
    },
    _emit(type, payload) {
      events.push([type, payload]);
    },
    _timePayload() {
      return { positionMs: Math.round(video.currentTime * 1000) };
    },
  };
  const unbind = bindVideoEvents(engine, video);
  assert.equal(engine._isSeekingOrLoading(), false);
  video.emit('timeupdate');
  assert.equal(engine.state, 'playing');
  assert.deepEqual(events[0], ['time', { positionMs: 500 }]);

  // Also recovers if stuck in buffering while frames advance.
  engine.state = 'buffering';
  video.currentTime = 1.2;
  video.emit('timeupdate');
  assert.equal(engine.state, 'playing');
  unbind();
});

test('MSE rebuffer pauses playback until 3s runway is refilled and ignores healthy stalls', () => {
  let pauseCalls = 0;
  let tryPlayCalls = 0;
  let aheadMs = 5000;
  let ended = false;
  const video = fakeVideo({ paused: false, readyState: 2, currentTime: 10, buffered: fakeRanges([[0, 15]]) });
  const engine = {
    destroyed: false,
    mode: 'hls-mse',
    state: 'playing',
    playIntent: true,
    video,
    _rebuffering: false,
    _mseLoader: { isEnded: () => ended },
    _isSeekingOrLoading: () => false,
    getBufferedAheadMs: () => aheadMs,
    _pauseInternal() {
      pauseCalls += 1;
      video.paused = true;
    },
    _setState(next) {
      this.state = next;
    },
    _tryPlay() {
      tryPlayCalls += 1;
      video.paused = false;
      this.state = 'playing';
    },
  };

  // Stalled with 5s buffered ahead must not trigger buffering spinner.
  handleMediaWaiting(engine, true);
  assert.equal(engine.state, 'playing');
  assert.equal(pauseCalls, 0);

  // Starved waiting (<1s ahead) pauses internally and holds buffering.
  aheadMs = 200;
  video.buffered = fakeRanges([[0, 10.2]]);
  handleMediaWaiting(engine, false);
  assert.equal(engine._rebuffering, true);
  assert.equal(engine.state, 'buffering');
  assert.equal(pauseCalls, 1);

  // Still below 3s runway: stays paused & buffering.
  aheadMs = 2000;
  maybeResumeFromRebuffer(engine);
  assert.equal(engine._rebuffering, true);
  assert.equal(tryPlayCalls, 0);

  // Runway >= 3s: resumes cleanly.
  aheadMs = 3500;
  maybeResumeFromRebuffer(engine);
  assert.equal(engine._rebuffering, false);
  assert.equal(tryPlayCalls, 1);
  assert.equal(engine.state, 'playing');

  // Short tail ending at ENDLIST also resumes even when <3s remains.
  aheadMs = 400;
  ended = false;
  handleMediaWaiting(engine, false);
  assert.equal(engine._rebuffering, true);
  ended = true;
  maybeResumeFromRebuffer(engine);
  assert.equal(engine._rebuffering, false);
  assert.equal(tryPlayCalls, 2);
});

test('MSE gap helpers bridge tiny inter-segment gaps but never jump early or over large holes', () => {
  const smallGap = fakeRanges([
    [0.083, 6.0],
    [6.18, 12.0],
  ]);
  assert.equal(bufferedContiguousEndSec(smallGap, 1.0, 0.5), 12.0);
  // Tight default tolerance exposes real inter-segment gaps instead of masking them.
  assert.equal(bufferedAheadSec(smallGap, 1.0), 5.0);
  // Must NOT jump 100ms before the current range ends (prevents premature skips).
  assert.equal(findSmallBufferGapTargetSec(smallGap, 5.9), null);
  // Within 40ms of the end edge, a small <=0.5s gap is eligible.
  const target = findSmallBufferGapTargetSec(smallGap, 5.98);
  assert.ok(target !== null && target >= 6.18 && target <= 6.2);

  // Large hole (>0.5s) must never be jumped over.
  const largeHole = fakeRanges([
    [0, 6.0],
    [9.5, 14.0],
  ]);
  assert.equal(bufferedContiguousEndSec(largeHole, 1.0, 0.5), 6.0);
  assert.equal(findSmallBufferGapTargetSec(largeHole, 5.98), null);

  // Playhead inside an unbuffered hole must report 0 ahead (never ranges.end(last)).
  assert.equal(bufferedAheadSec(largeHole, 7.5), 0);
  const videoInGap = { currentTime: 7.5, duration: 20, buffered: largeHole };
  assert.equal(
    mediaBufferedEndMs(videoInGap, { mode: 'hls-mse', baseMs: 0, mediaStartSec: 0, durationMs: 20_000 }),
    7500,
  );
  // Lower bound of isBufferedMediaSec must not accept timestamps before range start.
  assert.equal(isBufferedMediaSec({ buffered: smallGap }, 0.05), false);
  assert.equal(isBufferedMediaSec({ buffered: smallGap }, 0.1), true);
});

test('transient waiting near a small gap does not jump immediately when playhead advances', () => {
  const video = fakeVideo({
    currentTime: 5.98,
    readyState: 2,
    buffered: fakeRanges([
      [0, 6.0],
      [6.18, 12.0],
    ]),
  });
  const engine = {
    destroyed: false,
    mode: 'hls-mse',
    state: 'playing',
    playIntent: true,
    video,
    _rebuffering: false,
    _seeking: false,
    _seekEpoch: 1,
    _gapBridgeTimer: 0,
    _lastGapBridgeAt: 0,
    _lastGapBridgeTargetSec: -1,
    _mseLoader: { isEnded: () => false },
    _isSeekingOrLoading: () => false,
    getBufferedAheadMs: () => 20,
    _pauseInternal() { video.paused = true; },
    _setState(next) { this.state = next; },
  };
  handleMediaWaiting(engine, false);
  // Must NOT synchronously jump currentTime on a single waiting event.
  assert.equal(video.currentTime, 5.98);
  assert.ok(engine._gapBridgeTimer !== 0, 'gap bridge should be deferred for stall confirmation');
  clearGapBridgeTimer(engine);
  assert.equal(engine._gapBridgeTimer, 0);
});
