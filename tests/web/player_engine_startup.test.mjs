// Node tests for PlaybackEngine startup, the `<video>` event bridge and
// `attemptPlay` semantics (`player_negotiation.js`, `player_video_events.js`,
// `player_media_waiters.js`).
//
// Uses the shared DOM-free fake video + injected fake hls.js module from
// `player_engine_support.mjs`; `/vendor/hls.mjs` is never imported in Node.

import test from 'node:test';
import assert from 'node:assert/strict';

import { PlaybackEngine } from '../../web/js/player/playback_engine.js';
import {
  bindVideoEvents,
  clearVideoErrorTimer,
  handleEnded,
  scheduleVideoErrorFallback,
} from '../../web/js/player/player_video_events.js';
import { attemptPlay, SEEKED_TIMEOUT_MS } from '../../web/js/player/player_media_waiters.js';
import { applySourceInfo, chooseHlsMode, negotiateSource } from '../../web/js/player/player_negotiation.js';
import {
  createHlsModule,
  createVideo,
  directInfo,
  fakeProgress,
  fakeSession,
  fakeTracks,
  flush,
  hlsInfo,
  playingEngine,
  spyNegotiate,
  wait,
} from './player_engine_support.mjs';

// --- Event bridge behaviour --------------------------------------------------

test('timeupdate clears buffering once frames advance, and emits real-timeline time', () => {
  const { engine, video, events } = playingEngine();
  engine.state = 'buffering';
  video.currentTime = 0.5;
  video.seeking = false;
  video.paused = false;
  video.readyState = 3;
  video.emit('timeupdate');
  assert.equal(engine.state, 'playing');
  const timeEvent = events.filter(([type]) => type === 'time').at(-1);
  assert.equal(timeEvent[1].positionMs, 500);
  assert.equal(timeEvent[1].durationMs, 120_000);
});

test('waiting/stalled enter buffering without pausing playback; playing resumes', () => {
  const { engine, video } = playingEngine();
  video.readyState = 2;
  video.paused = false;
  const pauseCallsBefore = video.pauseCalls;

  video.emit('waiting');
  assert.equal(engine.state, 'buffering');
  assert.equal(video.pauseCalls, pauseCallsBefore, 'no rebuffer-pause hack');
  assert.equal(video.paused, false);
  video.emit('stalled');
  assert.equal(engine.state, 'buffering');

  video.readyState = 3;
  video.emit('playing');
  assert.equal(engine.state, 'playing');
});

test('seeked without an active seek still clears the pending lock for hls.js startPosition', () => {
  const { engine, video } = playingEngine();
  engine._loading = false;
  engine._seeking = false;
  engine._pendingTargetMs = 30_000;
  video.currentTime = 30;
  video.seeking = false;
  video.emit('seeked');
  assert.equal(engine._pendingTargetMs, null);
  assert.equal(engine.getPositionMs(), 30_000);
});

test('a dead hls-js media error waits for adapter recovery before failing through recovery', async () => {
  const { engine, video, events } = playingEngine();
  engine._videoErrorFallbackMs = 15;
  const negotiated = spyNegotiate(engine);
  video.error = { code: 3 };

  video.emit('error');
  assert.equal(engine._videoErrorTimer !== 0, true, 'fallback timer is scheduled instead of failing immediately');
  assert.equal(engine.state, 'playing');
  assert.equal(engine.error, null);
  assert.equal(negotiated.length, 0);

  // hls.js recovers: video.error clears before the fallback fires.
  video.error = null;
  await wait(30);
  assert.equal(engine.error, null);
  assert.equal(engine.state, 'playing');
  assert.equal(negotiated.length, 0);
  assert.equal(events.filter(([type]) => type === 'error').length, 0);
});

test('a hls-js media error that never clears escalates through the recovery policy', async () => {
  const { engine, video, events } = playingEngine();
  engine._videoErrorFallbackMs = 15;
  const negotiated = spyNegotiate(engine);
  video.error = { code: 3 };

  video.emit('error');
  await wait(40);

  assert.equal(engine._forceTranscode, true);
  assert.equal(engine.state, 'loading');
  assert.equal(engine._recoveryAttempts.transcodeFallbacks, 1);
  await wait(15);
  assert.equal(negotiated.length, 1);
  assert.equal(negotiated[0].reason, 'transcode-fallback');
  assert.equal(negotiated[0].startPositionMs, 42_000);
  assert.equal(events.filter(([type]) => type === 'error').length, 0, 'no terminal error for the first escalation');
});

test('a direct-play media error fails immediately through recovery', () => {
  const { engine, video } = playingEngine({ mode: 'direct', info: directInfo() });
  const negotiated = spyNegotiate(engine);
  video.error = { code: 2 };
  const states = [];
  engine.onEvent = (type, payload) => {
    if (type === 'state') states.push(payload.state);
  };

  video.emit('error');

  assert.equal(engine.state, 'loading');
  assert.equal(engine._forceTranscode, false);
  assert.equal(engine._recoveryAttempts.reconnects, 1);
  assert.equal(negotiated.length, 0, 'reconnect is scheduled on a timer');
  assert.ok(engine._recoveryTimer !== 0);
  assert.ok(states.includes('loading'));
  engine._clearRecoveryTimer();
});

test('leaving the hls-js adapter closed/recovering does not make `pause` reconnect', () => {
  const { engine, video } = playingEngine();
  const negotiated = spyNegotiate(engine);
  engine._hlsAdapter.isRecovering = true;
  video.paused = false;
  engine.state = 'playing';
  engine.playIntent = true;
  // A `pause` event during recoverMediaError must not clear play intent.
  video.emit('pause');
  assert.equal(engine.playIntent, true);
  assert.equal(engine.state, 'playing');
  assert.equal(negotiated.length, 0);
});

// --- attemptPlay rejection semantics ----------------------------------------

test('attemptPlay: pausing during a pending play() settles loading to paused', async () => {
  const { engine } = playingEngine();
  engine.state = 'loading';
  engine._loading = false;
  engine.playIntent = false;
  const playCallsBefore = engine.video.playCalls;

  await attemptPlay(engine);

  assert.equal(engine.video.playCalls, playCallsBefore);
  assert.equal(engine.state, 'paused');
});

test('attemptPlay: an AbortError from a pending play() after pause settles to paused', async () => {
  const { engine } = playingEngine();
  engine.state = 'loading';
  engine._loading = false;
  engine.playIntent = true;
  engine.video.play = () => {
    engine.playIntent = false;
    return Promise.reject(Object.assign(new Error('aborted'), { name: 'AbortError' }));
  };

  await attemptPlay(engine);

  assert.equal(engine.state, 'paused');
  assert.equal(engine.playIntent, false);
});

test('attemptPlay: a play rejection during scheduled recovery does not clear resume intent', async () => {
  const { engine } = playingEngine();
  engine.state = 'loading';
  engine._loading = true;
  engine.playIntent = true;
  engine._recoveryTimer = setTimeout(() => {}, 1000);
  engine.video.play = () => Promise.reject(Object.assign(new Error('decode failed'), { name: 'NotSupportedError' }));

  await attemptPlay(engine);

  assert.equal(engine.playIntent, true);
  assert.equal(engine.state, 'loading');
  engine._clearRecoveryTimer();
});

test('attemptPlay: a NotSupportedError leaves play intent to the media-error recovery path', async () => {
  const { engine } = playingEngine();
  engine.state = 'buffering';
  engine._loading = false;
  engine.playIntent = true;
  engine.video.play = () => Promise.reject(Object.assign(new Error('no supported source'), { name: 'NotSupportedError' }));

  await attemptPlay(engine);

  assert.equal(engine.playIntent, true, 'decode failures keep the resume intent for transcode escalation');
  assert.equal(engine.state, 'buffering');
});

test('attemptPlay: autoplay rejection lands paused and clears play intent', async () => {
  const { engine } = playingEngine();
  engine.state = 'buffering';
  engine._loading = false;
  engine.playIntent = true;
  engine.video.play = () => Promise.reject(Object.assign(new Error('autoplay blocked'), { name: 'NotAllowedError' }));

  await attemptPlay(engine);

  assert.equal(engine.playIntent, false);
  assert.equal(engine.state, 'paused');
});

// --- End-to-end startup through injected hls.js / direct sources ------------

test('chooseHlsMode prefers hls.js whenever MSE is available, even when native HLS is advertised', () => {
  // Chromium can report canPlayType('application/vnd.apple.mpegurl') === 'maybe'
  // while MSE/hls.js is the supported path; MSE wins.
  assert.equal(chooseHlsMode({ canUseMse: true, canNativeHls: true }), 'hls-js');
  assert.equal(chooseHlsMode({ canUseMse: true, canNativeHls: false }), 'hls-js');
  // Native HLS is only the no-MSE fallback (e.g. iOS Safari).
  assert.equal(chooseHlsMode({ canUseMse: false, canNativeHls: true }), 'hls-native');
  // Neither: still hls-js so the adapter raises a clean `unsupported` error.
  assert.equal(chooseHlsMode({ canUseMse: false, canNativeHls: false }), 'hls-js');
  assert.equal(chooseHlsMode(null), 'hls-js');
  assert.equal(chooseHlsMode(), 'hls-js');
});

test('init uses hls-js on Chromium-like capabilities (canUseMse + native HLS "maybe")', async () => {
  const hlsModule = createHlsModule();
  const video = createVideo({ paused: true, readyState: 0 });
  const engine = new PlaybackEngine({ itemId: 7, video });
  // Chromium 154: canPlayType('application/vnd.apple.mpegurl') === 'maybe'
  // AND MSE is available — hls.js must own playback.
  engine.capabilities = { ...engine.capabilities, canUseMse: true, canNativeHls: true };
  const session = fakeSession(hlsInfo());
  engine._session = session;
  engine._tracks = fakeTracks();
  engine._progress = fakeProgress();
  engine._hlsModule = hlsModule;

  const init = engine.init({ startPositionMs: 60_000, play: true });
  await flush();

  assert.equal(engine.mode, 'hls-js', 'MSE-capable browsers use hls.js, not native HLS');
  assert.equal(hlsModule.instances.length, 1, '/vendor/hls.mjs path is used');
  assert.equal(hlsModule.instances[0].loadedUrl, '/api/v1/watch/stream/hls/sess-1/stream.m3u8');
  assert.equal(hlsModule.instances[0].config.startPosition, 60);
  assert.equal(video.src, '', 'the native master_url is never assigned in hls-js mode');

  video.currentTime = 60;
  video.readyState = 3;
  video.seeking = false;
  video.emit('seeked');
  video.emit('canplay');
  await init;

  assert.equal(engine.state, 'playing');
  assert.equal(engine.getPositionMs(), 60_000);
  assert.equal(engine.getStats().mode, 'hls-js');
});

test('init falls back to native HLS only when MSE is unavailable', async () => {
  const hlsModule = createHlsModule();
  const video = createVideo({ paused: true, readyState: 0 });
  const engine = new PlaybackEngine({ itemId: 7, video });
  engine.capabilities = { ...engine.capabilities, canUseMse: false, canNativeHls: true };
  const session = fakeSession(hlsInfo());
  engine._session = session;
  engine._tracks = fakeTracks();
  engine._progress = fakeProgress();
  engine._hlsModule = hlsModule;

  const init = engine.init({ startPositionMs: 30_000, play: true });
  await flush();

  assert.equal(engine.mode, 'hls-native');
  assert.equal(video.src, '/api/v1/watch/stream/hls/sess-1/master.m3u8', 'native HLS uses master_url');
  assert.equal(hlsModule.instances.length, 0, 'hls.js is not loaded for native HLS');

  video.emit('loadedmetadata');
  await flush();
  assert.equal(video.currentTime, 30, 'native HLS seeks to the resume position after loadedmetadata');
  video.readyState = 3;
  video.seeking = false;
  video.emit('seeked');
  video.emit('canplay');
  await init;

  assert.equal(engine.state, 'playing');
  assert.equal(engine.getPositionMs(), 30_000);
  assert.equal(engine.getStats().mode, 'hls-native');
});

test('init starts hls.js at the resume position and plays through the event bridge', async () => {
  const hlsModule = createHlsModule();
  const video = createVideo({ paused: true, readyState: 0 });
  const events = [];
  const engine = new PlaybackEngine({ itemId: 7, video, onEvent: (type, payload) => events.push([type, payload]) });
  const session = fakeSession(hlsInfo());
  engine._session = session;
  engine._tracks = fakeTracks();
  engine._progress = fakeProgress();
  engine._hlsModule = hlsModule;

  const init = engine.init({ startPositionMs: 30_000, play: true });
  await flush();

  assert.equal(session.requests.length, 1);
  assert.equal(session.requests[0].start_position_ms, 30_000);
  assert.equal(session.requests[0].audio_stream_index, undefined, 'init lets the server pick audio/subtitles');
  assert.equal(session.requests[0].subtitle_stream_index, undefined);
  assert.equal(engine.mode, 'hls-js');
  assert.equal(engine.state, 'loading');

  const hls = hlsModule.instances[0];
  assert.ok(hls, 'hls.js instance created through the injected module');
  assert.equal(hls.config.enableWorker, false);
  assert.equal(hls.config.startPosition, 30);
  assert.equal(hls.loadedUrl, '/api/v1/watch/stream/hls/sess-1/stream.m3u8');
  assert.equal(hls.attached, video);

  // Simulate hls.js: the first fragment arrived, it seeks the video to the
  // resume target, then `canplay` fires.
  video.currentTime = 30;
  video.readyState = 3;
  video.seeking = false;
  video.emit('seeked');
  video.emit('canplay');
  await init;

  assert.equal(engine.state, 'playing');
  assert.equal(engine.playIntent, true);
  assert.equal(video.paused, false);
  assert.equal(engine._pendingTargetMs, null);
  assert.equal(engine.getPositionMs(), 30_000);
  assert.equal(engine.getStats().mode, 'hls-js');
  const meta = events.find(([type]) => type === 'meta');
  assert.equal(meta[1].mode, 'hls-js');
  assert.ok(events.some(([type]) => type === 'loading'));
  assert.ok(events.some(([type]) => type === 'tracks'));
});

test('init starts direct play from direct_url, seeks after loadedmetadata and plays', async () => {
  const video = createVideo({ paused: true, readyState: 0 });
  const events = [];
  const engine = new PlaybackEngine({ itemId: 7, video, onEvent: (type, payload) => events.push([type, payload]) });
  const session = fakeSession(directInfo());
  engine._session = session;
  engine._tracks = fakeTracks();
  engine._progress = fakeProgress();

  const init = engine.init({ startPositionMs: 30_000, play: true });
  await flush();

  assert.equal(session.requests.length, 1);
  assert.equal(session.requests[0].start_position_ms, 30_000);
  assert.equal(video.src, '/api/v1/watch/stream/direct/70');
  assert.equal(engine.mode, 'direct');
  assert.equal(engine.state, 'loading');

  video.emit('loadedmetadata');
  await flush();
  assert.equal(video.currentTime, 30, 'direct seek uses video.currentTime after loadedmetadata');
  assert.equal(video.seeking, true);
  video.readyState = 4;
  video.duration = 120;
  video.seeking = false;
  video.emit('seeked');
  await init;

  assert.equal(engine.state, 'playing');
  assert.equal(video.paused, false);
  assert.equal(engine.getPositionMs(), 30_000);
  assert.equal(events.find(([type]) => type === 'meta')[1].mode, 'direct');
});

test('init with an hls.js fatal 404 renegotiates once at the exact starting position', async () => {
  const hlsModule = createHlsModule();
  const video = createVideo({ paused: true, readyState: 0 });
  const engine = new PlaybackEngine({ itemId: 7, video });
  const info = hlsInfo();
  const session = fakeSession(info);
  engine._session = session;
  engine._tracks = fakeTracks();
  engine._progress = fakeProgress();
  engine._hlsModule = hlsModule;

  const init = engine.init({ startPositionMs: 30_000, play: true });
  await flush();
  // First segment request 404s -> hls.js reports a fatal fragment error.
  hlsModule.instances[0].emit('hlsError', {
    type: 'networkError',
    details: 'fragLoadError',
    fatal: true,
    response: { code: 404 },
    networkDetails: { status: 404 },
  });
  await init;

  assert.equal(engine.state, 'loading');
  assert.equal(engine._recoveryAttempts.sessionRenewals, 1);
  assert.equal(engine.error, null);
  await wait(15);
  assert.equal(session.requests.length, 2);
  assert.equal(session.requests[1].start_position_ms, 30_000, 'renews at the exact position (startup target)');
  assert.equal(session.requests[1].subtitle_stream_index, -1);
  engine.destroy();
});

test('a superseded PlaybackInfo response releases its session without clobbering the adopted one', async () => {
  const hlsModule = createHlsModule();
  const video = createVideo({ paused: true, readyState: 0 });
  const engine = new PlaybackEngine({ itemId: 7, video });
  let resolveFirst = null;
  let resolveSecond = null;
  const discarded = [];
  const adopted = [];
  const session = {
    id: null,
    requests: [],
    request(body) {
      this.requests.push(body);
      return new Promise((resolve) => {
        if (this.requests.length === 1) resolveFirst = resolve;
        else resolveSecond = resolve;
      });
    },
    adopt(info) {
      adopted.push(info);
      this.id = (info && info.hls && info.hls.session_id) || null;
    },
    discard(info) {
      discarded.push(info);
      return Promise.resolve();
    },
    stop() {
      return Promise.resolve();
    },
    prepareExit() {
      return Promise.resolve();
    },
    destroy() {},
  };
  engine._session = session;
  engine._tracks = fakeTracks();
  engine._progress = fakeProgress();
  engine._hlsModule = hlsModule;

  const first = negotiateSource(engine, { startPositionMs: 0, play: true, reason: 'init' });
  const second = negotiateSource(engine, { startPositionMs: 30_000, play: true, reason: 'seek' });
  assert.equal(session.requests.length, 2);

  const orphan = hlsInfo({ hls: { ...hlsInfo().hls, session_id: 'orphan-session' } });
  const fresh = hlsInfo({ hls: { ...hlsInfo().hls, session_id: 'fresh-session' } });
  resolveFirst(orphan);
  await first;

  assert.equal(discarded.length, 1, 'the stale response session is released');
  assert.equal(discarded[0].hls.session_id, 'orphan-session');
  assert.equal(adopted.length, 0, 'the stale response is never adopted');
  assert.equal(session.id, null);

  resolveSecond(fresh);
  await flush();
  assert.equal(adopted.length, 1);
  assert.equal(session.id, 'fresh-session');
  assert.equal(engine.info.hls.session_id, 'fresh-session');
  engine.destroy();
  await second;
});

test('applySourceInfo keeps the pending target when hls.js has not sought yet and applies the unified seek path', async () => {
  const hlsModule = createHlsModule();
  const { engine, video } = playingEngine({ info: null });
  engine._hlsModule = hlsModule;
  engine._tracks = fakeTracks();
  engine._session = fakeSession(null);
  engine._loading = true;
  engine.state = 'loading';
  engine.playIntent = true;
  video.paused = false;
  video.readyState = 3;

  await applySourceInfo(engine, hlsInfo(), { startPositionMs: 30_000, token: engine._token, epoch: engine._seekEpoch });

  assert.equal(video.currentTime, 30, 'hls.js started at the playlist head: engine applies video.currentTime');
  assert.equal(engine._pendingTargetMs, 30_000, 'pending lock is kept until seeked/playing settles');
  assert.equal(engine.getPositionMs(), 30_000);
  assert.equal(engine.state, 'buffering');

  video.seeking = false;
  video.emit('seeked');
  assert.equal(engine._pendingTargetMs, null);
  assert.equal(engine.getPositionMs(), 30_000);
  assert.equal(engine.state, 'playing');
});

test('ended fired during startup is not overwritten by applySourceInfo', async () => {
  const video = createVideo({ paused: true, readyState: 0 });
  const engine = new PlaybackEngine({ itemId: 7, video });
  engine._session = fakeSession(directInfo());
  engine._tracks = fakeTracks();
  engine._progress = fakeProgress();

  const init = engine.init({ startPositionMs: 0, play: true });
  await flush();
  video.emit('loadedmetadata');
  await flush();

  // The short media plays to its end before the startup wait settles.
  video.currentTime = 1.5;
  video.seeking = false;
  video.paused = true;
  video.readyState = 3;
  video.emit('ended');
  video.emit('canplay');
  await init;

  assert.equal(engine.state, 'ended');
  assert.equal(engine.completed, true);
  assert.equal(engine.playIntent, false);
  assert.equal(engine._pendingTargetMs, null);
});

test('destroy while loading cancels startup waiters and destroys the adapter', async () => {
  const hlsModule = createHlsModule();
  const video = createVideo({ paused: true, readyState: 0 });
  const engine = new PlaybackEngine({ itemId: 7, video });
  engine._session = fakeSession(hlsInfo());
  engine._tracks = fakeTracks();
  engine._progress = fakeProgress();
  engine._hlsModule = hlsModule;

  const init = engine.init({ startPositionMs: 0, play: true });
  await flush();
  const hls = hlsModule.instances[0];
  assert.ok(hls);
  engine.destroy();
  await init;

  assert.equal(engine.destroyed, true);
  assert.equal(hls.destroyed, true);
  assert.equal(video.listenerCount('timeupdate'), 0);
});

// --- Message helpers ---------------------------------------------------------

test('clearVideoErrorTimer cancels a pending fallback and scheduleVideoErrorFallback is idempotent', async () => {
  const { engine, video } = playingEngine();
  engine._videoErrorFallbackMs = 10;
  video.error = { code: 3 };
  scheduleVideoErrorFallback(engine);
  scheduleVideoErrorFallback(engine);
  assert.equal(engine._videoErrorTimer !== 0, true);
  clearVideoErrorTimer(engine);
  assert.equal(engine._videoErrorTimer, 0);
  await wait(25);
  assert.equal(engine.state, 'playing');
  assert.equal(engine.error, null);
  assert.equal(SEEKED_TIMEOUT_MS >= 15_000, true);
});

test('handleEnded is a no-op for progress when there is no duration and emits ended once', () => {
  const { engine, video, events } = playingEngine();
  engine.durationMs = 0;
  video.duration = 0;
  video.currentTime = 0;
  video.seeking = false;
  handleEnded(engine);
  assert.equal(engine.state, 'ended');
  assert.equal(events.filter(([type]) => type === 'ended').length, 1);
  assert.equal(events.filter(([type]) => type === 'state').at(-1)[1].state, 'ended');
});

test('bindVideoEvents unbinds every listener it registered', () => {
  const video = createVideo();
  const engine = { destroyed: false };
  const unbind = bindVideoEvents(engine, video);
  assert.ok(video.listenerCount('timeupdate') >= 1);
  assert.ok(video.listenerCount('ended') >= 1);
  unbind();
  assert.equal(video.listenerCount('timeupdate'), 0);
  assert.equal(video.listenerCount('ended'), 0);
});
