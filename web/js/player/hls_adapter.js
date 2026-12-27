// Vundabar Web Shell — hls.js adapter for the Watch player.
//
// Wraps the pinned, self-hosted `hls.js` ESM build (`/vendor/hls.mjs`) behind a
// tiny surface `PlaybackEngine` can drive: load the full-timeline VOD playlist
// at the resume timestamp, classify fatal HLS errors into the engine's
// recovery vocabulary, and give a single fatal media error one
// `hls.recoverMediaError()` attempt before escalating.
//
// Hard requirements:
//   - `enableWorker: false`: strict `worker-src 'self'` CSP allows no blob
//     workers, and our segments are already fMP4 so no transmux worker is
//     needed.
//   - `startPosition` starts loading at the resume position on the real VOD
//     timeline; hls.js seeks `<video>` there after the first fragment.
//   - The server can hold `init.mp4` / `seg_*.m4s` requests for ~15 s while
//     FFmpeg warms up and answers typed 503s; the fetch load policies tolerate
//     that and retry 5xx with bounded linear backoff.
//   - Fatal errors are classified from `data.response?.code` /
//     `data.networkDetails?.status`: 404 => expired session, 401/403 => auth,
//     503 => retryable network, `*TimeOut` => timeout, etc. The adapter never
//     mutates `video.currentTime` to "recover"; the engine renegotiates at the
//     exact current position instead.
//
// The pure helpers (`buildHlsConfig`, `classifyHlsError`, ...) are exported for
// Node unit tests. `/vendor/hls.mjs` is only imported lazily inside
// `HlsJsAdapter.load()` and can be injected via `loadModule` for tests.

import { playbackError } from './player_recovery.js';

export const HLS_MODULE_URL = '/vendor/hls.mjs';

/** Buffer limits for full-timeline VOD playback (seconds / bytes). */
export const HLS_BUFFER_CONFIG = Object.freeze({
  maxBufferLength: 30,
  maxMaxBufferLength: 60,
  backBufferLength: 30,
  maxBufferSize: 60 * 1000 * 1000,
});

const FIRST_BYTE_TIMEOUT_MS = 20_000;
const FRAG_LOAD_TIME_MS = 60_000;
const RETRY_DELAY_MS = 400;
const MAX_RETRY_DELAY_MS = 3000;

function retryPolicy(maxNumRetry, { retryDelayMs = RETRY_DELAY_MS, maxRetryDelayMs = MAX_RETRY_DELAY_MS } = {}) {
  return { maxNumRetry, retryDelayMs, maxRetryDelayMs, backoff: 'linear' };
}

function loadPolicy({ maxTimeToFirstByteMs, maxLoadTimeMs, errorRetries, timeoutRetries = 2 }) {
  return {
    default: {
      maxTimeToFirstByteMs,
      maxLoadTimeMs,
      timeoutRetry: retryPolicy(timeoutRetries, { retryDelayMs: 300, maxRetryDelayMs: 2000 }),
      errorRetry: retryPolicy(errorRetries),
    },
  };
}

/**
 * Build the `new Hls(config)` object for a VOD session. `startSec` is the
 * resume timestamp on the real timeline; negative/NaN values fall back to 0.
 */
export function buildHlsConfig({ startSec = 0, ...overrides } = {}) {
  const seconds = Number(startSec);
  const startPosition = Number.isFinite(seconds) && seconds > 0 ? seconds : 0;
  return {
    enableWorker: false,
    autoStartLoad: true,
    startPosition,
    lowLatencyMode: false,
    ...HLS_BUFFER_CONFIG,
    // Manifest/playlist requests return immediately from the server, but can
    // briefly answer 503 while a transcode slot is being acquired.
    manifestLoadPolicy: loadPolicy({ maxTimeToFirstByteMs: FIRST_BYTE_TIMEOUT_MS, maxLoadTimeMs: 30_000, errorRetries: 8 }),
    playlistLoadPolicy: loadPolicy({ maxTimeToFirstByteMs: FIRST_BYTE_TIMEOUT_MS, maxLoadTimeMs: 30_000, errorRetries: 8 }),
    // Segment/init requests may wait up to ~15 s for FFmpeg; retry 5xx with
    // linear backoff until the runner catches up.
    fragLoadPolicy: loadPolicy({ maxTimeToFirstByteMs: FIRST_BYTE_TIMEOUT_MS, maxLoadTimeMs: FRAG_LOAD_TIME_MS, errorRetries: 10 }),
    ...overrides,
  };
}

export function abortError() {
  const error = new Error('aborted');
  error.name = 'AbortError';
  return error;
}

export function isAbortName(error) {
  return !!error && (error.name === 'AbortError' || error.code === 20 || error.code === 'aborted');
}

/** Extract the HTTP status from an hls.js `ErrorData` payload (0 when unknown). */
export function hlsErrorStatus(data) {
  if (!data || typeof data !== 'object') return 0;
  const candidates = [
    data.response && data.response.code,
    data.response && data.response.status,
    data.networkDetails && data.networkDetails.status,
    data.networkDetails && data.networkDetails.code,
  ];
  for (const candidate of candidates) {
    const status = Number(candidate);
    if (Number.isFinite(status) && status > 0) return status;
  }
  return 0;
}

const TIMEOUT_DETAILS = new Set([
  'manifestLoadTimeOut',
  'levelLoadTimeOut',
  'audioTrackLoadTimeOut',
  'subtitleTrackLoadTimeOut',
  'fragLoadTimeOut',
  'keyLoadTimeOut',
  'assetListLoadTimeout',
]);

const UNSUPPORTED_DETAILS = new Set([
  'manifestIncompatibleCodecsError',
  'bufferIncompatibleCodecsError',
  'bufferAddCodecError',
  'attachMediaError',
]);

const MEDIA_DETAILS = new Set([
  'manifestParsingError',
  'levelParsingError',
  'levelEmptyError',
  'levelSwitchError',
  'fragParsingError',
  'fragDecryptError',
  'bufferAppendError',
  'bufferAppendingError',
  'bufferAppendNoProgress',
  'bufferFullError',
  'bufferStalledError',
  'remuxAllocError',
  'mediaSourceRequiresReset',
]);

const ERROR_MESSAGES = {
  session: 'The playback session expired.',
  auth: 'Your session no longer has access to this title.',
  network: 'The connection to the server was interrupted.',
  timeout: 'The server took too long to respond.',
  server: 'The server could not serve this stream.',
  http: 'The playback request was rejected by the server.',
  media: 'This video could not be decoded by your browser.',
  unsupported: 'This stream is not supported by your browser.',
  unknown: 'Playback failed.',
};

function verdict(action, kind, data, status) {
  return {
    action,
    kind,
    fatal: !!(data && data.fatal),
    status,
    type: String((data && data.type) || ''),
    details: String((data && data.details) || ''),
  };
}

/**
 * Classify an hls.js `Hls.Events.ERROR` payload.
 * @returns {{action: 'ignore'|'recover-media'|'error', kind: string, fatal: boolean, status: number, type: string, details: string}}
 *   - `ignore`: non-fatal; hls.js handles the retry/penalty/level-switch itself.
 *   - `recover-media`: fatal media error; the adapter may try `recoverMediaError()` once.
 *   - `error`: fatal; report through `onError` (never jump `currentTime`).
 */
export function classifyHlsError(data) {
  if (!data || typeof data !== 'object') return verdict('ignore', 'unknown', null, 0);
  const type = String(data.type || '');
  const details = String(data.details || '');
  const status = hlsErrorStatus(data);
  if (!data.fatal) {
    return verdict('ignore', TIMEOUT_DETAILS.has(details) ? 'timeout' : 'transient', data, status);
  }
  if (type === 'mediaError' || type === 'muxError') {
    // Fatal decode/remux errors get one `recoverMediaError()` attempt first;
    // incompatible codecs are reported as unsupported so recovery can escalate
    // to a transcode.
    if (UNSUPPORTED_DETAILS.has(details)) return verdict('error', 'unsupported', data, status);
    return verdict('recover-media', 'media', data, status);
  }
  if (type === 'networkError') {
    if (status === 404) return verdict('error', 'session', data, 404);
    if (status === 401 || status === 403) return verdict('error', 'auth', data, status);
    if (TIMEOUT_DETAILS.has(details)) return verdict('error', 'timeout', data, status);
    if (status === 503) return verdict('error', 'network', data, 503);
    if (status >= 500) return verdict('error', 'server', data, status);
    if (status >= 400) return verdict('error', 'http', data, status);
    return verdict('error', 'network', data, status);
  }
  if (type === 'keySystemError') return verdict('error', 'unsupported', data, status);
  if (UNSUPPORTED_DETAILS.has(details)) return verdict('error', 'unsupported', data, status);
  if (TIMEOUT_DETAILS.has(details)) return verdict('error', 'timeout', data, status);
  if (MEDIA_DETAILS.has(details)) return verdict('error', 'media', data, status);
  // `otherError` (e.g. internal exception) is retried once by the recovery
  // policy as a server-class failure instead of failing immediately.
  return verdict('error', 'server', data, status);
}

function errorFromVerdict(result) {
  const extra = { status: result.status || 0 };
  if (result.kind === 'session') extra.details = { state: 'expired' };
  return playbackError(result.kind, ERROR_MESSAGES[result.kind] || ERROR_MESSAGES.unknown, extra);
}

/** Build the typed engine error for a fatal hls.js error payload. */
export function playbackErrorFromHls(data) {
  return errorFromVerdict(classifyHlsError(data));
}

/**
 * Compute the real-movie-time shift (ms) from an hls.js `INIT_PTS_FOUND`
 * event (`realMovieSec = video.currentTime + initPTS / timescale`). Returns
 * `null` for auxiliary tracks or invalid numbers.
 */
export function computeInitPtsShiftMs(data) {
  if (!data || typeof data !== 'object') return null;
  if (data.id && data.id !== 'main') return null;
  const initPts = Number(data.initPTS);
  const timescale = Number(data.timescale);
  if (!Number.isFinite(initPts) || !Number.isFinite(timescale) || timescale <= 0) return null;
  const shiftMs = Math.round((initPts / timescale) * 1000);
  return shiftMs === 0 ? 0 : shiftMs;
}

/**
 * Thin hls.js lifecycle wrapper. `load(playlistUrl, startSec)` attaches the
 * video element and starts the VOD stream; `destroy()` detaches and removes
 * listeners. `onError` receives a typed `playbackError(...)` exactly once for
 * fatal failures.
 */
export class HlsJsAdapter {
  /**
   * @param {{
   *   video: HTMLVideoElement,
   *   onError?: (error: Error) => void,
   *   onTimelineShift?: (shiftMs: number) => void,
   *   loadModule?: () => Promise<any>,
   *   hlsModule?: any,
   * }} options
   */
  constructor({ video, onError, onTimelineShift, loadModule, hlsModule } = {}) {
    this.video = video;
    this._onError = typeof onError === 'function' ? onError : () => {};
    this._onTimelineShift = typeof onTimelineShift === 'function' ? onTimelineShift : null;
    this._loadModule = typeof loadModule === 'function' ? loadModule : () => import(HLS_MODULE_URL);
    this._injectedModule = hlsModule || null;
    this.hls = null;
    this._closed = false;
    this._destroyed = false;
    this._recovering = false;
    this._recoverTimer = 0;
    this._mediaRecoveries = 0;
    this._nonFatalErrors = 0;
    this._lastTimelineShiftMs = null;
    this._errorEvent = 'hlsError';
    this._bufferedEvent = 'hlsFragBuffered';
    this._initPtsEvent = 'hlsInitPtsFound';
    this._onHlsError = (_event, data) => this._handleError(data);
    this._onHlsBuffered = () => this._endMediaRecovery();
    this._onInitPtsFound = (_event, data) => this._handleInitPts(data);
  }

  /** True once the adapter was destroyed, reported a fatal error, or never loaded. */
  get isClosed() {
    return this._closed || this._destroyed || !this.hls;
  }

  /** True briefly while `recoverMediaError()` re-attaches the media source. */
  get isRecovering() {
    return !!this._recovering;
  }

  /** Lazily load `/vendor/hls.mjs` (or the injected module) and start loading. */
  async load(playlistUrl, startSec = 0) {
    if (this._destroyed || this._closed) throw abortError();
    const url = String(playlistUrl || '');
    if (!url) throw playbackError('network', 'No HLS playlist URL was returned.');
    let mod = this._injectedModule;
    if (!mod) {
      try {
        mod = await this._loadModule();
      } catch {
        throw playbackError('network', 'The HLS playback module could not be loaded.');
      }
    }
    if (this._destroyed) throw abortError();
    const Hls = mod && (mod.default || mod.Hls || (typeof mod === 'function' ? mod : null));
    if (!Hls) throw playbackError('unsupported', 'The HLS playback module is unavailable.');
    if (typeof Hls.isSupported === 'function') {
      let supported = false;
      try {
        supported = !!Hls.isSupported();
      } catch {
        supported = false;
      }
      if (!supported) throw playbackError('unsupported', 'HLS playback is not supported in this browser.');
    }
    const Events = (mod && mod.Events) || Hls.Events || {};
    this._errorEvent = Events.ERROR || this._errorEvent;
    this._bufferedEvent = Events.FRAG_BUFFERED || this._bufferedEvent;
    this._initPtsEvent = Events.INIT_PTS_FOUND || this._initPtsEvent;
    let hls;
    try {
      hls = new Hls(buildHlsConfig({ startSec }));
    } catch {
      throw playbackError('unsupported', 'The HLS player could not be initialised.');
    }
    this.hls = hls;
    this._closed = false;
    this._mediaRecoveries = 0;
    this._lastTimelineShiftMs = null;
    if (typeof hls.on === 'function') {
      hls.on(this._errorEvent, this._onHlsError);
      hls.on(this._initPtsEvent, this._onInitPtsFound);
    }
    try {
      hls.attachMedia(this.video);
      hls.loadSource(url);
    } catch {
      this.destroy();
      throw playbackError('unsupported', 'The HLS stream could not be attached.');
    }
    return this;
  }

  _handleError(data) {
    if (this._destroyed || this._closed) return;
    const result = classifyHlsError(data);
    if (result.action === 'ignore') {
      this._nonFatalErrors += 1;
      return;
    }
    if (result.action === 'recover-media' && this._recoverMediaOnce()) return;
    this._report(result);
  }

  _handleInitPts(data) {
    if (this._destroyed || this._closed || !this._onTimelineShift) return;
    const shiftMs = computeInitPtsShiftMs(data);
    if (shiftMs === null || shiftMs === this._lastTimelineShiftMs) return;
    this._lastTimelineShiftMs = shiftMs;
    try {
      this._onTimelineShift(shiftMs);
    } catch {
      /* a listener must never break the adapter */
    }
  }

  _recoverMediaOnce() {
    if (this._mediaRecoveries >= 1 || !this.hls || typeof this.hls.recoverMediaError !== 'function') return false;
    this._mediaRecoveries += 1;
    this._recovering = true;
    if (typeof this.hls.on === 'function') {
      try {
        this.hls.on(this._bufferedEvent, this._onHlsBuffered);
      } catch {
        /* ignore */
      }
    }
    this._recoverTimer = setTimeout(() => this._endMediaRecovery(), 2500);
    if (this._recoverTimer && typeof this._recoverTimer.unref === 'function') this._recoverTimer.unref();
    try {
      this.hls.recoverMediaError();
      return true;
    } catch {
      this._endMediaRecovery();
      return false;
    }
  }

  _endMediaRecovery() {
    this._recovering = false;
    if (this._recoverTimer) {
      clearTimeout(this._recoverTimer);
      this._recoverTimer = 0;
    }
    if (this.hls && typeof this.hls.off === 'function') {
      try {
        this.hls.off(this._bufferedEvent, this._onHlsBuffered);
      } catch {
        /* ignore */
      }
    }
  }

  _report(result) {
    if (this._destroyed || this._closed) return;
    this._closed = true;
    const error = errorFromVerdict(result);
    try {
      this._onError(error);
    } catch {
      /* a listener must never break the adapter */
    }
  }

  /** Destroy the hls.js instance and stop listening. Idempotent. */
  destroy() {
    if (this._destroyed) return;
    this._destroyed = true;
    this._closed = true;
    this._endMediaRecovery();
    const hls = this.hls;
    this.hls = null;
    if (hls) {
      if (typeof hls.off === 'function') {
        try {
          hls.off(this._errorEvent, this._onHlsError);
          hls.off(this._initPtsEvent, this._onInitPtsFound);
        } catch {
          /* ignore */
        }
      }
      try {
        hls.destroy();
      } catch {
        /* ignore */
      }
    }
  }
}

export default HlsJsAdapter;
