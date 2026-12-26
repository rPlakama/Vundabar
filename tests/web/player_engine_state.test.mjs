// Node tests for the reworked Watch PlaybackEngine state machine
// (`playback_engine.js`, `player_media_clock.js`) on the single real timeline.
//
// Covers the Phase 4 invariants without a browser:
//   - pause/unpause is pure (no renegotiation, no currentTime/src mutation);
//   - seek only writes `video.currentTime` (never renegotiates) except while
//     the initial source is still loading; a timed-out seek keeps play intent
//     and buffering;
//   - ended flushes watched progress and never stops the session; replay seeks
//     to 0 on the same session;
//   - PlaybackInfo renegotiates only for recipe changes (audio / quality cap /
//     retry); `_teardownSource` destroys the hls adapter before clearing
//     `<video>`; `_fail` captures the exact position before teardown.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  bufferedAheadSec,
  bufferedContiguousEndSec,
  clamp,
  mediaBufferedEndMs,
  mediaDurationMs,
  mediaPositionMs,
} from '../../web/js/player/player_media_clock.js';
import * as clock from '../../web/js/player/player_media_clock.js';
import * as videoEvents from '../../web/js/player/player_video_events.js';
import { playbackError } from '../../web/js/player/player_recovery.js';
import {
  directInfo,
  fakeRanges,
  flush,
  playingEngine,
  spyNegotiate,
  wait,
} from './player_engine_support.mjs';

// --- Obsolete MSE machinery is gone -----------------------------------------

test('obsolete MSE gap-skipper helpers are removed', () => {
  assert.equal('findSmallBufferGapTargetSec' in clock, false);
  assert.equal('handleMediaWaiting' in videoEvents, false);
  assert.equal('maybeResumeFromRebuffer' in videoEvents, false);
  assert.equal('clearGapBridgeTimer' in videoEvents, false);
});

// --- Real-timeline buffered helpers -----------------------------------------

test('real-timeline buffered helpers report contiguous runway without baseMs rebasing', () => {
  const smallGap = fakeRanges([
    [0.083, 6.0],
    [6.18, 12.0],
  ]);
  assert.equal(bufferedContiguousEndSec(smallGap, 1.0), 6.0);
  assert.equal(bufferedContiguousEndSec(smallGap, 1.0, 0.5), 12.0);
  assert.equal(bufferedAheadSec(smallGap, 1.0), 5.0);

  const largeHole = fakeRanges([
    [0, 6.0],
    [9.5, 14.0],
  ]);
  assert.equal(bufferedContiguousEndSec(largeHole, 1.0, 0.5), 6.0);
  // Playhead inside an unbuffered hole reports 0 ahead (never ranges.end(last)).
  assert.equal(bufferedAheadSec(largeHole, 7.5), 0);
  const videoInGap = { currentTime: 7.5, duration: 20, buffered: largeHole };
  assert.equal(mediaBufferedEndMs(videoInGap, { durationMs: 20_000 }), 7500);

  // getDurationMs = max(info.duration_ms, video.duration * 1000).
  assert.equal(mediaDurationMs({ duration: 149.999 }, 150_000), 150_000);
  assert.equal(mediaDurationMs({ duration: 160 }, 150_000), 160_000);
  assert.equal(mediaDurationMs({ duration: Number.NaN }, 150_000), 150_000);

  assert.equal(mediaPositionMs({ currentTime: 12.5 }, { durationMs: 20_000 }), 12_500);
  assert.equal(mediaPositionMs({ currentTime: 25 }, { durationMs: 20_000 }), 20_000);
  assert.equal(mediaPositionMs({ currentTime: Number.NaN }, { durationMs: 20_000 }), 0);
  assert.equal(clamp(5, 0, 3), 3);
});

test('engine position/duration/buffer read the single real timeline', () => {
  const { engine, video } = playingEngine();
  video.buffered = fakeRanges([[40, 55]]);
  assert.equal(engine.getDurationMs(), 120_000);
  assert.equal(engine.getPositionMs(), 42_000);
  assert.equal(engine.getBufferedEndMs(), 55_000);
  assert.equal(engine.getBufferedAheadMs(), 13_000);
  // Live duration can outgrow the planner's duration_ms.
  video.duration = 125;
  assert.equal(engine.getDurationMs(), 125_000);
  // Pending seek target is the only position override.
  video.currentTime = 15;
  video.seeking = false;
  engine._pendingTargetMs = 90_000;
  assert.equal(engine.getPositionMs(), 90_000);
  engine._pendingTargetMs = null;
  assert.equal(engine.getPositionMs(), 15_000);
});

// --- Pause / unpause are pure ------------------------------------------------

test('pause is pure: no renegotiate, no currentTime change, no src change, no teardown', () => {
  const { engine, video, session } = playingEngine();
  const negotiated = spyNegotiate(engine);
  const srcBefore = video.src;
  const timeBefore = video.currentTime;
  const adapter = engine._hlsAdapter;
  const seekWritesBefore = video.seekWrites;

  engine.pause();

  assert.equal(negotiated.length, 0);
  assert.equal(video.currentTime, timeBefore);
  assert.equal(video.seekWrites, seekWritesBefore);
  assert.equal(video.src, srcBefore);
  assert.equal(adapter.destroyed, 0);
  assert.equal(session.stops, 0);
  assert.ok(video.pauseCalls >= 1);
  assert.equal(video.paused, true);
  assert.equal(engine.playIntent, false);
  assert.equal(engine.state, 'paused');
});

test('play after pause only calls video.play(): no renegotiate, no currentTime or src change', async () => {
  const { engine, video, session } = playingEngine();
  engine.state = 'paused';
  engine.playIntent = false;
  video.paused = true;
  const negotiated = spyNegotiate(engine);
  const srcBefore = video.src;
  const playCallsBefore = video.playCalls;
  const seekWritesBefore = video.seekWrites;

  await engine.play();

  assert.equal(negotiated.length, 0);
  assert.equal(video.playCalls, playCallsBefore + 1);
  assert.equal(video.currentTime, 42);
  assert.equal(video.seekWrites, seekWritesBefore);
  assert.equal(video.src, srcBefore);
  assert.equal(engine._hlsAdapter.destroyed, 0);
  assert.equal(session.stops, 0);
  assert.equal(engine.playIntent, true);
  assert.equal(engine.state, 'playing');
});

test('a paused hls.js source with an evicted buffer / low readyState does not reconnect on play()', async () => {
  const { engine, video } = playingEngine();
  engine.state = 'paused';
  engine.playIntent = false;
  video.paused = true;
  video.buffered = fakeRanges([]);
  video.readyState = 0;
  const negotiated = spyNegotiate(engine);

  await engine.play();

  assert.equal(negotiated.length, 0, 'empty buffered ranges / readyState<2 are not failures for hls.js');
  assert.equal(engine.playIntent, true);
  assert.equal(video.playCalls, 1);
  assert.equal(engine.state, 'buffering');
  video.readyState = 3;
  video.emit('playing');
  assert.equal(engine.state, 'playing');
});

test('play() renegotiates only for a broken source: video.error, closed adapter, or expired session', async () => {
  // 1) media element error
  {
    const { engine, video } = playingEngine();
    engine.state = 'paused';
    engine.playIntent = false;
    video.paused = true;
    video.error = { code: 2 };
    const negotiated = spyNegotiate(engine);
    await engine.play();
    assert.equal(negotiated.length, 1);
    assert.equal(negotiated[0].reason, 'reconnect');
    assert.equal(negotiated[0].startPositionMs, 42_000);
    assert.equal(negotiated[0].play, true);
  }
  // 2) hls adapter closed by a fatal error
  {
    const { engine, video } = playingEngine();
    engine.state = 'paused';
    engine.playIntent = false;
    video.paused = true;
    engine._hlsAdapter.isClosed = true;
    const negotiated = spyNegotiate(engine);
    await engine.play();
    assert.equal(negotiated.length, 1);
    assert.equal(negotiated[0].reason, 'reconnect');
    assert.equal(negotiated[0].startPositionMs, 42_000);
  }
  // 3) session heartbeat reported expiry while playing/paused
  {
    const { engine, video } = playingEngine();
    engine.state = 'paused';
    engine.playIntent = false;
    video.paused = true;
    engine._sessionExpired = true;
    engine._needsReconnectOnPlay = true;
    const negotiated = spyNegotiate(engine);
    await engine.play();
    assert.equal(negotiated.length, 1);
    assert.equal(negotiated[0].reason, 'session-expired');
    assert.equal(negotiated[0].startPositionMs, 42_000);
  }
});

test('play() when ended replays from 0 on the same source instead of renegotiating', async () => {
  const { engine, video } = playingEngine();
  engine.state = 'ended';
  engine.completed = true;
  engine.playIntent = false;
  video.paused = true;
  video.currentTime = 120;
  video.seeking = false;
  const negotiated = spyNegotiate(engine);
  const play = engine.play();
  await flush();
  assert.equal(negotiated.length, 0);
  assert.equal(video.currentTime, 0);
  assert.equal(engine.state, 'buffering');
  video.seeking = false;
  video.emit('seeked');
  await play;
  assert.equal(engine.state, 'playing');
  assert.equal(engine.completed, false);
  assert.equal(engine.playIntent, true);
});

// --- Unified seek path -------------------------------------------------------

test('seek on hls-js only sets video.currentTime: no renegotiate, enters buffering, settles on seeked', async () => {
  const { engine, video, session } = playingEngine();
  const negotiated = spyNegotiate(engine);
  const seekWritesBefore = video.seekWrites;

  const seek = engine.seek(30_000);
  assert.equal(video.currentTime, 30);
  assert.equal(video.seekWrites, seekWritesBefore + 1);
  assert.equal(engine.getPositionMs(), 30_000, 'pending target locks the reported position');
  assert.equal(engine.state, 'buffering');
  assert.equal(engine._seeking, true);
  assert.equal(negotiated.length, 0);
  assert.equal(session.requests.length, 0);

  video.seeking = false;
  video.emit('seeked');
  await seek;

  assert.equal(negotiated.length, 0, 'seeking never restarts the HLS session');
  assert.equal(session.requests.length, 0);
  assert.equal(engine._seeking, false);
  assert.equal(engine._pendingTargetMs, null);
  assert.equal(engine.getPositionMs(), 30_000);
  assert.equal(engine.state, 'playing');
  assert.equal(engine._hlsAdapter.destroyed, 0);
});

test('seek on direct play uses the same video.currentTime path without renegotiation', async () => {
  const { engine, video } = playingEngine({ mode: 'direct', info: directInfo() });
  const negotiated = spyNegotiate(engine);

  const seek = engine.seek(45_000);
  assert.equal(video.currentTime, 45);
  assert.equal(engine.state, 'buffering');
  assert.equal(engine.getPositionMs(), 45_000);
  assert.equal(negotiated.length, 0);

  video.seeking = false;
  video.emit('seeked');
  await seek;

  assert.equal(negotiated.length, 0);
  assert.equal(engine.state, 'playing');
  assert.equal(engine.getPositionMs(), 45_000);
});

test('paused seek keeps paused state, does not resume playback and does not renegotiate', async () => {
  const { engine, video } = playingEngine();
  engine.state = 'paused';
  engine.playIntent = false;
  video.paused = true;
  const negotiated = spyNegotiate(engine);
  const playCallsBefore = video.playCalls;

  const seek = engine.seek(60_000);
  assert.equal(video.currentTime, 60);
  assert.equal(engine.state, 'paused');
  assert.equal(engine.getPositionMs(), 60_000);

  video.seeking = false;
  video.emit('seeked');
  await seek;

  assert.equal(engine.state, 'paused');
  assert.equal(video.playCalls, playCallsBefore);
  assert.equal(engine.playIntent, false);
  assert.equal(negotiated.length, 0);
  assert.equal(engine.getPositionMs(), 60_000);
});

test('a seek that outlives the timeout keeps play intent and buffering; data arrival resumes', async () => {
  const { engine, video } = playingEngine();
  engine._seekTimeoutMs = 20;
  const negotiated = spyNegotiate(engine);

  const seek = engine.seek(90_000);
  assert.equal(engine.state, 'buffering');
  await seek;

  assert.equal(engine._seeking, false);
  assert.equal(engine.playIntent, true, 'timeout must not clear the play intent');
  assert.equal(engine.state, 'buffering');
  assert.equal(engine._pendingTargetMs, null, 'pending lock is released after the timeout');
  assert.equal(engine.error, null);
  assert.equal(negotiated.length, 0, 'timeout must not trigger a renegotiation');
  assert.equal(video.paused, false);

  // Later, hls.js delivers the target segment: `playing` resumes playback.
  video.seeking = false;
  video.readyState = 3;
  video.emit('playing');
  assert.equal(engine.state, 'playing');
  assert.equal(engine.getPositionMs(), 90_000);
});

test('a timed-out paused seek stays paused after the pending lock is released', async () => {
  const { engine, video } = playingEngine();
  engine._seekTimeoutMs = 15;
  engine.state = 'paused';
  engine.playIntent = false;
  video.paused = true;
  const negotiated = spyNegotiate(engine);

  await engine.seek(75_000);
  assert.equal(engine.state, 'paused');
  assert.equal(engine.playIntent, false);
  assert.equal(engine._pendingTargetMs, null);
  assert.equal(engine._seeking, false);
  assert.equal(engine.error, null);
  assert.equal(negotiated.length, 0);
  video.seeking = false;
  video.emit('seeked');
  assert.equal(engine.state, 'paused');
});

test('rapid seekRelative presses accumulate on the pending target and commit one seek', async () => {
  const { engine, video } = playingEngine();
  const negotiated = spyNegotiate(engine);

  engine.seekRelative(10_000, { debounceMs: 15 });
  const pending = engine.seekRelative(10_000, { debounceMs: 15 });
  assert.equal(engine.getPositionMs(), 62_000);
  assert.equal(video.currentTime, 42, 'debounce keeps the media element untouched until the burst settles');

  await wait(35);
  assert.equal(video.currentTime, 62);
  assert.equal(engine.state, 'buffering');
  assert.equal(negotiated.length, 0);
  video.seeking = false;
  video.emit('seeked');
  await pending;

  assert.equal(engine.getPositionMs(), 62_000);
  assert.equal(engine.state, 'playing');
  assert.equal(negotiated.length, 0);
});

test('seekRelative clamps to the real duration and seekBy commits immediately', async () => {
  const { engine, video } = playingEngine();
  const negotiated = spyNegotiate(engine);
  engine.seekRelative(500_000, { debounceMs: 0 });
  await flush();
  assert.equal(video.currentTime, 120, 'clamped to duration');
  assert.equal(engine.getPositionMs(), 120_000);
  video.seeking = false;
  video.emit('seeked');
  await flush();
  assert.equal(negotiated.length, 0);

  const back = engine.seekBy(-10_000);
  assert.equal(video.currentTime, 110);
  video.seeking = false;
  video.emit('seeked');
  await back;
  assert.equal(engine.getPositionMs(), 110_000);
  assert.equal(negotiated.length, 0);
});

test('a seek during initial source loading renegotiates at the requested position', async () => {
  const { engine, video } = playingEngine();
  engine.state = 'loading';
  engine._loading = true;
  engine.playIntent = true;
  engine._pendingTargetMs = 0;
  engine._lastPositionMs = 0;
  const negotiated = spyNegotiate(engine);
  const seekWritesBefore = video.seekWrites;

  await engine.seek(30_000);

  assert.equal(negotiated.length, 1);
  assert.equal(negotiated[0].startPositionMs, 30_000);
  assert.equal(negotiated[0].reason, 'seek');
  assert.equal(negotiated[0].play, true);
  assert.equal(negotiated[0].subtitleIndex, -1);
  assert.equal(negotiated[0].epoch, 1);
  assert.equal(video.seekWrites, seekWritesBefore, 'the in-flight startup is replaced, not seeked');
  assert.equal(engine._pendingTargetMs, 30_000);
});

// --- Ended / replay ----------------------------------------------------------

test('ended flushes watched progress and never stops the session; replay seeks to 0 on the same session', async () => {
  const { engine, video, events, session } = playingEngine();
  const negotiated = spyNegotiate(engine);
  video.paused = true;
  video.currentTime = 120;
  video.seeking = false;

  video.emit('ended');

  assert.equal(engine.state, 'ended');
  assert.equal(engine.completed, true);
  assert.equal(engine.playIntent, false);
  assert.equal(session.stops, 0, 'ended must not stop the HLS session');
  assert.equal(engine._hlsAdapter.destroyed, 0);
  assert.equal(negotiated.length, 0);
  assert.equal(events.filter(([type]) => type === 'ended').length, 1);
  const flushCall = engine._progress.calls.find(([name]) => name === 'flush');
  assert.ok(flushCall, 'watched progress is flushed');
  assert.equal(flushCall[1].watched, true);
  assert.equal(flushCall[1].beacon, true);
  assert.equal(flushCall[1].force, true);

  // Replay: seek(0) on the same source; no PlaybackInfo, no stop().
  const replay = engine.replay();
  assert.equal(video.currentTime, 0);
  assert.equal(engine.state, 'buffering');
  assert.equal(engine.completed, false);
  assert.equal(engine.playIntent, true);
  assert.equal(session.stops, 0);
  assert.equal(negotiated.length, 0);

  video.seeking = false;
  video.emit('seeked');
  await replay;

  assert.equal(engine.state, 'playing');
  assert.equal(engine.playIntent, true);
  assert.equal(session.stops, 0);
  assert.equal(negotiated.length, 0);
  assert.equal(engine.getPositionMs(), 0);
});

test('ended during a seek-to-end cancels the seek waiter and settles to ended', async () => {
  const { engine, video, events } = playingEngine();
  engine._seekTimeoutMs = 5000;
  const sought = engine.seek(120_000);
  assert.equal(engine.state, 'buffering');
  assert.equal(video.currentTime, 120);
  video.paused = true;
  video.readyState = 2;
  video.seeking = false;
  video.emit('ended');
  await sought; // resolves immediately, not after the seek timeout
  assert.equal(engine.state, 'ended');
  assert.equal(engine._pendingTargetMs, null);
  assert.equal(engine._seeking, false);
  assert.equal(events.filter(([type]) => type === 'ended').length, 1);
});

// --- Recipe changes: only these renegotiate ---------------------------------

test('setQualityCap and selectAudio renegotiate at the current position; same audio is a no-op', async () => {
  const { engine } = playingEngine();
  const negotiated = spyNegotiate(engine);

  engine.setQualityCap(720);
  assert.equal(negotiated.length, 1);
  assert.equal(negotiated[0].reason, 'quality');
  assert.equal(negotiated[0].startPositionMs, 42_000);
  assert.equal(negotiated[0].subtitleIndex, -1);
  assert.equal(engine._qualityCap, 720);

  engine.setQualityCap(720);
  assert.equal(negotiated.length, 1, 'unchanged cap is a no-op');

  const sameAudio = await engine.selectAudio(1);
  assert.equal(sameAudio, true);
  assert.equal(negotiated.length, 1, 'same audio index is a no-op');

  const changed = await engine.selectAudio(5);
  assert.equal(changed, true);
  assert.equal(negotiated.length, 2);
  assert.equal(negotiated[1].reason, 'audio');
  assert.equal(negotiated[1].audioIndex, 5);
  assert.equal(negotiated[1].startPositionMs, 42_000);

  // A cap change while a negotiation is already in flight supersedes it so the
  // new cap is part of the recipe (position stays the pending target).
  engine._loading = true;
  engine.state = 'loading';
  engine._pendingTargetMs = 12_000;
  engine.setQualityCap(480);
  assert.equal(negotiated.length, 3);
  assert.equal(negotiated[2].reason, 'quality');
  assert.equal(negotiated[2].startPositionMs, 12_000);
  assert.equal(negotiated[2].subtitleIndex, -1);
});

test('retry resumes at the exact last position and resets recovery attempts', async () => {
  const { engine } = playingEngine();
  engine.state = 'error';
  engine.error = { message: 'failed' };
  engine.completed = false;
  engine._lastPositionMs = 45_000;
  engine._recoveryAttempts.reconnects = 1;
  engine._recoveryAttempts.sessionRenewals = 2;
  const negotiated = spyNegotiate(engine);

  await engine.retry();

  assert.equal(engine.error, null);
  assert.equal(negotiated.length, 1);
  assert.equal(negotiated[0].startPositionMs, 45_000);
  assert.equal(negotiated[0].play, true);
  assert.equal(negotiated[0].reason, 'retry');
  assert.equal(engine._recoveryAttempts.reconnects, 0);
  assert.equal(engine._recoveryAttempts.sessionRenewals, 0);
});

// --- Teardown / destroy ------------------------------------------------------

test('_teardownSource destroys the hls adapter before clearing the media element and clears tracks', () => {
  const { engine, video } = playingEngine();
  const order = [];
  const adapter = {
    isClosed: false,
    destroy() {
      order.push('adapter-destroy');
      this.destroyed = (this.destroyed || 0) + 1;
      this.isClosed = true;
    },
  };
  engine._hlsAdapter = adapter;
  const tracks = engine._tracks;
  const originalClear = tracks.clear.bind(tracks);
  tracks.clear = () => {
    order.push('tracks-clear');
    originalClear();
  };
  const originalRemove = video.removeAttribute.bind(video);
  video.removeAttribute = (name) => {
    order.push('video-remove-src');
    originalRemove(name);
  };
  const originalLoad = video.load.bind(video);
  video.load = () => {
    order.push('video-load');
    originalLoad();
  };
  engine._pendingTargetMs = 12_000;
  engine._needsReconnectOnPlay = true;
  engine._sessionExpired = true;

  engine._teardownSource();

  assert.equal(engine._hlsAdapter, null);
  assert.equal(adapter.destroyed, 1);
  assert.equal(order[0], 'adapter-destroy', 'hls.destroy runs before video src cleanup');
  assert.ok(order.includes('tracks-clear'));
  assert.ok(video.pauseCalls >= 1);
  assert.equal(video.src, '');
  assert.equal(engine._pendingTargetMs, null);
  assert.equal(engine._needsReconnectOnPlay, false);
  assert.equal(engine._sessionExpired, false);
});

test('prepareExit stops the session with keepalive; destroy tears everything down once', () => {
  const { engine, events, session } = playingEngine();
  const seekCallsBefore = videoEvents.bindVideoEvents ? 0 : 0;
  const unbind = engine._unbindVideo;
  let unbound = 0;
  engine._unbindVideo = () => {
    unbound += 1;
    unbind();
  };

  engine.prepareExit();
  assert.equal(engine.exited, true);
  assert.equal(session.prepared, 1);
  assert.ok(engine._progress.calls.some(([name]) => name === 'prepareExit'));

  engine.destroy();
  assert.equal(engine.destroyed, true);
  assert.equal(session.destroyed, 1);
  assert.ok(engine._progress.calls.some(([name]) => name === 'destroy'));
  assert.equal(unbound, 1);
  assert.equal(events.filter(([type]) => type === 'destroyed').length, 1);
  assert.equal(engine._hlsAdapter, null);

  engine.destroy();
  assert.equal(unbound, 1, 'destroy is idempotent');
  assert.equal(seekCallsBefore, 0);
});

// --- Failure capture / deferred recovery ------------------------------------

test('_fail captures the live position before teardown so recovery resumes at the exact spot', async () => {
  const { engine, video } = playingEngine();
  video.currentTime = 61.234;
  video.seeking = false;
  engine._pendingTargetMs = null;
  engine._lastPositionMs = 60_000; // stale timeupdate value
  const negotiated = spyNegotiate(engine);

  engine._fail(playbackError('session', 'expired', { status: 404, details: { state: 'expired' } }));

  assert.equal(engine._lastPositionMs, 61_234);
  assert.equal(engine.state, 'loading');
  assert.equal(engine._recoveryAttempts.sessionRenewals, 1);
  await wait(15);
  assert.equal(negotiated.length, 1);
  assert.equal(negotiated[0].startPositionMs, 61_234);
  assert.equal(negotiated[0].reason, 'session-expired');
  assert.equal(negotiated[0].play, true);
});

test('a paused expired session defers renewal until play(), resuming from the exact media position', async () => {
  const { engine, video, session } = playingEngine();
  engine.state = 'paused';
  engine.playIntent = false;
  video.paused = true;
  video.currentTime = 55.5;
  video.seeking = false;
  engine._pendingTargetMs = null;
  engine._lastPositionMs = 55_000;
  engine._hlsAdapter.isClosed = true;
  const negotiated = spyNegotiate(engine);

  engine._fail(playbackError('session', 'expired', { status: 404, details: { state: 'expired' } }));

  assert.equal(engine.state, 'paused');
  assert.equal(engine.error, null);
  assert.equal(engine._needsReconnectOnPlay, true);
  assert.equal(engine._sessionExpired, true);
  assert.equal(engine._lastPositionMs, 55_500);
  assert.equal(negotiated.length, 0, 'no renegotiation while paused');
  assert.equal(session.stops, 0, 'paused session teardown is deferred until play()');

  await engine.play();
  assert.equal(negotiated.length, 1);
  assert.equal(negotiated[0].reason, 'session-expired');
  assert.equal(negotiated[0].startPositionMs, 55_500);
  assert.equal(negotiated[0].play, true);
});
