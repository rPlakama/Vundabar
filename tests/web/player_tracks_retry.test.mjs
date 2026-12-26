// Node tests for Phase 5 subtitle cancellation, ASS routing/fallback and
// teardown races:
//   - switching tracks aborts in-flight fetches and discards late results
//   - ASS tracks fetch raw ASS, receive MKV fonts/offset, and fall back to
//     WebVTT on ASS fetch / renderer init / ready-timeout failure
//   - burn-in renegotiation tears down renderers without leaking workers
// `AssRenderer` itself is covered in `player_ass.test.mjs`.

import test, { after } from 'node:test';
import assert from 'node:assert/strict';

import { TrackController } from '../../web/js/player/player_tracks.js';
import {
  FakeVideo,
  VTT_SAMPLE,
  deferred,
  flush,
  installFakeVTTCue,
  makeAssHarness,
  makeTracks,
  response,
  tick,
  twoVttTracks,
  waitFor,
} from './player_subtitle_support.mjs';

const restoreVTTCue = installFakeVTTCue();
after(restoreVTTCue);

// --- Concurrency / cancellation ---------------------------------------------

test('switching tracks aborts the old fetch, clears modes and discards late results', async () => {
  const video = new FakeVideo();
  const defA = deferred();
  const defB = deferred();
  const signals = [];
  const onLoading = [];
  const onError = [];
  const controller = new TrackController(video, {
    fetchImpl: (url, init) => {
      signals.push(init.signal);
      return url.endsWith('/2') ? defA.promise : defB.promise;
    },
    sleepImpl: async () => {},
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => onError.push([index, message]),
  });
  const tracks = twoVttTracks();
  controller.setTracks(tracks, 2);
  assert.equal(signals.length, 1);
  assert.equal(signals[0].aborted, false);
  assert.equal(controller.loading.has(2), true);
  assert.deepEqual(onLoading, [[2, true]]);

  assert.equal(controller.select(5), 5);
  assert.equal(signals[0].aborted, true, 'old fetch must be aborted');
  assert.equal(signals.length, 2);
  assert.equal(signals[1].aborted, false);
  assert.equal(controller.loading.has(2), false);
  assert.equal(controller.loading.has(5), true);
  assert.deepEqual(onLoading, [
    [2, true],
    [2, false],
    [5, true],
  ]);

  // New track resolves first.
  defB.resolve(response(200, 'WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nTrack B\n'));
  await flush();
  assert.equal(video.textTracks.length, 1);
  assert.equal(video.textTracks[0].label, 'French');
  assert.equal(video.textTracks[0].cues[0].text, 'Track B');
  assert.equal(video.textTracks[0].mode, 'showing');
  assert.equal(controller.selected, 5);
  assert.equal(controller.loading.size, 0);
  assert.deepEqual(onLoading, [
    [2, true],
    [2, false],
    [5, true],
    [5, false],
  ]);

  // Late 404 for the cancelled track is ignored: no error, no onError.
  defA.resolve(response(404));
  await flush();
  assert.equal(controller.errors.size, 0);
  assert.deepEqual(onError, []);
  assert.equal(video.textTracks.length, 1);
  assert.equal(video.textTracks[0].label, 'French');
  assert.equal(video.textTracks[0].cues[0].text, 'Track B');
  controller.destroy();
});

test('an in-flight fetch rejected with AbortError after a switch is not reported as an error', async () => {
  const video = new FakeVideo();
  const pending = [];
  const onLoading = [];
  const onError = [];
  const controller = new TrackController(video, {
    fetchImpl: (url, init) => {
      const entry = { url, init, resolve: null, reject: null };
      const promise = new Promise((resolve, reject) => {
        entry.resolve = resolve;
        entry.reject = reject;
      });
      entry.promise = promise;
      pending.push(entry);
      init.signal.addEventListener('abort', () => entry.reject(new DOMException('aborted', 'AbortError')));
      return promise;
    },
    sleepImpl: async () => {},
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => onError.push([index, message]),
  });
  controller.setTracks(twoVttTracks(), 2);
  assert.equal(pending.length, 1);
  assert.equal(controller.select(5), 5);
  assert.equal(pending[0].init.signal.aborted, true);
  pending[1].resolve(response(200, VTT_SAMPLE));
  await flush();
  assert.equal(controller.selected, 5);
  assert.equal(controller.errors.size, 0);
  assert.deepEqual(onError, []);
  assert.equal(controller.loading.size, 0);
  assert.deepEqual(onLoading, [
    [2, true],
    [2, false],
    [5, true],
    [5, false],
  ]);
  assert.equal(video.textTracks.length, 1);
  assert.equal(video.textTracks[0].label, 'French');
  assert.equal(video.textTracks[0].mode, 'showing');
  controller.destroy();
});

// --- ASS tracks -------------------------------------------------------------

test('ASS tracks fetch raw ASS, pass MKV fonts/offset to the renderer and update offset with the right sign', async () => {
  const video = new FakeVideo();
  const { loaderCalls, renderers, loadAssRenderer } = makeAssHarness();
  const fetchCalls = [];
  const onLoading = [];
  const onError = [];
  const controller = new TrackController(video, {
    loadAssRenderer,
    fetchImpl: async (url, init) => {
      fetchCalls.push({ url, init });
      return response(200, '[Script Info]\nTitle: Test\n[Events]\n');
    },
    sleepImpl: async () => {},
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => onError.push([index, message]),
  });
  const tracks = makeTracks();
  const fonts = ['/api/v1/watch/fonts/9/0', 'https://evil.example/f.woff2', { url: '/api/v1/watch/fonts/9/1' }];
  assert.equal(controller.setTracks(tracks, 4, { fonts }), 4);
  assert.equal(controller.loading.has(4), true);
  assert.equal(fetchCalls.length, 1);
  assert.equal(fetchCalls[0].url, '/api/v1/watch/subtitles/1/4?format=raw');
  assert.equal(fetchCalls[0].init.credentials, 'same-origin');

  await flush();
  assert.equal(video.textTracks.length, 0, 'ASS tracks never create a text track');
  assert.equal(controller.loading.size, 0);
  assert.equal(controller.errors.size, 0);
  assert.deepEqual(onError, []);
  assert.deepEqual(onLoading, [
    [4, true],
    [4, false],
  ]);
  assert.equal(loaderCalls.length, 1);
  assert.equal(loaderCalls[0].video, video);
  assert.equal(loaderCalls[0].subContent, '[Script Info]\nTitle: Test\n[Events]\n');
  assert.deepEqual(loaderCalls[0].fontUrls, ['/api/v1/watch/fonts/9/0', '/api/v1/watch/fonts/9/1']);
  assert.equal(loaderCalls[0].offsetMs, 0);
  assert.ok(loaderCalls[0].signal instanceof AbortSignal, 'load gets the track abort signal');
  assert.equal(loaderCalls[0].signal.aborted, false);
  assert.equal(renderers.length, 1);
  assert.equal(renderers[0].destroyed, 0);
  assert.equal(controller.selected, 4);

  // Positive offset (subtitles later) => negative renderer timeOffset.
  assert.equal(controller.setCueOffset(500), 500);
  assert.equal(renderers[0].offsetMs, 500);
  assert.equal(renderers[0].timeOffset, -0.5);
  assert.equal(controller.setCueOffset(-200), -200);
  assert.equal(renderers[0].timeOffset, 0.2);
  assert.equal(controller.setCueOffset(0), 0);
  assert.ok(Object.is(renderers[0].timeOffset, 0));
  assert.equal(fetchCalls.length, 1, 'offset changes never refetch');
  assert.equal(loaderCalls.length, 1, 'offset changes never reinitialize jassub');

  // Off destroys the renderer without another fetch/load.
  assert.equal(controller.select(null), null);
  assert.equal(renderers[0].destroyed, 1);
  assert.equal(loaderCalls[0].signal.aborted, true, 'switching off aborts the track signal');
  assert.equal(controller.selected, null);
  assert.equal(fetchCalls.length, 1);
  assert.equal(loaderCalls.length, 1);
  assert.equal(controller.loading.size, 0);
  controller.destroy();
});

test('ASS tracks without raw_url fetch url + ?format=raw and receive the current cue offset', async () => {
  const video = new FakeVideo();
  const { loaderCalls, loadAssRenderer } = makeAssHarness();
  const fetchCalls = [];
  const controller = new TrackController(video, {
    loadAssRenderer,
    fetchImpl: async (url) => {
      fetchCalls.push(url);
      return response(200, '[Script Info]\n[Events]\n');
    },
    sleepImpl: async () => {},
  });
  const tracks = [{ index: 5, language: 'ja', codec: 'SSA', url: '/api/v1/watch/subtitles/1/5' }];
  controller.setCueOffset(300);
  controller.setTracks(tracks, 5);
  await flush();
  assert.deepEqual(fetchCalls, ['/api/v1/watch/subtitles/1/5?format=raw']);
  assert.equal(loaderCalls.length, 1);
  assert.equal(loaderCalls[0].offsetMs, 300);
  assert.equal(controller.loading.size, 0);
  assert.equal(controller.errors.size, 0);
  controller.destroy();
});

test('ASS renegotiation destroys the previous renderer, never leaks and treats burn-in as passive', async () => {
  const video = new FakeVideo();
  const { loaderCalls, renderers, loadAssRenderer } = makeAssHarness();
  let fetchCalls = 0;
  const controller = new TrackController(video, {
    loadAssRenderer,
    fetchImpl: async () => {
      fetchCalls += 1;
      return response(200, '[Script Info]\n[Events]\n');
    },
    sleepImpl: async () => {},
  });
  const tracks = makeTracks();

  controller.setTracks(tracks, 4);
  await flush();
  assert.equal(renderers.length, 1);
  assert.equal(fetchCalls, 1);

  // Same ASS track renegotiated: old renderer torn down, exactly one fresh load.
  controller.setTracks(tracks, 4);
  await flush();
  assert.equal(renderers.length, 2);
  assert.equal(renderers[0].destroyed, 1);
  assert.equal(renderers[1].destroyed, 0);
  assert.equal(fetchCalls, 2);
  assert.equal(loaderCalls.length, 2);

  // Burn-in renegotiation: selected recorded, old renderer destroyed, no load.
  controller.setTracks(tracks, 3);
  await flush();
  assert.equal(controller.selected, 3);
  assert.equal(renderers[1].destroyed, 1);
  assert.equal(fetchCalls, 2);
  assert.equal(loaderCalls.length, 2);
  assert.equal(video.textTracks.length, 0);
  assert.equal(controller.loading.size, 0);
  assert.equal(controller.errors.size, 0);

  // Repeated burn-in setTracks stays passive/idempotent.
  controller.setTracks(tracks, 3);
  await flush();
  assert.equal(renderers.length, 2);
  assert.equal(fetchCalls, 2);

  // Back to ASS: only the new renderer is active.
  controller.setTracks(tracks, 4);
  await flush();
  assert.equal(renderers.length, 3);
  assert.equal(renderers[2].destroyed, 0);
  assert.equal(fetchCalls, 3);
  controller.destroy();
  assert.equal(renderers[2].destroyed, 1);
});

test('ASS failure falls back to WebVTT cues from track.url without reporting an error', async () => {
  const video = new FakeVideo();
  const { loaderCalls, loadAssRenderer } = makeAssHarness();
  const urls = [];
  const delays = [];
  const onLoading = [];
  const onError = [];
  const controller = new TrackController(video, {
    loadAssRenderer,
    fetchImpl: async (url) => {
      urls.push(url);
      if (url.includes('format=raw')) return response(404);
      return response(200, VTT_SAMPLE);
    },
    sleepImpl: async (ms) => {
      delays.push(ms);
    },
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => onError.push([index, message]),
  });
  controller.setTracks(makeTracks(), 4);
  await flush();
  assert.deepEqual(urls, ['/api/v1/watch/subtitles/1/4?format=raw', '/api/v1/watch/subtitles/1/4']);
  assert.deepEqual(delays, [], '404 on the ASS source must not retry');
  assert.equal(loaderCalls.length, 0);
  assert.equal(video.textTracks.length, 1);
  assert.equal(video.textTracks[0].kind, 'subtitles');
  assert.equal(video.textTracks[0].label, 'Japanese');
  assert.equal(video.textTracks[0].language, 'ja');
  assert.equal(video.textTracks[0].mode, 'showing');
  assert.equal(video.textTracks[0].cues.length, 2);
  assert.equal(controller.errors.size, 0);
  assert.deepEqual(onError, []);
  assert.deepEqual(onLoading, [
    [4, true],
    [4, false],
  ]);
  assert.equal(controller.loading.size, 0);
  assert.equal(controller.selected, 4);
  controller.destroy();
});

test('ASS renderer initialization failure falls back to WebVTT cues', async () => {
  const video = new FakeVideo();
  const urls = [];
  const onLoading = [];
  const onError = [];
  const loaderCalls = [];
  const controller = new TrackController(video, {
    loadAssRenderer: async (params) => {
      loaderCalls.push(params);
      throw new Error('jassub init failed at /vendor/jassub.es.js');
    },
    fetchImpl: async (url) => {
      urls.push(url);
      return url.includes('format=raw') ? response(200, '[Script Info]\n[Events]\n') : response(200, VTT_SAMPLE);
    },
    sleepImpl: async () => {},
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => onError.push([index, message]),
  });
  controller.setTracks(makeTracks(), 4);
  await flush();
  assert.deepEqual(urls, ['/api/v1/watch/subtitles/1/4?format=raw', '/api/v1/watch/subtitles/1/4']);
  assert.equal(loaderCalls.length, 1);
  assert.equal(loaderCalls[0].subContent, '[Script Info]\n[Events]\n');
  assert.equal(video.textTracks.length, 1);
  assert.equal(video.textTracks[0].mode, 'showing');
  assert.equal(video.textTracks[0].cues.length, 2);
  assert.equal(controller.errors.size, 0);
  assert.deepEqual(onError, []);
  assert.deepEqual(onLoading, [
    [4, true],
    [4, false],
  ]);
  assert.equal(controller.loading.size, 0);
  controller.destroy();
});

test('ASS ready timeout (default loader) falls back to WebVTT cues', async () => {
  const video = new FakeVideo();
  let instance = null;
  class PendingJassub {
    constructor(options) {
      this.options = options;
      this.timeOffset = options.timeOffset ?? 0;
      this.destroyed = 0;
      this.ready = new Promise(() => {});
      instance = this;
    }

    async destroy() {
      this.destroyed += 1;
    }
  }
  const urls = [];
  const onLoading = [];
  const onError = [];
  const controller = new TrackController(video, {
    loadModule: async () => ({ default: PendingJassub }),
    assReadyTimeoutMs: 15,
    fetchImpl: async (url) => {
      urls.push(url);
      return url.includes('format=raw') ? response(200, '[Script Info]\n[Events]\n') : response(200, VTT_SAMPLE);
    },
    sleepImpl: async () => {},
    onLoading: (index, loading) => onLoading.push([index, loading]),
    onError: (index, message) => onError.push([index, message]),
  });
  controller.setTracks(makeTracks(), 4);
  await waitFor(() => video.textTracks.length === 1 && video.textTracks[0].mode === 'showing');
  assert.deepEqual(urls, ['/api/v1/watch/subtitles/1/4?format=raw', '/api/v1/watch/subtitles/1/4']);
  assert.ok(instance, 'JASSUB instance should have been constructed before timing out');
  assert.equal(instance.destroyed, 1);
  assert.equal(video.textTracks[0].cues.length, 2);
  assert.equal(controller.errors.size, 0);
  assert.deepEqual(onError, []);
  assert.deepEqual(onLoading, [
    [4, true],
    [4, false],
  ]);
  assert.equal(controller.loading.size, 0);
  controller.destroy();
});

test('ASS failure plus WebVTT fallback failure records one error and calls onError after loading clears', async () => {
  const video = new FakeVideo();
  const { loaderCalls, loadAssRenderer } = makeAssHarness();
  const urls = [];
  const events = [];
  const controller = new TrackController(video, {
    loadAssRenderer,
    fetchImpl: async (url) => {
      urls.push(url);
      return response(404);
    },
    sleepImpl: async () => {},
    onLoading: (index, loading) => events.push(['loading', index, loading]),
    onError: (index, message) => events.push(['error', index, message]),
  });
  controller.setTracks(makeTracks(), 4);
  await flush();
  assert.deepEqual(urls, ['/api/v1/watch/subtitles/1/4?format=raw', '/api/v1/watch/subtitles/1/4']);
  assert.equal(loaderCalls.length, 0);
  assert.equal(controller.errors.size, 1);
  const message = controller.errors.get(4);
  assert.equal(message, 'Subtitle track "Japanese" could not be loaded (ASS failed; HTTP 404).');
  assert.ok(!message.includes('/api/'));
  assert.deepEqual(events, [
    ['loading', 4, true],
    ['loading', 4, false],
    ['error', 4, message],
  ]);
  assert.equal(controller.loading.size, 0);
  assert.equal(video.textTracks.length, 0);
  assert.equal(controller.selected, 4);
  controller.destroy();

  // Renderer failure + fallback HTTP failure: the renderer error detail is not
  // leaked; the message names both failures.
  const video2 = new FakeVideo();
  const events2 = [];
  const controller2 = new TrackController(video2, {
    loadAssRenderer: async () => {
      throw new Error('jassub failed at /vendor/jassub.es.js');
    },
    fetchImpl: async (url) => (url.includes('format=raw') ? response(200, '[Script Info]') : response(404)),
    sleepImpl: async () => {},
    onLoading: (index, loading) => events2.push(['loading', index, loading]),
    onError: (index, message) => events2.push(['error', index, message]),
  });
  controller2.setTracks(makeTracks(), 4);
  await flush();
  const message2 = controller2.errors.get(4);
  assert.equal(message2, 'Subtitle track "Japanese" could not be loaded (ASS failed; HTTP 404).');
  assert.ok(!message2.includes('/vendor/') && !message2.includes('/api/'));
  assert.equal(controller2.loading.size, 0);
  assert.equal(video2.textTracks.length, 0);
  assert.deepEqual(events2.map((entry) => entry[0]), ['loading', 'loading', 'error']);
  controller2.destroy();
});

test('destroy and track switch tear down late-resolving ASS renderers instead of leaking workers', async () => {
  // Late renderer resolving after destroy().
  const video = new FakeVideo();
  const def = deferred();
  let destroyed = 0;
  const controller = new TrackController(video, {
    loadAssRenderer: () => def.promise,
    fetchImpl: async () => response(200, '[Script Info]'),
    sleepImpl: async () => {},
  });
  controller.setTracks(makeTracks(), 4);
  await flush(); // raw ASS fetch done, renderer loader pending
  assert.equal(controller.loading.has(4), true);
  controller.destroy();
  assert.equal(controller.selected, null);
  assert.equal(controller.loading.size, 0);
  def.resolve({ setOffset() {}, destroy: () => { destroyed += 1; } });
  await flush();
  assert.equal(destroyed, 1);

  // Late renderer resolving after switching to another track.
  const video2 = new FakeVideo();
  const def2 = deferred();
  let destroyed2 = 0;
  const onError = [];
  const controller2 = new TrackController(video2, {
    loadAssRenderer: () => def2.promise,
    fetchImpl: async () => response(200, '[Script Info]'),
    sleepImpl: async () => {},
    onError: (index, message) => onError.push([index, message]),
  });
  controller2.setTracks(makeTracks(), 4);
  await flush();
  assert.equal(controller2.loading.has(4), true);
  assert.equal(controller2.select(2), 2);
  assert.equal(controller2.loading.has(4), false);
  assert.equal(controller2.loading.has(2), true);
  def2.resolve({ setOffset() {}, destroy: () => { destroyed2 += 1; } });
  await flush();
  assert.equal(destroyed2, 1, 'stale ASS renderer must be destroyed');
  assert.deepEqual(onError, []);
  assert.equal(controller2.selected, 2);
  assert.equal(controller2.errors.size, 0);
  assert.equal(controller2.loading.size, 0);
  assert.equal(video2.textTracks.length, 1);
  assert.equal(video2.textTracks[0].mode, 'showing');
  controller2.destroy();
});

test('switching away from an ASS track waiting for ready aborts and destroys the renderer immediately', async () => {
  const video = new FakeVideo();
  const instances = [];
  class PendingJassub {
    constructor(options) {
      this.options = options;
      this.timeOffset = options.timeOffset ?? 0;
      this.destroyed = 0;
      this.ready = new Promise(() => {});
      instances.push(this);
    }

    async destroy() {
      this.destroyed += 1;
    }
  }
  const onError = [];
  const controller = new TrackController(video, {
    loadModule: async () => ({ default: PendingJassub }),
    // Default 20s ready timeout: the abort signal must tear the worker down
    // long before the timeout, otherwise switching tracks would leak it.
    assReadyTimeoutMs: 20_000,
    fetchImpl: async (url) => {
      if (url.includes('format=raw')) return response(200, '[Script Info]\n[Events]\n');
      return response(200, VTT_SAMPLE);
    },
    sleepImpl: async () => {},
    onError: (index, message) => onError.push([index, message]),
  });
  controller.setTracks(makeTracks(), 4);
  await waitFor(() => instances.length === 1);
  assert.equal(controller.loading.has(4), true);
  assert.equal(controller.select(2), 2);
  await waitFor(() => instances[0].destroyed === 1);
  await waitFor(() => video.textTracks.length === 1 && video.textTracks[0].mode === 'showing');
  assert.equal(controller.selected, 2);
  assert.equal(controller.errors.size, 0);
  assert.deepEqual(onError, []);
  assert.equal(controller.loading.size, 0);
  assert.equal(video.textTracks[0].cues.length, 2);
  controller.destroy();
});

test('destroy swallows rejecting async renderer teardown', async () => {
  const video = new FakeVideo();
  let destroyed = 0;
  const controller = new TrackController(video, {
    loadAssRenderer: async () => ({
      offsetMs: 0,
      timeOffset: 0,
      setOffset() {},
      async destroy() {
        destroyed += 1;
        throw new Error('late destroy failure');
      },
    }),
    fetchImpl: async () => response(200, '[Script Info]'),
    sleepImpl: async () => {},
  });
  controller.setTracks(makeTracks(), 4);
  await flush();
  controller.destroy();
  assert.equal(destroyed, 1);
  assert.equal(controller.selected, null);
  await tick(5); // rejection must be swallowed, not become an unhandled rejection
  assert.equal(controller.setTracks(makeTracks(), 4), null);
});

test('switching between ASS tracks reuses the live JASSUB renderer via setTrack without reloading fonts', async () => {
  const video = new FakeVideo();
  const loaderCalls = [];
  const swapped = [];
  let destroyed = 0;
  const controller = new TrackController(video, {
    loadAssRenderer: async (params) => {
      loaderCalls.push(params);
      return {
        isActive: true,
        canReuseTrack: true,
        offsetMs: params.offsetMs,
        timeOffset: params.offsetMs ? -params.offsetMs / 1000 : 0,
        async setTrack(subContent, opts) {
          swapped.push({ subContent, opts });
        },
        setOffset(ms) {
          this.offsetMs = ms;
          this.timeOffset = ms ? -ms / 1000 : 0;
        },
        destroy() {
          destroyed += 1;
        },
      };
    },
    fetchImpl: async (url) => {
      if (url.includes('/4')) return response(200, '[Script Info]\nTitle: EN');
      return response(200, '[Script Info]\nTitle: PT-BR');
    },
    sleepImpl: async () => {},
  });
  const tracks = [
    { index: 4, language: 'en', title: 'CR_English', codec: 'ass', url: '/api/v1/watch/subtitles/1/4', raw_url: '/api/v1/watch/subtitles/1/4?format=raw' },
    { index: 5, language: 'pt', title: 'CR_Portuguese', codec: 'ass', url: '/api/v1/watch/subtitles/1/5', raw_url: '/api/v1/watch/subtitles/1/5?format=raw' },
  ];
  controller.setTracks(tracks, 4, { fonts: ['/api/v1/watch/fonts/1/0'] });
  await flush();
  assert.equal(loaderCalls.length, 1);
  assert.equal(destroyed, 0);

  controller.select(5);
  await flush();
  assert.equal(loaderCalls.length, 1, 'must reuse worker instead of recreating JASSUB');
  assert.equal(destroyed, 0, 'active worker must remain alive');
  assert.equal(swapped.length, 1);
  assert.equal(swapped[0].subContent, '[Script Info]\nTitle: PT-BR');
  assert.equal(controller.selected, 5);
  assert.equal(controller.loading.size, 0);
  controller.destroy();
  assert.equal(destroyed, 1);
});
