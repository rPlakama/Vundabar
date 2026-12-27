// Node tests for `web/js/player/ass_renderer.js`: JASSUB 2.5.x option builder +
// AssRenderer ready / error / timeout / offset / destroy lifecycle with an
// injected fake JASSUB module (no real /vendor import, DOM, Worker or WASM).

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  ASS_FALLBACK_FONT_NAME,
  ASS_FALLBACK_FONT_URL,
  ASS_MODERN_WASM_URL,
  ASS_MODERN_WASM_WORKER_URL,
  ASS_MODULE_URL,
  ASS_READY_TIMEOUT_MS,
  ASS_WASM_URL,
  ASS_WASM_WORKER_URL,
  ASS_WORKER_URL,
  AssRenderer,
  buildJassubOptions,
  computeAssTimeOffset,
  normalizeFontUrls,
} from '../../web/js/player/ass_renderer.js';

function tick(ms = 0) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function waitFor(predicate, { timeoutMs = 500, intervalMs = 2 } = {}) {
  const started = Date.now();
  while (!predicate()) {
    if (Date.now() - started > timeoutMs) throw new Error('waitFor timed out');
    await tick(intervalMs);
  }
}

function fakeVideo(overrides = {}) {
  return { currentTime: 12.5, paused: true, playbackRate: 1.5, ...overrides };
}

function makeFakeJassub({
  ready = 'resolve',
  ctorThrows = false,
  destroyRejects = false,
  withSetCurrentTime = false,
  setCurrentTimeRejects = false,
  lastDemandTime = { expectedDisplayTime: 12, width: 1920, height: 1080, mediaTime: 10 },
  onConstruct = null,
} = {}) {
  const instances = [];
  class FakeJassub {
    constructor(options) {
      if (onConstruct) onConstruct(this, options);
      if (ctorThrows) throw new Error('worker failed to start: /vendor/jassub-worker.js');
      this.options = options;
      this.timeOffset = options.timeOffset ?? 0;
      this._lastDemandTime = lastDemandTime;
      this.destroyed = 0;
      this.manualRenderCalls = [];
      this.setCurrentTimeCalls = [];
      this.ready = new Promise((resolve, reject) => {
        this._resolveReady = resolve;
        this._rejectReady = reject;
      });
      if (ready === 'resolve') queueMicrotask(() => this._resolveReady(this));
      if (ready === 'reject') queueMicrotask(() => this._rejectReady(new Error('wasm failed for /vendor/jassub-worker.wasm')));
      if (withSetCurrentTime) {
        this.setCurrentTime = (...args) => {
          this.setCurrentTimeCalls.push(args);
          if (setCurrentTimeRejects) return Promise.reject(new Error('renderer busy'));
          return Promise.resolve();
        };
      }
      instances.push(this);
    }

    manualRender(data, repaint) {
      this.manualRenderCalls.push({ data, repaint });
      return Promise.resolve();
    }

    async destroy() {
      this.destroyed += 1;
      if (destroyRejects) throw new Error('worker release failed');
    }
  }
  return { FakeJassub, instances, module: { default: FakeJassub } };
}

test('ASS vendor asset constants match the pinned /vendor layout', () => {
  assert.equal(ASS_MODULE_URL, '/vendor/jassub.es.js');
  assert.equal(ASS_WORKER_URL, '/vendor/jassub-worker.js');
  assert.equal(ASS_WASM_URL, '/vendor/jassub-worker.wasm');
  assert.equal(ASS_MODERN_WASM_URL, '/vendor/jassub-worker-modern.wasm');
  assert.equal(ASS_WASM_WORKER_URL, '/vendor/jassub-worker-legacy.js');
  assert.equal(ASS_MODERN_WASM_WORKER_URL, '/vendor/jassub-worker-modern.js');
  assert.equal(ASS_FALLBACK_FONT_URL, '/vendor/default.woff2');
  assert.equal(ASS_FALLBACK_FONT_NAME, 'liberation sans');
  assert.equal(ASS_READY_TIMEOUT_MS, 20_000);
});

test('normalizeFontUrls keeps only same-origin relative font paths and accepts DTO objects', () => {
  const urls = normalizeFontUrls([
    '/api/v1/watch/fonts/9/0',
    { url: '/api/v1/watch/fonts/9/1' },
    ' /api/v1/watch/fonts/9/2 ',
    '/api/v1/watch/fonts/9/0',
    'https://evil.example/font.woff2',
    'http://evil.example/font.woff2',
    '//evil.example/font.woff2',
    'javascript:alert(1)',
    'data:font/woff2;base64,AA',
    'fonts/relative.woff2',
    '/api/v1/watch/fonts/9/../secret',
    '/api/v1/watch/fonts/9/0?x="bad"',
    { url: 42 },
    null,
  ]);
  assert.deepEqual(urls, ['/api/v1/watch/fonts/9/0', '/api/v1/watch/fonts/9/1', '/api/v1/watch/fonts/9/2']);
  assert.deepEqual(normalizeFontUrls(null), []);
  assert.deepEqual(normalizeFontUrls('nope'), []);
});

test('buildJassubOptions returns exactly the JASSUB 2.x option set with the negated timeOffset', () => {
  const video = fakeVideo();
  const options = buildJassubOptions({
    video,
    subContent: '[Script Info]\nTitle: Test',
    fontUrls: ['/api/v1/watch/fonts/9/0', { url: '/api/v1/watch/fonts/9/1' }, 'https://evil.example/x.woff2'],
    offsetMs: 500,
  });
  assert.deepEqual(Object.keys(options).sort(), [
    'availableFonts',
    'debug',
    'defaultFont',
    'fonts',
    'modernWasmUrl',
    'modernWasmWorkerUrl',
    'queryFonts',
    'subContent',
    'timeOffset',
    'video',
    'wasmUrl',
    'wasmWorkerUrl',
    'workerUrl',
  ]);
  assert.equal(options.video, video);
  assert.equal(options.subContent, '[Script Info]\nTitle: Test');
  assert.equal(options.workerUrl, '/vendor/jassub-worker.js');
  assert.equal(options.wasmUrl, '/vendor/jassub-worker.wasm');
  assert.equal(options.modernWasmUrl, '/vendor/jassub-worker-modern.wasm');
  assert.equal(options.wasmWorkerUrl, '/vendor/jassub-worker-legacy.js');
  assert.equal(options.modernWasmWorkerUrl, '/vendor/jassub-worker-modern.js');
  assert.deepEqual(options.availableFonts, { 'liberation sans': '/vendor/default.woff2' });
  assert.equal(options.defaultFont, 'liberation sans');
  assert.equal(options.queryFonts, false);
  assert.equal(options.debug, false);
  assert.deepEqual(options.fonts, ['/api/v1/watch/fonts/9/0', '/api/v1/watch/fonts/9/1', ASS_FALLBACK_FONT_URL]);
  // Positive offset (subtitles later) => NEGATIVE JASSUB timeOffset.
  assert.equal(options.timeOffset, -0.5);
  for (const absent of ['fallbackFont', 'useLocalFonts', 'onDemandRender', 'offscreenRender', 'subUrl']) {
    assert.equal(Object.prototype.hasOwnProperty.call(options, absent), false, `${absent} must not be passed`);
  }
  const negative = buildJassubOptions({ video, subContent: 'x', offsetMs: -250, debug: true });
  assert.equal(negative.timeOffset, 0.25);
  assert.equal(negative.debug, true);
  const zero = buildJassubOptions({ video, subContent: 'x', offsetMs: 0 });
  assert.ok(Object.is(zero.timeOffset, 0), 'zero offset must be +0, not -0');
  assert.equal(buildJassubOptions({ video, subContent: 123 }).subContent, '');
  assert.equal(buildJassubOptions().timeOffset, 0);
});

test('AssRenderer loads via the injected fake module and applies ready + options', async () => {
  const { instances, module } = makeFakeJassub();
  const video = fakeVideo();
  const renderer = new AssRenderer({ loadModule: async () => module });
  assert.equal(renderer.isActive, false);
  const loaded = await renderer.load({
    video,
    subContent: '[Script Info]\nTitle: Anime',
    fontUrls: ['/api/v1/watch/fonts/9/0', 'https://evil.example/x.woff2'],
    offsetMs: 500,
  });
  assert.equal(loaded, renderer);
  assert.equal(renderer.isActive, true);
  assert.equal(instances.length, 1);
  const instance = instances[0];
  assert.equal(instance.options.video, video);
  assert.equal(instance.options.subContent, '[Script Info]\nTitle: Anime');
  assert.equal(instance.options.workerUrl, '/vendor/jassub-worker.js');
  assert.equal(instance.options.wasmUrl, '/vendor/jassub-worker.wasm');
  assert.equal(instance.options.modernWasmUrl, '/vendor/jassub-worker-modern.wasm');
  assert.equal(instance.options.wasmWorkerUrl, '/vendor/jassub-worker-legacy.js');
  assert.equal(instance.options.modernWasmWorkerUrl, '/vendor/jassub-worker-modern.js');
  assert.deepEqual(instance.options.fonts, ['/api/v1/watch/fonts/9/0', ASS_FALLBACK_FONT_URL]);
  assert.equal(instance.options.queryFonts, false);
  assert.equal(instance.options.defaultFont, 'liberation sans');
  assert.equal(instance.timeOffset, -0.5);
  assert.equal(renderer.offsetMs, 500);
  renderer.destroy();
  assert.equal(renderer.isActive, false);
  assert.equal(instance.destroyed, 1);
});

test('ready rejection fails the load, cleans up and does not leak worker error details', async () => {
  const { instances, module } = makeFakeJassub({ ready: 'reject' });
  const renderer = new AssRenderer({ loadModule: async () => module });
  await assert.rejects(
    renderer.load({ video: fakeVideo(), subContent: 'x', offsetMs: 0 }),
    (error) => {
      assert.equal(error.name, 'AssRendererError');
      assert.equal(error.stage, 'ready');
      assert.equal(error.kind, 'ass');
      assert.equal(error.message, 'ASS renderer failed to initialize.');
      assert.ok(!error.message.includes('/vendor/'));
      assert.ok(!error.message.includes('wasm failed'));
      return true;
    },
  );
  assert.equal(instances.length, 1);
  assert.equal(instances[0].destroyed, 1);
  assert.equal(renderer.isActive, false);
});

test('ready timeout rejects with stage=timeout and cleans up the instance', async () => {
  const { instances, module } = makeFakeJassub({ ready: 'pending' });
  const renderer = new AssRenderer({ loadModule: async () => module, readyTimeoutMs: 25 });
  const started = Date.now();
  await assert.rejects(
    renderer.load({ video: fakeVideo(), subContent: 'x', offsetMs: 0 }),
    (error) => {
      assert.equal(error.name, 'AssRendererError');
      assert.equal(error.stage, 'timeout');
      assert.match(error.message, /ready in time/);
      return true;
    },
  );
  assert.ok(Date.now() - started < 1_000);
  assert.equal(instances.length, 1);
  assert.equal(instances[0].destroyed, 1);
  assert.equal(renderer.isActive, false);
});

test('module import failure or missing export fails with stage=module without touching the DOM', async () => {
  const throwing = new AssRenderer({
    loadModule: async () => {
      throw new Error('cannot import /vendor/jassub.es.js');
    },
  });
  await assert.rejects(throwing.load({ video: fakeVideo(), subContent: 'x' }), (error) => {
    assert.equal(error.stage, 'module');
    assert.ok(!error.message.includes('/vendor/'));
    return true;
  });
  assert.equal(throwing.isActive, false);

  const missing = new AssRenderer({ loadModule: async () => ({}) });
  await assert.rejects(missing.load({ video: fakeVideo(), subContent: 'x' }), (error) => {
    assert.equal(error.stage, 'module');
    return true;
  });
  assert.equal(missing.isActive, false);
});

test('constructor failure removes the orphaned .JASSUB canvas inserted after the video', async () => {
  const removed = [];
  const parent = {
    removeChild(node) {
      removed.push(node);
      node.parentNode = null;
    },
  };
  const canvas = { classList: { contains: (name) => name === 'JASSUB' }, parentNode: null };
  const video = { parentNode: parent, nextElementSibling: null, currentTime: 0, paused: true, playbackRate: 1 };
  const { module } = makeFakeJassub({
    ctorThrows: true,
    onConstruct: () => {
      canvas.parentNode = parent;
      video.nextElementSibling = canvas;
    },
  });
  const renderer = new AssRenderer({ loadModule: async () => module });
  await assert.rejects(renderer.load({ video, subContent: 'x' }), (error) => {
    assert.equal(error.stage, 'init');
    assert.equal(error.name, 'AssRendererError');
    return true;
  });
  assert.equal(removed.length, 1);
  assert.equal(removed[0], canvas);
  assert.equal(renderer.isActive, false);
});

test('ready error also removes the .JASSUB canvas on the failure path', async () => {
  const removed = [];
  const parent = {
    removeChild(node) {
      removed.push(node);
      node.parentNode = null;
    },
  };
  const canvas = { classList: { contains: (name) => name === 'JASSUB' }, parentNode: null };
  const video = { parentNode: parent, nextElementSibling: null, currentTime: 0, paused: true, playbackRate: 1 };
  const { module } = makeFakeJassub({
    ready: 'reject',
    onConstruct: () => {
      canvas.parentNode = parent;
      video.nextElementSibling = canvas;
    },
  });
  const renderer = new AssRenderer({ loadModule: async () => module });
  await assert.rejects(renderer.load({ video, subContent: 'x' }));
  assert.equal(removed.length, 1);
  assert.equal(removed[0], canvas);
});

test('setOffset updates JASSUB timeOffset with the right sign and repaints at the current media time', async () => {
  const { instances, module } = makeFakeJassub();
  const video = fakeVideo({ currentTime: 12.5, paused: true, playbackRate: 1.5 });
  const renderer = new AssRenderer({ loadModule: async () => module });
  await renderer.load({ video, subContent: 'x', offsetMs: 0 });
  const instance = instances[0];

  assert.equal(renderer.setOffset(500), -0.5);
  assert.equal(instance.timeOffset, -0.5);
  // load() performs an initial sync repaint; setOffset() triggers the second repaint.
  assert.equal(instance.manualRenderCalls.length, 2);
  assert.equal(instance.manualRenderCalls[1].repaint, true);
  assert.equal(instance.manualRenderCalls[1].data.mediaTime, 12.5);
  assert.equal(instance.manualRenderCalls[1].data.width, 1920);
  assert.equal(instance.manualRenderCalls[1].data.height, 1080);
  assert.equal(instance.manualRenderCalls[1].data.expectedDisplayTime, 12);

  assert.equal(renderer.setOffset(-200), 0.2);
  assert.equal(instance.timeOffset, 0.2);
  assert.equal(instance.manualRenderCalls[2].data.mediaTime, 12.5);
  assert.equal(renderer.offsetMs, -200);

  assert.equal(renderer.setOffset(0), 0);
  assert.ok(Object.is(instance.timeOffset, 0));
  assert.equal(instance.manualRenderCalls.length, 4);

  assert.equal(renderer.setOffset('bad'), 0);
  assert.equal(renderer.offsetMs, 0);
});

test('setOffset uses setCurrentTime when a compatible renderer exposes it (and swallows async errors)', async () => {
  const { instances, module } = makeFakeJassub({ withSetCurrentTime: true, setCurrentTimeRejects: true });
  const video = fakeVideo({ currentTime: 10, paused: true, playbackRate: 2 });
  const renderer = new AssRenderer({ loadModule: async () => module });
  await renderer.load({ video, subContent: 'x', offsetMs: 0 });
  const instance = instances[0];
  assert.equal(renderer.setOffset(500), -0.5);
  assert.equal(instance.timeOffset, -0.5);
  assert.deepEqual(instance.setCurrentTimeCalls, [
    [true, 10, 2],
    [true, 9.5, 2],
  ]);
  assert.equal(instance.manualRenderCalls.length, 0);
  await tick(5); // rejected setCurrentTime promise must be swallowed
  assert.equal(renderer.isActive, true);
});

test('setOffset before load only records the offset and does not throw', () => {
  const renderer = new AssRenderer({ loadModule: async () => ({}) });
  assert.equal(renderer.setOffset(500), -0.5);
  assert.equal(renderer.offsetMs, 500);
  assert.equal(renderer.setOffset(Number.NaN), 0);
  assert.equal(renderer.offsetMs, 0);
});

test('destroy terminates the renderer once, tolerates rejecting async destroy, and allows reloading', async () => {
  const { instances, module } = makeFakeJassub({ destroyRejects: true });
  const video = fakeVideo();
  const renderer = new AssRenderer({ loadModule: async () => module });
  await renderer.load({ video, subContent: 'first', offsetMs: 0 });
  const first = instances[0];
  const beforeDestroyCalls = first.manualRenderCalls.length;
  renderer.destroy();
  assert.equal(renderer.isActive, false);
  assert.equal(first.destroyed, 1);
  renderer.destroy();
  assert.equal(first.destroyed, 1, 'second destroy must be a no-op');
  await tick(5); // rejecting async destroy must be swallowed
  // setOffset after destroy must not touch the old renderer.
  assert.equal(renderer.setOffset(500), -0.5);
  assert.equal(first.timeOffset, 0);
  assert.equal(first.manualRenderCalls.length, beforeDestroyCalls);

  await renderer.load({ video, subContent: 'second', offsetMs: 0 });
  assert.equal(instances.length, 2);
  assert.equal(renderer.isActive, true);
  renderer.destroy();
  assert.equal(instances[1].destroyed, 1);
});

test('destroy during a pending ready rejects the load as aborted and terminates the renderer', async () => {
  const { instances, module } = makeFakeJassub({ ready: 'pending' });
  const renderer = new AssRenderer({ loadModule: async () => module });
  const loading = renderer.load({ video: fakeVideo(), subContent: 'x', offsetMs: 0 });
  await waitFor(() => instances.length === 1);
  renderer.destroy();
  await assert.rejects(loading, (error) => error.name === 'AbortError' && error.stage === 'aborted');
  assert.equal(instances[0].destroyed, 1);
  assert.equal(renderer.isActive, false);
});

test('external abort signal cancels before module import and while waiting for ready', async () => {
  // Pre-aborted: the module is never imported and no JASSUB is constructed.
  let imports = 0;
  const pre = new AbortController();
  pre.abort();
  const blocked = new AssRenderer({
    loadModule: async () => {
      imports += 1;
      return { default: class {} };
    },
  });
  await assert.rejects(blocked.load({ video: fakeVideo(), subContent: 'x', signal: pre.signal }), (error) => {
    assert.equal(error.name, 'AbortError');
    assert.equal(error.stage, 'aborted');
    return true;
  });
  assert.equal(imports, 0);
  assert.equal(blocked.isActive, false);

  // Abort while waiting for ready: destroy runs immediately, no timeout wait.
  const { instances, module } = makeFakeJassub({ ready: 'pending' });
  const controller = new AbortController();
  const renderer = new AssRenderer({ loadModule: async () => module, readyTimeoutMs: 20_000 });
  const loading = renderer.load({ video: fakeVideo(), subContent: 'x', signal: controller.signal });
  await waitFor(() => instances.length === 1);
  controller.abort();
  await assert.rejects(loading, (error) => error.name === 'AbortError' && error.stage === 'aborted');
  assert.equal(instances[0].destroyed, 1);
  assert.equal(renderer.isActive, false);
});

test('supports a _loaded promise fallback for builds/fakes without a public ready promise', async () => {
  const instances = [];
  class LegacyFake {
    constructor(options) {
      this.options = options;
      this.timeOffset = options.timeOffset ?? 0;
      this.destroyed = 0;
      this._loaded = Promise.resolve();
      instances.push(this);
    }

    async destroy() {
      this.destroyed += 1;
    }
  }
  const renderer = new AssRenderer({ loadModule: async () => ({ default: LegacyFake }) });
  await renderer.load({ video: fakeVideo(), subContent: 'x', offsetMs: 0 });
  assert.equal(renderer.isActive, true);
  assert.equal(instances.length, 1);
  renderer.destroy();
  assert.equal(instances[0].destroyed, 1);
});

test('AssRenderer.setTrack swaps script in-place via worker proxy without recreating JASSUB', async () => {
  const { instances, module } = makeFakeJassub({
    onConstruct(inst) {
      inst.setTrackCalls = [];
      inst.renderer = {
        setTrack: async (content) => {
          inst.setTrackCalls.push(content);
        },
      };
    },
  });
  const renderer = new AssRenderer({ loadModule: async () => module });
  await renderer.load({ video: fakeVideo(), subContent: '[Script Info]\nTitle: EN', offsetMs: 200 });
  assert.equal(renderer.canReuseTrack, true);
  assert.equal(instances.length, 1);

  await renderer.setTrack('[Script Info]\nTitle: PT-BR', { offsetMs: 400 });
  assert.equal(instances.length, 1, 'must reuse existing worker instance');
  assert.deepEqual(instances[0].setTrackCalls, ['[Script Info]\nTitle: PT-BR']);
  assert.equal(instances[0].timeOffset, -0.4);
  assert.ok(instances[0].manualRenderCalls.length >= 1, 'must trigger immediate repaint after swap');
  renderer.destroy();
});

test('setTimelineShift compensates HLS keyframe snap independently of user offset and guards unready video dimensions', async () => {
  assert.equal(computeAssTimeOffset(0, -1912), -1.912);
  assert.equal(computeAssTimeOffset(500, -1912), -2.412);
  assert.ok(Object.is(computeAssTimeOffset(0, 0), 0));

  const { instances, module } = makeFakeJassub({ lastDemandTime: null });
  const video = fakeVideo({ currentTime: 95.182, videoWidth: 0, videoHeight: 0 });
  const renderer = new AssRenderer({ loadModule: async () => module });
  await renderer.load({ video, subContent: 'x', offsetMs: 0, timelineShiftMs: -1912 });
  const instance = instances[0];
  assert.equal(instance.timeOffset, -1.912);
  assert.equal(renderer.offsetMs, 0);
  assert.equal(renderer.timelineShiftMs, -1912);
  // Before video dimensions or RVFC metadata arrive, manualRender must not be
  // invoked with 0x0 or CSS layout dimensions.
  assert.equal(instance.manualRenderCalls.length, 0);

  video.videoWidth = 1920;
  video.videoHeight = 1080;
  assert.equal(renderer.setOffset(500), -2.412);
  assert.equal(instance.timeOffset, -2.412);
  assert.equal(instance.manualRenderCalls.length, 1);
  assert.equal(instance.manualRenderCalls[0].data.width, 1920);
  assert.equal(instance.manualRenderCalls[0].data.height, 1080);

  assert.equal(renderer.setTimelineShift(0), -0.5);
  assert.equal(instance.timeOffset, -0.5);
  assert.equal(renderer.offsetMs, 500);
  assert.equal(renderer.timelineShiftMs, 0);
  renderer.destroy();
});
