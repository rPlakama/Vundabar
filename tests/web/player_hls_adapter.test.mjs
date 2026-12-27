// Node tests for the hls.js adapter (`web/js/player/hls_adapter.js`).
//
// The adapter is exercised through an injected fake hls.js module: config,
// error classification, the single `recoverMediaError()` attempt, fatal error
// reporting and teardown, without any DOM, network or `/vendor/hls.mjs` load.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  HlsJsAdapter,
  abortError,
  buildHlsConfig,
  classifyHlsError,
  computeInitPtsShiftMs,
  hlsErrorStatus,
  isAbortName,
  playbackErrorFromHls,
} from '../../web/js/player/hls_adapter.js';
import { classifyPlaybackFailure } from '../../web/js/player/player_recovery.js';

function createFakeHlsModule({ supported = true } = {}) {
  const instances = [];
  class FakeHls {
    constructor(config) {
      this.config = config;
      this.listeners = new Map();
      this.attached = null;
      this.loadedUrl = null;
      this.destroyed = false;
      this.recoverCalls = 0;
      this.offCalls = 0;
      instances.push(this);
    }

    static isSupported() {
      return supported;
    }

    on(event, fn) {
      if (!this.listeners.has(event)) this.listeners.set(event, new Set());
      this.listeners.get(event).add(fn);
    }

    off(event, fn) {
      this.offCalls += 1;
      const set = this.listeners.get(event);
      if (set) set.delete(fn);
    }

    attachMedia(video) {
      this.attached = video;
    }

    loadSource(url) {
      this.loadedUrl = url;
    }

    recoverMediaError() {
      this.recoverCalls += 1;
    }

    destroy() {
      this.destroyed = true;
    }

    emit(event, data) {
      for (const fn of [...(this.listeners.get(event) || [])]) fn(event, data);
    }

    listenerCount(event) {
      return (this.listeners.get(event) || new Set()).size;
    }
  }
  return {
    default: FakeHls,
    Hls: FakeHls,
    Events: { ERROR: 'hlsError', FRAG_BUFFERED: 'hlsFragBuffered', INIT_PTS_FOUND: 'hlsInitPtsFound' },
    instances,
  };
}

function fakeVideo() {
  return {
    currentTime: 12,
    paused: false,
    calls: [],
    play() {
      this.calls.push('play');
      return Promise.resolve();
    },
    pause() {
      this.calls.push('pause');
    },
  };
}

function fatalNetwork(status, details = 'fragLoadError') {
  return {
    type: 'networkError',
    details,
    fatal: true,
    response: { code: status, text: 'error' },
    networkDetails: status ? { status } : null,
  };
}

function makeAdapter(options = {}) {
  const module = options.module || createFakeHlsModule();
  const errors = [];
  const video = fakeVideo();
  const adapter = new HlsJsAdapter({
    video,
    onError: (error) => errors.push(error),
    loadModule: async () => module,
    ...options.adapter,
  });
  return { adapter, module, errors, video };
}

// --- buildHlsConfig ---------------------------------------------------------

test('buildHlsConfig disables blob workers, sets startPosition and tolerant fetch policies', () => {
  const config = buildHlsConfig({ startSec: 42.5 });
  assert.equal(config.enableWorker, false);
  assert.equal(config.autoStartLoad, true);
  assert.equal(config.startPosition, 42.5);
  assert.equal(config.lowLatencyMode, false);
  assert.equal(config.maxBufferLength, 30);
  assert.equal(config.maxMaxBufferLength, 60);
  assert.equal(config.backBufferLength, 30);
  assert.equal(config.maxBufferSize, 60 * 1000 * 1000);
  assert.equal(config.workerPath, undefined);
  assert.equal(config.workerUrl, undefined);

  // Server may hold init/segment requests for ~15 s while FFmpeg warms up.
  const frag = config.fragLoadPolicy.default;
  assert.ok(frag.maxTimeToFirstByteMs >= 20_000, 'frag first-byte timeout must exceed the 15 s server wait');
  assert.ok(frag.maxLoadTimeMs >= 60_000);
  assert.ok(frag.errorRetry.maxNumRetry >= 8);
  assert.equal(frag.errorRetry.retryDelayMs, 400);
  assert.ok(frag.errorRetry.maxRetryDelayMs <= 4000);
  assert.equal(frag.errorRetry.backoff, 'linear');
  assert.ok(frag.timeoutRetry.maxNumRetry >= 1);

  // Manifest/playlist responses are immediate, but a typed 503 while a
  // transcode slot is acquired is retried too.
  for (const key of ['manifestLoadPolicy', 'playlistLoadPolicy']) {
    const policy = config[key].default;
    assert.ok(policy.maxTimeToFirstByteMs >= 20_000, `${key} first-byte timeout`);
    assert.ok(policy.errorRetry.maxNumRetry >= 2, `${key} error retries`);
    assert.equal(policy.errorRetry.retryDelayMs, 400);
  }

  assert.equal(buildHlsConfig({ startSec: -5 }).startPosition, 0);
  assert.equal(buildHlsConfig().startPosition, 0);
  assert.equal(buildHlsConfig({ startSec: Number.NaN }).startPosition, 0);
});

// --- classifyHlsError -------------------------------------------------------

test('non-fatal errors are ignored (hls.js handles its own retry/penalty)', () => {
  const verdict = classifyHlsError({ type: 'networkError', details: 'fragLoadError', fatal: false, response: { code: 503 } });
  assert.equal(verdict.action, 'ignore');
  assert.equal(verdict.fatal, false);
  assert.equal(verdict.status, 503);
  assert.equal(classifyHlsError({ type: 'networkError', details: 'fragLoadTimeOut', fatal: false }).kind, 'timeout');
  assert.equal(classifyHlsError(null).action, 'ignore');
});

test('fatal network errors map HTTP status to session/auth/network/server/http classes', () => {
  const expired = classifyHlsError(fatalNetwork(404));
  assert.equal(expired.action, 'error');
  assert.equal(expired.kind, 'session');
  assert.equal(expired.status, 404);

  // `networkDetails.status` is used when `response.code` is missing/zero.
  const expiredFromResponse = classifyHlsError({
    type: 'networkError',
    details: 'fragLoadError',
    fatal: true,
    response: { code: 0 },
    networkDetails: { status: 404 },
  });
  assert.equal(expiredFromResponse.kind, 'session');
  assert.equal(expiredFromResponse.status, 404);

  for (const status of [401, 403]) {
    const auth = classifyHlsError(fatalNetwork(status));
    assert.equal(auth.kind, 'auth');
    assert.equal(auth.status, status);
  }

  const capacity = classifyHlsError(fatalNetwork(503));
  assert.equal(capacity.kind, 'network');
  assert.equal(capacity.status, 503);

  const server = classifyHlsError(fatalNetwork(500));
  assert.equal(server.kind, 'server');
  assert.equal(server.status, 500);

  const http = classifyHlsError(fatalNetwork(422));
  assert.equal(http.kind, 'http');
  assert.equal(http.status, 422);

  const offline = classifyHlsError({ type: 'networkError', details: 'fragLoadError', fatal: true, response: { code: 0 } });
  assert.equal(offline.kind, 'network');
  assert.equal(offline.status, 0);
});

test('fatal timeouts, media errors and unsupported codecs are classified', () => {
  const timeout = classifyHlsError({ type: 'networkError', details: 'fragLoadTimeOut', fatal: true });
  assert.equal(timeout.kind, 'timeout');
  assert.equal(classifyHlsError({ type: 'networkError', details: 'manifestLoadTimeOut', fatal: true }).kind, 'timeout');

  const media = classifyHlsError({ type: 'mediaError', details: 'bufferAppendError', fatal: true });
  assert.equal(media.action, 'recover-media');
  assert.equal(media.kind, 'media');

  const unsupported = classifyHlsError({ type: 'mediaError', details: 'bufferIncompatibleCodecsError', fatal: true });
  assert.equal(unsupported.action, 'error');
  assert.equal(unsupported.kind, 'unsupported');

  const attach = classifyHlsError({ type: 'otherError', details: 'attachMediaError', fatal: true });
  assert.equal(attach.action, 'error');
  assert.equal(attach.kind, 'unsupported');

  const parse = classifyHlsError({ type: 'otherError', details: 'manifestParsingError', fatal: true });
  assert.equal(parse.action, 'error');
  assert.equal(parse.kind, 'media');

  const internal = classifyHlsError({ type: 'otherError', details: 'internalException', fatal: true });
  assert.equal(internal.kind, 'server');
});

test('hlsErrorStatus reads response.code, response.status and networkDetails.status', () => {
  assert.equal(hlsErrorStatus({ response: { code: 404 } }), 404);
  assert.equal(hlsErrorStatus({ response: { status: 403 } }), 403);
  assert.equal(hlsErrorStatus({ networkDetails: { status: 502 } }), 502);
  assert.equal(hlsErrorStatus({ response: { code: 0 }, networkDetails: { status: 404 } }), 404);
  assert.equal(hlsErrorStatus({}), 0);
  assert.equal(hlsErrorStatus(null), 0);
});

test('playbackErrorFromHls preserves session/auth/network details for the recovery policy', () => {
  const expired = playbackErrorFromHls(fatalNetwork(404));
  assert.equal(expired.kind, 'session');
  assert.equal(expired.status, 404);
  assert.deepEqual(expired.details, { state: 'expired' });
  assert.equal(classifyPlaybackFailure(expired), 'session');

  const auth = playbackErrorFromHls(fatalNetwork(401));
  assert.equal(classifyPlaybackFailure(auth), 'auth');

  const capacity = playbackErrorFromHls(fatalNetwork(503));
  assert.equal(classifyPlaybackFailure(capacity), 'network');

  const timeout = playbackErrorFromHls({ type: 'networkError', details: 'fragLoadTimeOut', fatal: true });
  assert.equal(classifyPlaybackFailure(timeout), 'timeout');

  const media = playbackErrorFromHls({ type: 'mediaError', details: 'bufferAppendError', fatal: true });
  assert.equal(classifyPlaybackFailure(media), 'media');

  const unsupported = playbackErrorFromHls({ type: 'mediaError', details: 'bufferIncompatibleCodecsError', fatal: true });
  assert.equal(classifyPlaybackFailure(unsupported), 'unsupported');
});

test('abort helpers are stable', () => {
  const error = abortError();
  assert.equal(error.name, 'AbortError');
  assert.equal(isAbortName(error), true);
  assert.equal(isAbortName({ code: 20 }), true);
  assert.equal(isAbortName({ code: 'aborted' }), true);
  assert.equal(isAbortName({ name: 'NotAllowedError' }), false);
  assert.equal(isAbortName(null), false);
});

// --- HlsJsAdapter -----------------------------------------------------------

test('load() lazily imports hls.js, attaches the video and starts at the resume position', async () => {
  const { adapter, module, video, errors } = makeAdapter();
  let imports = 0;
  adapter._loadModule = async () => {
    imports += 1;
    return module;
  };
  await adapter.load('/api/v1/watch/stream/hls/s1/stream.m3u8', 42);
  assert.equal(imports, 1);
  const hls = module.instances[0];
  assert.equal(hls.config.enableWorker, false);
  assert.equal(hls.config.startPosition, 42);
  assert.equal(hls.attached, video);
  assert.equal(hls.loadedUrl, '/api/v1/watch/stream/hls/s1/stream.m3u8');
  assert.equal(hls.listenerCount('hlsError'), 1);
  assert.equal(adapter.isClosed, false);
  assert.equal(errors.length, 0);
});

test('load() accepts an injected hls module without importing /vendor/hls.mjs', async () => {
  const module = createFakeHlsModule();
  const adapter = new HlsJsAdapter({ video: fakeVideo(), hlsModule: module });
  await adapter.load('/s/stream.m3u8', 0);
  assert.equal(module.instances.length, 1);
  assert.equal(module.instances[0].config.startPosition, 0);
  assert.equal(adapter.isClosed, false);
});

test('load() rejects with a typed unsupported error when hls.js is not supported', async () => {
  const module = createFakeHlsModule({ supported: false });
  const adapter = new HlsJsAdapter({ video: fakeVideo(), loadModule: async () => module });
  await assert.rejects(
    () => adapter.load('/s/stream.m3u8', 0),
    (error) => error.kind === 'unsupported' && error.name === 'Error',
  );
  assert.equal(module.instances.length, 0);
  assert.equal(adapter.isClosed, true);
});

test('load() rejects with a typed network error when the module cannot be imported', async () => {
  const adapter = new HlsJsAdapter({
    video: fakeVideo(),
    loadModule: async () => {
      throw new Error('chunk load failed');
    },
  });
  await assert.rejects(() => adapter.load('/s/stream.m3u8', 0), (error) => error.kind === 'network');
  assert.equal(adapter.isClosed, true);
});

test('non-fatal HLS errors are counted and never reported', async () => {
  const { adapter, module, errors } = makeAdapter();
  await adapter.load('/s/stream.m3u8', 0);
  const hls = module.instances[0];
  hls.emit('hlsError', { type: 'networkError', details: 'fragLoadError', fatal: false, response: { code: 503 } });
  hls.emit('hlsError', { type: 'mediaError', details: 'bufferAppendError', fatal: false });
  assert.equal(errors.length, 0);
  assert.equal(adapter.isClosed, false);
  assert.equal(adapter._nonFatalErrors, 2);
  assert.equal(adapter._mediaRecoveries, 0);
});

test('fatal 404 reports an expired-session error and never touches currentTime', async () => {
  const { adapter, module, video, errors } = makeAdapter();
  await adapter.load('/s/stream.m3u8', 0);
  module.instances[0].emit('hlsError', fatalNetwork(404));
  assert.equal(errors.length, 1);
  assert.equal(errors[0].kind, 'session');
  assert.equal(errors[0].status, 404);
  assert.deepEqual(errors[0].details, { state: 'expired' });
  assert.equal(adapter.isClosed, true);
  assert.equal(video.currentTime, 12);
  assert.deepEqual(video.calls, []);
  // A second fatal event after closing is ignored.
  module.instances[0].emit('hlsError', fatalNetwork(404));
  assert.equal(errors.length, 1);
});

test('fatal 401/403, 503 and timeouts report auth, network and timeout errors', async () => {
  for (const [data, kind, status] of [
    [fatalNetwork(401), 'auth', 401],
    [fatalNetwork(403), 'auth', 403],
    [fatalNetwork(503), 'network', 503],
    [{ type: 'networkError', details: 'fragLoadTimeOut', fatal: true }, 'timeout', 0],
  ]) {
    const { adapter, module, errors } = makeAdapter();
    await adapter.load('/s/stream.m3u8', 0);
    module.instances[0].emit('hlsError', data);
    assert.equal(errors.length, 1);
    assert.equal(errors[0].kind, kind);
    assert.equal(errors[0].status, status);
    assert.equal(adapter.isClosed, true);
  }
});

test('fatal media errors call recoverMediaError() once, then report a media failure', async () => {
  const { adapter, module, video, errors } = makeAdapter();
  await adapter.load('/s/stream.m3u8', 0);
  const hls = module.instances[0];
  const mediaError = { type: 'mediaError', details: 'bufferAppendError', fatal: true };

  hls.emit('hlsError', mediaError);
  assert.equal(hls.recoverCalls, 1, 'first fatal media error attempts hls.recoverMediaError()');
  assert.equal(errors.length, 0);
  assert.equal(adapter.isClosed, false);
  assert.equal(adapter.isRecovering, true);
  assert.equal(adapter._mediaRecoveries, 1);
  assert.equal(video.currentTime, 12);
  assert.deepEqual(video.calls, []);

  hls.emit('hlsError', mediaError);
  assert.equal(hls.recoverCalls, 1, 'only one recovery attempt per source');
  assert.equal(errors.length, 1);
  assert.equal(errors[0].kind, 'media');
  assert.equal(adapter.isClosed, true);
});

test('a successful media recovery ends on the next buffered fragment', async () => {
  const { adapter, module, errors } = makeAdapter();
  await adapter.load('/s/stream.m3u8', 0);
  const hls = module.instances[0];
  hls.emit('hlsError', { type: 'mediaError', details: 'bufferAppendError', fatal: true });
  assert.equal(adapter.isRecovering, true);
  hls.emit('hlsFragBuffered', {});
  assert.equal(adapter.isRecovering, false);
  assert.equal(errors.length, 0);
  // A later fatal media error still has a fresh recovery available? No: only
  // one `recoverMediaError()` per adapter, but a second fatal reports.
  hls.emit('hlsError', { type: 'mediaError', details: 'bufferAppendError', fatal: true });
  assert.equal(hls.recoverCalls, 1);
  assert.equal(errors.length, 1);
  assert.equal(errors[0].kind, 'media');
});

test('a fatal media error before MANIFEST_PARSED still recovers once then reports', async () => {
  const { adapter, module, errors } = makeAdapter();
  await adapter.load('/s/stream.m3u8', 0);
  const hls = module.instances[0];
  hls.emit('hlsError', { type: 'mediaError', details: 'mediaSourceRequiresReset', fatal: true });
  assert.equal(hls.recoverCalls, 1);
  assert.equal(errors.length, 0);
  hls.emit('hlsError', { type: 'mediaError', details: 'mediaSourceRequiresReset', fatal: true });
  assert.equal(errors.length, 1);
  assert.equal(errors[0].kind, 'media');
});

test('unsupported codec errors are reported without attempting recoverMediaError()', async () => {
  const { adapter, module, errors } = makeAdapter();
  await adapter.load('/s/stream.m3u8', 0);
  const hls = module.instances[0];
  hls.emit('hlsError', { type: 'mediaError', details: 'bufferIncompatibleCodecsError', fatal: true });
  assert.equal(hls.recoverCalls, 0);
  assert.equal(errors.length, 1);
  assert.equal(errors[0].kind, 'unsupported');
  assert.equal(adapter.isClosed, true);
});

test('a throwing recoverMediaError() falls through to a media failure', async () => {
  const module = createFakeHlsModule();
  const errors = [];
  const adapter = new HlsJsAdapter({ video: fakeVideo(), onError: (e) => errors.push(e), loadModule: async () => module });
  await adapter.load('/s/stream.m3u8', 0);
  const hls = module.instances[0];
  hls.recoverMediaError = () => {
    throw new Error('recover failed');
  };
  hls.emit('hlsError', { type: 'mediaError', details: 'bufferAppendError', fatal: true });
  assert.equal(errors.length, 1);
  assert.equal(errors[0].kind, 'media');
  assert.equal(adapter.isClosed, true);
});

test('destroy() removes listeners, destroys hls.js and silences later errors', async () => {
  const { adapter, module, errors } = makeAdapter();
  await adapter.load('/s/stream.m3u8', 0);
  const hls = module.instances[0];
  adapter.destroy();
  assert.equal(hls.destroyed, true);
  assert.equal(hls.listenerCount('hlsError'), 0);
  assert.equal(adapter.isClosed, true);
  assert.equal(adapter.hls, null);
  hls.emit('hlsError', fatalNetwork(404));
  assert.equal(errors.length, 0);
  adapter.destroy();
  assert.equal(adapter.isClosed, true);
});

test('destroy() during a pending load aborts before constructing hls.js', async () => {
  const module = createFakeHlsModule();
  let release = null;
  const pending = new Promise((resolve) => {
    release = resolve;
  });
  const adapter = new HlsJsAdapter({ video: fakeVideo(), loadModule: () => pending });
  const load = adapter.load('/s/stream.m3u8', 0);
  adapter.destroy();
  release(module);
  await assert.rejects(() => load, (error) => error.name === 'AbortError');
  assert.equal(module.instances.length, 0);
});

test('load() rejects missing playlist URLs and recovers the adapter after a media recovery timer', async () => {
  const adapter = new HlsJsAdapter({ video: fakeVideo(), hlsModule: createFakeHlsModule() });
  await assert.rejects(() => adapter.load('', 0), (error) => error.kind === 'network');
  const { adapter: second, module, errors } = makeAdapter();
  await second.load('/s/stream.m3u8', 0);
  module.instances[0].emit('hlsError', { type: 'mediaError', details: 'bufferAppendError', fatal: true });
  assert.equal(second.isRecovering, true);
  second.destroy();
  assert.equal(second.isRecovering, false);
  assert.equal(errors.length, 0);
});

test('INIT_PTS_FOUND reports main timeline shifts, ignores auxiliary tracks and unsubscribes on destroy', async () => {
  assert.equal(computeInitPtsShiftMs({ id: 'main', initPTS: -30592, timescale: 16000 }), -1912);
  assert.equal(computeInitPtsShiftMs({ id: 'audio', initPTS: -30592, timescale: 16000 }), null);
  assert.equal(computeInitPtsShiftMs({ id: 'main', initPTS: 0, timescale: 90000 }), 0);
  assert.equal(computeInitPtsShiftMs({ id: 'main', initPTS: 100, timescale: 0 }), null);

  const shifts = [];
  const { adapter, module } = makeAdapter({
    adapter: { onTimelineShift: (shiftMs) => shifts.push(shiftMs) },
  });
  await adapter.load('/s/stream.m3u8', 90);
  const hls = module.instances[0];
  hls.emit('hlsInitPtsFound', { id: 'main', initPTS: -30592, timescale: 16000 });
  hls.emit('hlsInitPtsFound', { id: 'main', initPTS: -30592, timescale: 16000 });
  hls.emit('hlsInitPtsFound', { id: 'audio', initPTS: 90000, timescale: 90000 });
  hls.emit('hlsInitPtsFound', { id: 'main', initPTS: 0, timescale: 16000 });
  assert.deepEqual(shifts, [-1912, 0]);

  adapter.destroy();
  assert.equal(hls.listenerCount('hlsInitPtsFound'), 0);
  hls.emit('hlsInitPtsFound', { id: 'main', initPTS: -16000, timescale: 16000 });
  assert.deepEqual(shifts, [-1912, 0]);
});
