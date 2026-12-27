// Node tests for `web/js/player/player_tracks.js` core: pure helpers, VTT
// fetch -> VTTCue + settings, retry/error handling, burn-in pass-through, cue
// offset rebuilds and basic teardown. Cancellation/ASS routing/fallback live in
// `player_tracks_retry.test.mjs`; picker/actions in `player_track_picker.test.mjs`.

import test, { after } from 'node:test';
import assert from 'node:assert/strict';

import {
  CUE_OFFSET_LIMIT_MS,
  TrackController,
  assRawUrl,
  formatSubtitleErrorMessage,
  isAssCodec,
  normalizeCueOffset,
  normalizeLang,
  normalizeSubtitleIndex,
  subtitleTrackLabel,
  trackKind,
} from '../../web/js/player/player_tracks.js';
import {
  FakeVTTCue,
  FakeVideo,
  SETTINGS_VTT,
  VTT_SAMPLE,
  deferred,
  flush,
  installFakeVTTCue,
  makeTracks,
  response,
} from './player_subtitle_support.mjs';

const restoreVTTCue = installFakeVTTCue();
after(restoreVTTCue);

// --- Pure helpers -----------------------------------------------------------

test('normalize helpers reject invalid indices, languages and offsets', () => {
  assert.equal(normalizeSubtitleIndex(null), null);
  assert.equal(normalizeSubtitleIndex(undefined), null);
  assert.equal(normalizeSubtitleIndex(''), null);
  assert.equal(normalizeSubtitleIndex('0'), 0);
  assert.equal(normalizeSubtitleIndex(2), 2);
  assert.equal(normalizeSubtitleIndex(-1), null);
  assert.equal(normalizeSubtitleIndex('nope'), null);
  assert.equal(normalizeSubtitleIndex(Number.POSITIVE_INFINITY), null);
  assert.equal(normalizeLang('en-US'), 'en-US');
  assert.equal(normalizeLang('pt_BR'), 'pt-BR');
  assert.equal(normalizeLang('!!!'), 'und');
  assert.equal(normalizeLang(''), 'und');

  assert.equal(CUE_OFFSET_LIMIT_MS, 10_000);
  assert.equal(normalizeCueOffset(500), 500);
  assert.equal(normalizeCueOffset(149), 100);
  assert.equal(normalizeCueOffset(150), 200);
  assert.equal(normalizeCueOffset(-149), -100);
  assert.equal(normalizeCueOffset(-160), -200);
  assert.equal(normalizeCueOffset(20_000), 10_000);
  assert.equal(normalizeCueOffset(-20_000), -10_000);
  assert.equal(normalizeCueOffset('nonsense'), 0);
  assert.equal(normalizeCueOffset(Number.NaN), 0);
  assert.equal(normalizeCueOffset(Number.POSITIVE_INFINITY), 0);
  assert.ok(Object.is(normalizeCueOffset(-50), 0));
});

test('trackKind prioritises burn-in, detects ass/ssa codecs and defaults to vtt', () => {
  assert.equal(isAssCodec('ass'), true);
  assert.equal(isAssCodec('SSA'), true);
  assert.equal(isAssCodec(' Ass '), true);
  assert.equal(isAssCodec('subrip'), false);
  assert.equal(isAssCodec(''), false);
  assert.equal(isAssCodec(null), false);
  assert.equal(trackKind({ codec: 'ass' }), 'ass');
  assert.equal(trackKind({ codec: 'ssa' }), 'ass');
  assert.equal(trackKind({ codec: 'ass', requires_burn_in: true }), 'burn-in');
  assert.equal(trackKind({ codec: 'pgs', requires_burn_in: true }), 'burn-in');
  assert.equal(trackKind({ codec: 'subrip' }), 'vtt');
  assert.equal(trackKind({}), 'vtt');
  assert.equal(trackKind(null), 'vtt');
});

test('assRawUrl prefers server raw_url and falls back to url + format=raw', () => {
  assert.equal(assRawUrl({ raw_url: ' /raw/4 ', url: '/vtt/4' }), '/raw/4');
  assert.equal(assRawUrl({ url: '/api/v1/watch/subtitles/1/4' }), '/api/v1/watch/subtitles/1/4?format=raw');
  assert.equal(assRawUrl({ url: '/api/v1/watch/subtitles/1/4?quality=raw' }), '/api/v1/watch/subtitles/1/4?quality=raw&format=raw');
  assert.equal(assRawUrl({ raw_url: '   ', url: '/vtt/4' }), '/vtt/4?format=raw');
  assert.equal(assRawUrl({}), '');
  assert.equal(assRawUrl(null), '');
});

test('subtitleTrackLabel and error messages stay URL-free', () => {
  assert.equal(subtitleTrackLabel({ title: ' English ', language: 'en' }), 'English');
  assert.equal(subtitleTrackLabel({ language: 'ja', index: 4 }), 'ja');
  assert.equal(subtitleTrackLabel({ index: 7 }), 'Subtitle 7');
  assert.equal(subtitleTrackLabel({}), 'Subtitle');

  assert.equal(
    formatSubtitleErrorMessage('English', { kind: 'http', status: 404 }),
    'Subtitle track "English" could not be loaded (HTTP 404).',
  );
  assert.equal(
    formatSubtitleErrorMessage('English', { kind: 'network' }),
    'Subtitle track "English" could not be loaded (network error).',
  );
  assert.equal(
    formatSubtitleErrorMessage('English', { kind: 'http', details: { reason: 'missing-url' } }),
    'Subtitle track "English" could not be loaded (missing source).',
  );
  assert.equal(
    formatSubtitleErrorMessage('Japanese', { kind: 'http', status: 404 }, { assError: { kind: 'ass' } }),
    'Subtitle track "Japanese" could not be loaded (ASS failed; HTTP 404).',
  );
  assert.equal(
    formatSubtitleErrorMessage('Japanese', { kind: 'http', status: 404 }, { assError: { kind: 'http', status: 404 } }),
    'Subtitle track "Japanese" could not be loaded (ASS failed; HTTP 404).',
  );
  assert.equal(
    formatSubtitleErrorMessage('Japanese', { kind: 'network' }, { assError: { kind: 'http', status: 404 } }),
    'Subtitle track "Japanese" could not be loaded (ASS failed: HTTP 404; network error).',
  );
  const withUrl = formatSubtitleErrorMessage('English', new Error('boom at /api/v1/watch/subtitles/1/2'));
  assert.ok(!withUrl.includes('/api/'));
});

// --- VTT tracks -------------------------------------------------------------

test('VTT track fetches once, parses cues into VTTCue, applies settings and shows the track', async () => {
  const video = new FakeVideo();
  const fetchCalls = [];
  const onLoading = [];
  const onError = [];
  const controller = new TrackController(video, {
    fetchImpl: async (url, init) => {
      fetchCalls.push({ url, init });
      return response(200, SETTINGS_VTT);
    },
    sleepImpl: async () => {},
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => onError.push([index, message]),
  });
  const tracks = makeTracks();
  const selected = controller.setTracks(tracks, 2);
  assert.equal(selected, 2);
  assert.equal(controller.selected, 2);
  // Loading starts synchronously (real text fetch) and is exposed before the
  // response resolves; no text track exists until cues are ready.
  assert.equal(controller.loading.has(2), true);
  assert.deepEqual(onLoading, [[2, true]]);
  assert.equal(fetchCalls.length, 1);
  assert.equal(fetchCalls[0].url, '/api/v1/watch/subtitles/1/2');
  assert.equal(fetchCalls[0].init.credentials, 'same-origin');
  assert.ok(fetchCalls[0].init.signal instanceof AbortSignal);
  assert.equal(video.textTracks.length, 0);

  await flush();
  assert.equal(controller.loading.size, 0);
  assert.deepEqual(onLoading, [
    [2, true],
    [2, false],
  ]);
  assert.deepEqual(onError, []);
  assert.equal(controller.errors.size, 0);
  assert.equal(video.textTracks.length, 1);
  const track = video.textTracks[0];
  assert.equal(track.kind, 'subtitles');
  assert.equal(track.label, 'English');
  assert.equal(track.language, 'en');
  assert.equal(track.mode, 'showing');
  assert.equal(track.cues.length, 2);

  const first = track.cues[0];
  assert.ok(first instanceof FakeVTTCue);
  assert.equal(first.startTime, 1);
  assert.equal(first.endTime, 3.5);
  assert.equal(first.text, 'Hello <i>world</i>\nSecond line');
  assert.equal(first.align, 'start');
  assert.equal(first.position, 10);
  assert.equal(first.line, 85);
  assert.equal(first.snapToLines, false);

  const second = track.cues[1];
  assert.equal(second.startTime, 62.25);
  assert.equal(second.endTime, 64);
  assert.equal(second.text, 'Short form');
  assert.equal(second.align, 'center');
  assert.equal(second.line, 'auto');
  controller.destroy();
});

test('a matching pre-existing text track on the video is reused and its cues replaced', async () => {
  const video = new FakeVideo();
  const stale = video.addTextTrack('subtitles', 'English', 'en');
  stale.mode = 'showing';
  stale.addCue({ startTime: 99, endTime: 100, text: 'stale' });
  const controller = new TrackController(video, {
    fetchImpl: async () => response(200, VTT_SAMPLE),
    sleepImpl: async () => {},
  });
  controller.setTracks(makeTracks(), 2);
  await flush();
  assert.equal(video.textTracks.length, 1, 'no duplicate text track added');
  assert.equal(video.textTracks[0], stale);
  assert.equal(stale.mode, 'showing');
  assert.deepEqual(
    stale.cues.map((cue) => cue.text),
    ['Hello', 'World'],
  );
  assert.equal(stale.cues.some((cue) => cue.text === 'stale'), false);
  controller.destroy();
});

test('VTT track retries 503 twice with 300/900ms backoff and reports loading once', async () => {
  const video = new FakeVideo();
  const delays = [];
  const onLoading = [];
  let calls = 0;
  const controller = new TrackController(video, {
    fetchImpl: async () => {
      calls += 1;
      if (calls <= 2) return response(503);
      return response(200, VTT_SAMPLE);
    },
    sleepImpl: async (ms) => {
      delays.push(ms);
    },
    onLoading: (index, loading) => onLoading.push([index, loading]),
  });
  controller.setTracks(makeTracks(), 2);
  await flush();
  assert.equal(calls, 3);
  assert.deepEqual(delays, [300, 900]);
  assert.deepEqual(onLoading, [
    [2, true],
    [2, false],
  ]);
  assert.equal(controller.loading.size, 0);
  assert.equal(controller.errors.size, 0);
  assert.equal(video.textTracks.length, 1);
  assert.equal(video.textTracks[0].mode, 'showing');
  assert.equal(video.textTracks[0].cues.length, 2);
  controller.destroy();
});

test('non-retryable 4xx records an error, calls onError once, and select(index) retries', async () => {
  const video = new FakeVideo();
  const delays = [];
  const fetchCalls = [];
  const onLoading = [];
  const onError = [];
  let mode = 'fail';
  const controller = new TrackController(video, {
    fetchImpl: async (url) => {
      fetchCalls.push(url);
      return mode === 'fail' ? response(404) : response(200, VTT_SAMPLE);
    },
    sleepImpl: async (ms) => {
      delays.push(ms);
    },
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => onError.push([index, message]),
  });

  assert.equal(controller.setTracks(makeTracks(), 2), 2);
  await flush();
  assert.equal(fetchCalls.length, 1, '404 must not be retried');
  assert.deepEqual(delays, []);
  assert.equal(controller.loading.size, 0);
  assert.equal(video.textTracks.length, 0);
  const message = controller.errors.get(2);
  assert.equal(message, 'Subtitle track "English" could not be loaded (HTTP 404).');
  assert.ok(!message.includes('/api/'));
  assert.deepEqual(onError, [[2, message]]);
  assert.deepEqual(onLoading, [
    [2, true],
    [2, false],
  ]);

  // Re-selecting the failed track clears the error and retries with a fresh load.
  mode = 'ok';
  assert.equal(controller.select(2), 2);
  assert.equal(controller.errors.has(2), false);
  assert.equal(controller.loading.has(2), true);
  await flush();
  assert.equal(fetchCalls.length, 2);
  assert.equal(controller.errors.size, 0);
  assert.deepEqual(onError, [[2, message]]);
  assert.deepEqual(onLoading, [
    [2, true],
    [2, false],
    [2, true],
    [2, false],
  ]);
  assert.equal(controller.loading.size, 0);
  assert.equal(video.textTracks.length, 1);
  assert.equal(video.textTracks[0].mode, 'showing');
  assert.equal(video.textTracks[0].cues.length, 2);
  controller.destroy();
});

test('onError may clear the selection (engine behaviour) and a later select reloads the track', async () => {
  const video = new FakeVideo();
  const onLoading = [];
  const onError = [];
  let mode = 'fail';
  let controller = null;
  controller = new TrackController(video, {
    fetchImpl: async () => (mode === 'fail' ? response(404) : response(200, VTT_SAMPLE)),
    sleepImpl: async () => {},
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => {
      onError.push([index, message]);
      controller.select(null);
    },
  });
  controller.setTracks(makeTracks(), 2);
  await flush();
  assert.equal(controller.selected, null);
  assert.equal(controller.selected, null);
  assert.equal(controller.errors.has(2), true);
  assert.equal(controller.loading.size, 0);
  assert.equal(video.textTracks.length, 0);
  assert.deepEqual(onLoading, [
    [2, true],
    [2, false],
  ]);
  assert.equal(onError.length, 1);

  mode = 'ok';
  assert.equal(controller.select(2), 2);
  await flush();
  assert.equal(controller.selected, 2);
  assert.equal(controller.errors.size, 0);
  assert.equal(video.textTracks.length, 1);
  assert.equal(video.textTracks[0].mode, 'showing');
  assert.equal(video.textTracks[0].cues.length, 2);
  controller.destroy();
});

test('selecting the same track retries when a previous failure left it unrendered and the error was cleared', async () => {
  const video = new FakeVideo();
  const onError = [];
  let mode = 'fail';
  let fetchCalls = 0;
  const controller = new TrackController(video, {
    fetchImpl: async () => {
      fetchCalls += 1;
      return mode === 'fail' ? response(404) : response(200, VTT_SAMPLE);
    },
    sleepImpl: async () => {},
    onError: (index, message) => onError.push([index, message]),
  });
  controller.setTracks(makeTracks(), 2);
  await flush();
  assert.equal(controller.selected, 2);
  assert.equal(controller.errors.has(2), true);
  assert.equal(video.textTracks.length, 0);
  // Engine cleared the error itself before re-selecting; TrackController must
  // still notice nothing is rendered and load again.
  controller.errors.delete(2);
  mode = 'ok';
  assert.equal(controller.select(2), 2);
  assert.equal(controller.loading.has(2), true);
  await flush();
  assert.equal(fetchCalls, 2);
  assert.equal(controller.errors.size, 0);
  assert.equal(onError.length, 1);
  assert.equal(video.textTracks.length, 1);
  assert.equal(video.textTracks[0].mode, 'showing');
  assert.equal(video.textTracks[0].cues.length, 2);
  controller.destroy();
});

test('selecting the already-selected track is a no-op and never refetches', async () => {
  const video = new FakeVideo();
  let fetchCalls = 0;
  const onError = [];
  const controller = new TrackController(video, {
    fetchImpl: async () => {
      fetchCalls += 1;
      return response(200, VTT_SAMPLE);
    },
    sleepImpl: async () => {},
    onError: (index, message) => onError.push([index, message]),
  });
  controller.setTracks(makeTracks(), 2);
  await flush();
  assert.equal(fetchCalls, 1);
  assert.equal(video.textTracks.length, 1);
  assert.equal(controller.select(2), 2);
  await flush();
  assert.equal(fetchCalls, 1);
  assert.equal(controller.loading.size, 0);
  assert.equal(video.textTracks.length, 1);
  assert.equal(video.textTracks[0].mode, 'showing');
  assert.equal(video.textTracks[0].cues.length, 2);
  assert.deepEqual(onError, []);
  controller.destroy();
});

// --- Burn-in tracks ---------------------------------------------------------

test('burn-in tracks are selectable without fetching or creating text tracks', async () => {
  const video = new FakeVideo();
  let fetchCalls = 0;
  const onLoading = [];
  const onError = [];
  const controller = new TrackController(video, {
    fetchImpl: async () => {
      fetchCalls += 1;
      return response(200, VTT_SAMPLE);
    },
    sleepImpl: async () => {},
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => onError.push([index, message]),
  });
  const tracks = makeTracks();

  assert.equal(controller.setTracks(tracks, 3), 3);
  await flush();
  assert.equal(controller.selected, 3);
  assert.equal(fetchCalls, 0);
  assert.equal(video.textTracks.length, 0);
  assert.equal(controller.loading.size, 0);
  assert.equal(controller.errors.size, 0);
  assert.deepEqual(onLoading, []);
  assert.deepEqual(onError, []);

  // Repeating the burn-in setTracks is idempotent (engine renegotiation).
  assert.equal(controller.setTracks(tracks, 3), 3);
  await flush();
  assert.equal(fetchCalls, 0);
  assert.equal(video.textTracks.length, 0);
  assert.equal(controller.loading.size, 0);

  // Selecting a text track works; switching to burn-in clears + disables it
  // without fetching or reporting errors.
  assert.equal(controller.select(2), 2);
  await flush();
  assert.equal(fetchCalls, 1);
  assert.equal(video.textTracks.length, 1);
  assert.equal(video.textTracks[0].mode, 'showing');
  assert.equal(video.textTracks[0].cues.length, 2);
  assert.equal(controller.select(3), 3);
  await flush();
  assert.equal(controller.selected, 3);
  assert.equal(fetchCalls, 1);
  assert.equal(video.textTracks[0].mode, 'disabled');
  assert.equal(video.textTracks[0].cues.length, 0);
  assert.equal(controller.loading.size, 0);
  assert.equal(controller.errors.size, 0);
  assert.deepEqual(onError, []);
  assert.deepEqual(onLoading, [
    [2, true],
    [2, false],
  ]);

  assert.equal(controller.select(null), null);
  assert.equal(controller.selected, null);
  assert.equal(controller.select(999), null);
  assert.equal(controller.selected, null);
  controller.destroy();
});

// --- Cue offset -------------------------------------------------------------

test('setCueOffset rebuilds the active VTT cues with clamping/rounding and no refetch', async () => {
  const video = new FakeVideo();
  let fetchCalls = 0;
  const controller = new TrackController(video, {
    fetchImpl: async () => {
      fetchCalls += 1;
      return response(200, VTT_SAMPLE);
    },
    sleepImpl: async () => {},
  });
  const tracks = makeTracks();
  // Offset set before loading is applied when cues are built.
  assert.equal(controller.setCueOffset(1000), 1000);
  assert.equal(controller.cueOffsetMs, 1000);
  controller.setTracks(tracks, 2);
  await flush();
  assert.equal(fetchCalls, 1);
  assert.equal(video.textTracks.length, 1);
  const track = video.textTracks[0];
  const cueTimes = () => track.cues.map((cue) => [cue.startTime, cue.endTime]);
  assert.deepEqual(cueTimes(), [
    [2, 3],
    [6, 7.5],
  ]);

  assert.equal(controller.setCueOffset(500), 500);
  assert.deepEqual(cueTimes(), [
    [1.5, 2.5],
    [5.5, 7],
  ]);
  assert.equal(controller.setCueOffset(0), 0);
  assert.deepEqual(cueTimes(), [
    [1, 2],
    [5, 6.5],
  ]);
  assert.equal(controller.setCueOffset(-2000), -2000);
  assert.deepEqual(cueTimes(), [
    [0, 0],
    [3, 4.5],
  ]);
  // Rebuilding always starts from the parsed originals, never accumulates.
  assert.equal(controller.setCueOffset(0), 0);
  assert.deepEqual(cueTimes(), [
    [1, 2],
    [5, 6.5],
  ]);
  assert.equal(controller.setCueOffset(20_000), 10_000);
  assert.equal(controller.setCueOffset(-20_000), -10_000);
  assert.equal(controller.setCueOffset(149), 100);
  assert.equal(controller.setCueOffset(150), 200);
  assert.equal(controller.setCueOffset('nonsense'), 0);
  assert.deepEqual(cueTimes(), [
    [1, 2],
    [5, 6.5],
  ]);
  assert.equal(fetchCalls, 1, 'offset changes must not refetch');
  assert.equal(video.textTracks.length, 1, 'the same text track is reused');
  assert.equal(video.textTracks[0], track);
  assert.equal(track.mode, 'showing');
  assert.equal(track.cues.length, 2);

  // Offset persists across a renegotiation/setTracks reload.
  controller.setCueOffset(500);
  controller.setTracks(tracks, 2);
  await flush();
  assert.equal(fetchCalls, 2);
  assert.equal(video.textTracks[0], track);
  assert.deepEqual(cueTimes(), [
    [1.5, 2.5],
    [5.5, 7],
  ]);
  controller.destroy();
});

// --- Teardown / races -------------------------------------------------------

test('destroy stops rendering, clears state, mutes callbacks and makes later calls no-ops', async () => {
  const video = new FakeVideo();
  let fetchCalls = 0;
  const onLoading = [];
  const onError = [];
  const controller = new TrackController(video, {
    fetchImpl: async () => {
      fetchCalls += 1;
      return response(200, VTT_SAMPLE);
    },
    sleepImpl: async () => {},
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => onError.push([index, message]),
  });
  controller.setTracks(makeTracks(), 2);
  await flush();
  const track = video.textTracks[0];
  assert.equal(track.mode, 'showing');
  assert.equal(track.cues.length, 2);

  controller.destroy();
  assert.equal(controller.selected, null);
  assert.deepEqual(controller.tracks, []);
  assert.equal(controller.errors.size, 0);
  assert.equal(controller.loading.size, 0);
  assert.equal(track.mode, 'disabled');
  assert.equal(track.cues.length, 0);
  assert.deepEqual(onLoading, [
    [2, true],
    [2, false],
  ]);
  assert.deepEqual(onError, []);

  assert.equal(controller.setTracks(makeTracks(), 2), null);
  assert.equal(controller.select(2), null);
  assert.equal(controller.selected, null);
  controller.clear();
  controller.destroy();
  await flush();
  assert.equal(fetchCalls, 1, 'no loads after destroy');
  assert.equal(controller.loading.size, 0);
  assert.deepEqual(onError, []);
});

test('destroy during a pending VTT fetch aborts it, ignores the late response and clears loading', async () => {
  const video = new FakeVideo();
  const def = deferred();
  const signals = [];
  const onLoading = [];
  const onError = [];
  const controller = new TrackController(video, {
    fetchImpl: (url, init) => {
      signals.push(init.signal);
      return def.promise;
    },
    sleepImpl: async () => {},
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => onError.push([index, message]),
  });
  controller.setTracks(makeTracks(), 2);
  assert.equal(controller.loading.has(2), true);
  assert.deepEqual(onLoading, [[2, true]]);
  controller.destroy();
  assert.equal(signals[0].aborted, true);
  assert.equal(controller.loading.size, 0);
  assert.equal(controller.selected, null);
  assert.deepEqual(onLoading, [[2, true]], 'destroy mutes the trailing loading=false callback');

  // Late 404 after destroy must be ignored (no error/onError/textTrack).
  def.resolve(response(404));
  await flush();
  assert.equal(controller.errors.size, 0);
  assert.deepEqual(onError, []);
  assert.equal(video.textTracks.length, 0);
  assert.equal(controller.loading.size, 0);
});

test('setTimelineShift compensates HLS keyframe snap for WebVTT cues without altering user cueOffsetMs', async () => {
  const video = new FakeVideo();
  const controller = new TrackController(video, {
    fetchImpl: async () => response(200, VTT_SAMPLE),
    sleepImpl: async () => {},
  });
  controller.setTracks(makeTracks(), 2);
  await flush();
  const track = video.textTracks[0];
  assert.equal(track.cues[0].startTime, 1);
  assert.equal(track.cues[0].endTime, 2);

  // Real movie time lags video.currentTime by 1.912s -> VTT cues shift +1.912s.
  assert.equal(controller.setTimelineShift(-1912), -1912);
  assert.equal(controller.cueOffsetMs, 0);
  assert.ok(Math.abs(track.cues[0].startTime - 2.912) < 1e-6);
  assert.ok(Math.abs(track.cues[0].endTime - 3.912) < 1e-6);

  // User offset (+500 ms later) composes cleanly on top of the HLS shift.
  controller.setCueOffset(500);
  assert.equal(controller.cueOffsetMs, 500);
  assert.ok(Math.abs(track.cues[0].startTime - 3.412) < 1e-6);
  assert.ok(Math.abs(track.cues[0].endTime - 4.412) < 1e-6);

  controller.setTimelineShift(0);
  assert.ok(Math.abs(track.cues[0].startTime - 1.5) < 1e-6);
  controller.destroy();
});
