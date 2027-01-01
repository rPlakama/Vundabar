// Vundabar Web Shell — ASS/SSA subtitle renderer wrapper around JASSUB 2.5.x.
//
// JASSUB (`/vendor/jassub.es.js`, libass WASM + module Web Worker) is lazy-
// loaded only when an `ass`/`ssa` subtitle track is selected. Every runtime
// asset is same-origin under `/vendor/` so the strict CSP (`worker-src 'self'`,
// `script-src 'self' 'wasm-unsafe-eval'`, no blob workers, no `new Function`)
// is respected.
//
// JASSUB 2.x API notes (verified against 2.5.39 source):
//   - `new JASSUB(opts)` synchronously inserts a `<canvas class="JASSUB">`
//     after the video and exposes a public `ready` promise (no `ready` event).
//   - `destroy()` is async: it removes the canvas synchronously, then awaits
//     `ready` + releases the worker proxy in a `finally` that terminates the
//     worker. A stalled `ready` can therefore keep `destroy()` pending, so we
//     never await it on the UI/fallback path — we attach a rejection handler.
//   - Timing is `mediaTime + timeOffset` (`_demandRender`) so a positive cue
//     offset (subtitles later) must be passed as a NEGATIVE `timeOffset`:
//     `timeOffset = -offsetMs / 1000`.
//   - 2.x renders on `requestVideoFrameCallback`; after changing `timeOffset`
//     we update it and ask for an immediate repaint (`manualRender` with the
//     last frame metadata) so paused/offset changes show up right away.
//
// `loadModule` is injectable so Node tests can exercise the full ready/error/
// timeout/destroy lifecycle with a fake JASSUB class (no DOM/Worker/WASM).

import { isAbortError } from './subtitle_fetch.js';

export const ASS_WORKER_URL = '/vendor/jassub-worker.js';
export const ASS_WASM_URL = '/vendor/jassub-worker.wasm';
export const ASS_MODERN_WASM_URL = '/vendor/jassub-worker-modern.wasm';
export const ASS_WASM_WORKER_URL = '/vendor/jassub-worker-legacy.js';
export const ASS_MODERN_WASM_WORKER_URL = '/vendor/jassub-worker-modern.js';
export const ASS_FALLBACK_FONT_URL = '/vendor/default.woff2';
export const ASS_FALLBACK_FONT_NAME = 'liberation sans';
export const ASS_MODULE_URL = '/vendor/jassub.es.js';
export const ASS_READY_TIMEOUT_MS = 20_000;

function isSafeSameOriginPath(url) {
  if (typeof url !== 'string') return false;
  const value = url.trim();
  if (!value.startsWith('/') || value.startsWith('//')) return false;
  if (value.includes('\\') || /[\s"'<>`]/.test(value)) return false;
  const segments = value.split('/');
  if (segments.some((segment) => segment === '..' || segment === '.')) return false;
  return true;
}

/**
 * Normalize `PlaybackInfo.fonts` into same-origin relative font URLs.
 * Accepts URL strings or `{ url }` DTO objects; external/absolute URLs and
 * path-traversal segments are dropped.
 */
export function normalizeFontUrls(fontUrls) {
  const list = Array.isArray(fontUrls) ? fontUrls : [];
  const out = [];
  const seen = new Set();
  for (const entry of list) {
    const raw = typeof entry === 'string' ? entry : entry && typeof entry.url === 'string' ? entry.url : '';
    const url = raw.trim();
    if (!url || seen.has(url) || !isSafeSameOriginPath(url)) continue;
    seen.add(url);
    out.push(url);
  }
  return out;
}

/**
 * Compute JASSUB `timeOffset` (seconds) from user cue offset (positive = later)
 * and HLS media timeline shift (`realMovieMs - videoCurrentTimeMs`).
 * JASSUB evaluates `mediaTime + timeOffset`.
 */
export function computeAssTimeOffset(offsetMs = 0, timelineShiftMs = 0) {
  const rawOffset = Number(offsetMs);
  const safeOffset = Number.isFinite(rawOffset) ? rawOffset : 0;
  const rawShift = Number(timelineShiftMs);
  const safeShift = Number.isFinite(rawShift) ? rawShift : 0;
  const net = (safeShift - safeOffset) / 1000;
  return net === 0 ? 0 : net;
}

/** Build the JASSUB 2.x constructor options for an ASS track. Pure helper. */
export function buildJassubOptions({ video, subContent, fontUrls = [], offsetMs = 0, timelineShiftMs = 0, debug = false } = {}) {
  const fonts = normalizeFontUrls(fontUrls);
  if (!fonts.includes(ASS_FALLBACK_FONT_URL)) fonts.push(ASS_FALLBACK_FONT_URL);
  return {
    video,
    subContent: typeof subContent === 'string' ? subContent : '',
    workerUrl: ASS_WORKER_URL,
    wasmUrl: ASS_WASM_URL,
    modernWasmUrl: ASS_MODERN_WASM_URL,
    wasmWorkerUrl: ASS_WASM_WORKER_URL,
    modernWasmWorkerUrl: ASS_MODERN_WASM_WORKER_URL,
    fonts,
    availableFonts: { [ASS_FALLBACK_FONT_NAME]: ASS_FALLBACK_FONT_URL },
    defaultFont: ASS_FALLBACK_FONT_NAME,
    timeOffset: computeAssTimeOffset(offsetMs, timelineShiftMs),
    debug: !!debug,
    // 2.x defaults `queryFonts` to 'local' (local-font permission prompts /
    // console noise); embedded MKV fonts + the fallback font are enough here.
    queryFonts: false,
  };
}

function makeAssError(stage, message) {
  const aborted = stage === 'aborted' || stage === 'destroyed';
  const error = new Error(message);
  error.name = aborted ? 'AbortError' : 'AssRendererError';
  error.kind = aborted ? 'abort' : 'ass';
  error.stage = stage;
  return error;
}

function resolveJassubCtor(mod) {
  if (typeof mod === 'function') return mod;
  if (mod && typeof mod.default === 'function') return mod.default;
  if (mod && typeof mod.JASSUB === 'function') return mod.JASSUB;
  if (mod && mod.default && typeof mod.default.default === 'function') return mod.default.default;
  return null;
}

function resolveTrackSetter(renderer) {
  if (!renderer || typeof renderer !== 'object') return null;
  if (renderer.renderer && typeof renderer.renderer.setTrack === 'function') {
    return (content) => renderer.renderer.setTrack(content);
  }
  if (typeof renderer.setTrack === 'function') {
    return (content) => renderer.setTrack(content);
  }
  return null;
}

function waitForPromise(promise, timeoutMs, signal) {
  return new Promise((resolve, reject) => {
    let settled = false;
    let timer = 0;
    const cleanup = () => {
      if (timer) {
        clearTimeout(timer);
        timer = 0;
      }
      try {
        if (signal && typeof signal.removeEventListener === 'function') {
          signal.removeEventListener('abort', onAbort);
        }
      } catch {
        /* ignore */
      }
    };
    const finish = (fn, value) => {
      if (settled) return;
      settled = true;
      cleanup();
      fn(value);
    };
    const onAbort = () => finish(reject, makeAssError('aborted', 'ASS renderer was cancelled.'));
    if (signal) {
      if (signal.aborted) {
        onAbort();
        return;
      }
      try {
        if (typeof signal.addEventListener === 'function') signal.addEventListener('abort', onAbort, { once: true });
      } catch {
        /* ignore */
      }
    }
    Promise.resolve(promise).then(
      (value) => finish(resolve, value),
      () => finish(reject, makeAssError('error', 'ASS renderer failed to switch track.')),
    );
    timer = setTimeout(
      () => finish(reject, makeAssError('timeout', 'ASS renderer did not switch tracks in time.')),
      Math.max(1, Number(timeoutMs) || ASS_READY_TIMEOUT_MS),
    );
  });
}

let _defaultModulePromise = null;
const _customModulePromises = new WeakMap();

function defaultLoadModule() {
  return import(ASS_MODULE_URL);
}

/**
 * Start (or reuse) loading the JASSUB module so it runs in parallel with
 * fetching the raw ASS document instead of forming a serial waterfall.
 */
export function preloadAssModule(loadModule) {
  if (typeof loadModule === 'function' && loadModule !== defaultLoadModule) {
    const cached = _customModulePromises.get(loadModule);
    if (cached) return cached;
    const pending = Promise.resolve()
      .then(() => loadModule())
      .catch((error) => {
        _customModulePromises.delete(loadModule);
        throw error;
      });
    _customModulePromises.set(loadModule, pending);
    return pending;
  }
  if (!_defaultModulePromise) {
    _defaultModulePromise = defaultLoadModule().catch((error) => {
      _defaultModulePromise = null;
      throw error;
    });
  }
  return _defaultModulePromise;
}

function swallow(result) {
  if (result && typeof result.catch === 'function') {
    try {
      result.catch(() => {});
    } catch {
      /* ignore */
    }
  }
}

/**
 * Resolve when JASSUB reports ready, reject on `ready` rejection, an `error`
 * event (kept for fake/other builds), timeout, or abort. Always clears its
 * timer/listeners so a failed or cancelled load cannot leak.
 */
function waitForReady(renderer, timeoutMs, signal) {
  return new Promise((resolve, reject) => {
    let settled = false;
    let timer = 0;
    const cleanup = () => {
      if (timer) {
        clearTimeout(timer);
        timer = 0;
      }
      try {
        if (renderer && typeof renderer.removeEventListener === 'function') {
          renderer.removeEventListener('ready', onReady);
          renderer.removeEventListener('error', onError);
        }
      } catch {
        /* ignore */
      }
      try {
        if (signal && typeof signal.removeEventListener === 'function') {
          signal.removeEventListener('abort', onAbort);
        }
      } catch {
        /* ignore */
      }
    };
    const finish = (fn, value) => {
      if (settled) return;
      settled = true;
      cleanup();
      fn(value);
    };
    const onReady = () => finish(resolve, undefined);
    const onError = () => finish(reject, makeAssError('error', 'ASS renderer reported an error.'));
    const onAbort = () => finish(reject, makeAssError('aborted', 'ASS renderer was cancelled.'));
    try {
      if (renderer && typeof renderer.addEventListener === 'function') {
        renderer.addEventListener('ready', onReady);
        renderer.addEventListener('error', onError);
      }
    } catch {
      /* ignore */
    }
    try {
      if (signal) {
        if (signal.aborted) {
          onAbort();
          return;
        }
        if (typeof signal.addEventListener === 'function') signal.addEventListener('abort', onAbort, { once: true });
      }
    } catch {
      /* ignore */
    }
    // Primary: JASSUB 2.x public `ready` promise (assigned in the constructor);
    // fallback `_loaded` covers 1.x builds / fakes without a public promise.
    try {
      const ready = renderer && (renderer.ready || renderer._loaded);
      if (ready && typeof ready.then === 'function') {
        ready.then(
          () => finish(resolve, undefined),
          () => finish(reject, makeAssError('error', 'ASS renderer failed to initialize.')),
        );
      }
    } catch {
      /* ignore */
    }
    timer = setTimeout(
      () => finish(reject, makeAssError('timeout', 'ASS renderer did not become ready in time.')),
      Math.max(1, Number(timeoutMs) || ASS_READY_TIMEOUT_MS),
    );
  });
}

/**
 * Thin lifecycle wrapper around one JASSUB 2.x instance.
 * `load()` lazy-loads the module, constructs JASSUB (which inserts its
 * `canvas.JASSUB` after the video), awaits `ready` with a 20 s timeout and
 * cleans up on failure; `destroy()` terminates the worker and removes the
 * overlay.
 */
export class AssRenderer {
  constructor({ loadModule, readyTimeoutMs = ASS_READY_TIMEOUT_MS } = {}) {
    this._loadModule = typeof loadModule === 'function' ? loadModule : defaultLoadModule;
    const timeout = Number(readyTimeoutMs);
    this._readyTimeoutMs = Number.isFinite(timeout) && timeout > 0 ? timeout : ASS_READY_TIMEOUT_MS;
    this._renderer = null;
    this._video = null;
    this._ready = false;
    this._destroyed = false;
    this._offsetMs = 0;
    this._timelineShiftMs = 0;
    this._waitAbort = null;
    this._loadToken = 0;
  }

  /** True once JASSUB reported ready and `destroy()` has not been called. */
  get isActive() {
    return this._ready && !this._destroyed && !!this._renderer;
  }

  /** True when the live JASSUB worker supports in-place track swapping. */
  get canReuseTrack() {
    return this.isActive && resolveTrackSetter(this._renderer) !== null;
  }

  get offsetMs() {
    return this._offsetMs;
  }

  get timelineShiftMs() {
    return this._timelineShiftMs;
  }

  /**
   * Load an ASS document into a fresh JASSUB instance.
   * @param {{ video?: any, subContent?: string, fontUrls?: any[], offsetMs?: number, timelineShiftMs?: number, debug?: boolean, signal?: AbortSignal }} params
   */
  async load({ video, subContent, fontUrls = [], offsetMs = 0, timelineShiftMs = 0, debug = false, signal } = {}) {
    if (this._renderer || this._ready || this._waitAbort) this.destroy();
    const token = (this._loadToken += 1);
    this._destroyed = false;
    this._ready = false;
    if (signal && signal.aborted) throw makeAssError('aborted', 'ASS renderer was cancelled.');
    const rawOffset = Number(offsetMs);
    const safeOffset = Number.isFinite(rawOffset) ? rawOffset : 0;
    const rawShift = Number(timelineShiftMs);
    const safeShift = Number.isFinite(rawShift) ? Math.round(rawShift) : 0;
    this._offsetMs = safeOffset;
    this._timelineShiftMs = safeShift === 0 ? 0 : safeShift;
    const options = buildJassubOptions({
      video,
      subContent,
      fontUrls,
      offsetMs: safeOffset,
      timelineShiftMs: this._timelineShiftMs,
      debug,
    });

    let Jassub = null;
    try {
      const mod = await preloadAssModule(this._loadModule);
      Jassub = resolveJassubCtor(mod);
      if (typeof Jassub !== 'function') throw new Error('JASSUB export missing');
    } catch {
      this._removeOrphanOverlay(options.video);
      throw makeAssError('module', 'ASS renderer module could not be loaded.');
    }
    if (this._destroyed || token !== this._loadToken || (signal && signal.aborted)) {
      throw makeAssError('aborted', 'ASS renderer was cancelled.');
    }

    let renderer = null;
    try {
      renderer = new Jassub(options);
    } catch {
      // 2.x inserts its canvas before creating the worker; if the constructor
      // throws there is no instance to call destroy() on, so remove the canvas.
      this._removeOrphanOverlay(options.video);
      throw makeAssError('init', 'ASS renderer could not be initialized.');
    }
    this._renderer = renderer;
    this._video = options.video || null;

    const abort = new AbortController();
    this._waitAbort = abort;
    const onExternalAbort = () => {
      try {
        abort.abort();
      } catch {
        /* ignore */
      }
    };
    if (signal && typeof signal.addEventListener === 'function') {
      try {
        signal.addEventListener('abort', onExternalAbort, { once: true });
        if (signal.aborted) onExternalAbort();
      } catch {
        /* ignore */
      }
    }
    let readyFailure = null;
    try {
      await waitForReady(renderer, this._readyTimeoutMs, abort.signal);
    } catch (error) {
      readyFailure = error;
    } finally {
      if (this._waitAbort === abort) this._waitAbort = null;
      try {
        if (signal && typeof signal.removeEventListener === 'function') {
          signal.removeEventListener('abort', onExternalAbort);
        }
      } catch {
        /* ignore */
      }
    }
    if (readyFailure) {
      if (token !== this._loadToken) throw makeAssError('aborted', 'ASS renderer was cancelled.');
      this.destroy();
      if (isAbortError(readyFailure)) throw makeAssError('aborted', 'ASS renderer was cancelled.');
      const stage = readyFailure && readyFailure.stage === 'timeout' ? 'timeout' : 'ready';
      throw makeAssError(
        stage,
        stage === 'timeout' ? 'ASS renderer did not become ready in time.' : 'ASS renderer failed to initialize.',
      );
    }
    if (this._destroyed || token !== this._loadToken || (signal && signal.aborted)) {
      if (token === this._loadToken) {
        this.destroy();
      }
      throw makeAssError('aborted', 'ASS renderer was cancelled.');
    }
    this._ready = true;
    this.syncToMedia();
    return this;
  }

  /**
   * Synchronize the JASSUB canvas immediately to the video's current playback
   * timestamp and offset so newly applied/switched tracks match the content
   * even while paused or before the next `requestVideoFrameCallback`.
   */
  syncToMedia() {
    const renderer = this._renderer;
    if (!renderer) return false;
    const timeOffset = computeAssTimeOffset(this._offsetMs, this._timelineShiftMs);
    try {
      renderer.timeOffset = timeOffset;
    } catch {
      /* ignore */
    }
    const video = this._video;
    const current = Number(video && video.currentTime);
    const time = Number.isFinite(current) && current >= 0 ? current : 0;
    const paused = !!(video && video.paused);
    const rate = Number(video && video.playbackRate);
    try {
      // 1.x / compatible builds: push a time update immediately.
      if (typeof renderer.setCurrentTime === 'function') {
        swallow(renderer.setCurrentTime(paused, time + timeOffset, Number.isFinite(rate) && rate > 0 ? rate : 1));
        return true;
      }
      // 2.x: force an immediate repaint once frame dimensions are known.
      if (typeof renderer.manualRender === 'function') {
        const last = renderer._lastDemandTime && typeof renderer._lastDemandTime === 'object' ? renderer._lastDemandTime : null;
        const width =
          (last && Number(last.width) > 0 && Number(last.width)) ||
          (video && Number(video.videoWidth) > 0 && Number(video.videoWidth)) ||
          0;
        const height =
          (last && Number(last.height) > 0 && Number(last.height)) ||
          (video && Number(video.videoHeight) > 0 && Number(video.videoHeight)) ||
          0;
        if (!last && (width <= 0 || height <= 0)) return false;
        const frameData = last ? { ...last, mediaTime: time } : { mediaTime: time, width, height };
        if (width > 0 && !frameData.width) frameData.width = width;
        if (height > 0 && !frameData.height) frameData.height = height;
        swallow(renderer.manualRender(frameData, true));
        return true;
      }
    } catch {
      /* ignore: offset is still updated for the next frame */
    }
    return false;
  }

  /**
   * Swap the ASS script inside the already-running JASSUB worker without
   * tearing down WASM or re-fetching embedded MKV fonts.
   */
  async setTrack(subContent, { offsetMs, timelineShiftMs, signal } = {}) {
    if (!this.isActive || !this._renderer) {
      throw makeAssError('init', 'ASS renderer is not active.');
    }
    const setter = resolveTrackSetter(this._renderer);
    if (!setter) {
      throw makeAssError('unsupported', 'ASS renderer does not support in-place track switching.');
    }
    if (signal && signal.aborted) throw makeAssError('aborted', 'ASS renderer was cancelled.');
    const token = this._loadToken;
    const text = typeof subContent === 'string' ? subContent : '';
    await waitForPromise(setter(text), this._readyTimeoutMs, signal);
    if (this._destroyed || token !== this._loadToken || (signal && signal.aborted)) {
      throw makeAssError('aborted', 'ASS renderer was cancelled.');
    }
    if (timelineShiftMs !== undefined) {
      const rawShift = Number(timelineShiftMs);
      const safeShift = Number.isFinite(rawShift) ? Math.round(rawShift) : 0;
      this._timelineShiftMs = safeShift === 0 ? 0 : safeShift;
    }
    this.setOffset(offsetMs !== undefined ? offsetMs : this._offsetMs);
    return this;
  }

  /**
   * Update the timing offset (positive = subtitles later). JASSUB expects a
   * negated `timeOffset`; after updating it we request an immediate repaint at
   * the current media time so the new offset is visible while paused too.
   * @returns {number} the JASSUB `timeOffset` in seconds
   */
  setOffset(offsetMs) {
    const raw = Number(offsetMs);
    const safe = Number.isFinite(raw) ? raw : 0;
    this._offsetMs = safe;
    this.syncToMedia();
    return computeAssTimeOffset(this._offsetMs, this._timelineShiftMs);
  }

  /**
   * Update the HLS media timeline shift (`realMovieMs - videoCurrentTimeMs`)
   * without altering the user-configured subtitle offset.
   * @returns {number} the JASSUB `timeOffset` in seconds
   */
  setTimelineShift(shiftMs) {
    const raw = Number(shiftMs);
    const safe = Number.isFinite(raw) ? Math.round(raw) : 0;
    this._timelineShiftMs = safe === 0 ? 0 : safe;
    this.syncToMedia();
    return computeAssTimeOffset(this._offsetMs, this._timelineShiftMs);
  }

  /** Terminate the worker, remove listeners/canvas and drop references. */
  destroy() {
    const video = this._video;
    this._loadToken += 1;
    this._destroyed = true;
    this._ready = false;
    const abort = this._waitAbort;
    this._waitAbort = null;
    if (abort) {
      try {
        abort.abort();
      } catch {
        /* ignore */
      }
    }
    const renderer = this._renderer;
    this._renderer = null;
    this._video = null;
    if (renderer && typeof renderer.destroy === 'function') {
      try {
        // 2.x destroy() is async (canvas removal is synchronous, worker
        // termination awaits `ready`); never await it here so a stalled ready
        // cannot block track switching/fallback. Swallow async rejections.
        swallow(renderer.destroy());
      } catch {
        /* destroy must never throw */
      }
    }
    this._removeOrphanOverlay(video);
  }

  /**
   * Remove a `.JASSUB` canvas/wrapper that JASSUB inserted after the video
   * when the constructor threw before returning an instance (or destroy
   * failed). Only used around construction / teardown; never while a newer
   * renderer might own the sibling canvas.
   */
  _removeOrphanOverlay(video) {
    try {
      const parent = video && video.parentNode;
      if (!parent) return;
      const next = video.nextElementSibling;
      if (next && next.classList && typeof next.classList.contains === 'function' && next.classList.contains('JASSUB')) {
        parent.removeChild(next);
      }
    } catch {
      /* no DOM / unexpected element: best effort cleanup */
    }
  }
}

export default AssRenderer;
