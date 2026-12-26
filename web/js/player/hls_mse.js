// Vundabar Web Shell — compact MSE fMP4 HLS loader for the Watch player.
//
// Chromium has no native HLS; when the playback planner returns an HLS tier
// (`remux` / `audio_transcode` / `hw_transcode` / `sw_transcode`), `MseLoader`
// feeds a `MediaSource` + `SourceBuffer` from the session's event playlist:
//   stream.m3u8 → #EXT-X-MAP (init.mp4) → #EXTINF + seg_*.m4s, ending with
//   #EXT-X-ENDLIST once ffmpeg finishes (the playlist grows while encoding).
// The session is started with `start_position_ms`, so the playlist is rebased
// near 0; the engine reports absolute media time (`baseMs + currentTime`).
//
// Robustness: 503 responses are retried honoring `error.details.retry_after_ms`,
// playlist polls continue until ENDLIST, the buffer is kept bounded by both a
// time and a byte budget, played media is trimmed, quota errors retry after a
// successful trim, requests and startup are deadline-bounded, and `stop()`
// aborts fetches, cancels pending `updateend` waits, closes the MediaSource and
// revokes the object URL. Errors carry a `kind`/`status` for the recovery
// policy in `player_recovery.js`.

import { playbackError } from './player_recovery.js';
import { getMediaSourceCtor } from './player_capabilities.js';
import { bufferedAheadSec, readBufferedStart } from './player_media_clock.js';

export const HLS_AHEAD_MS = 30_000;
export const HLS_AHEAD_MIN_MS = 6_000;
export const HLS_START_BUFFER_SEC = 4;
export const HLS_REBUFFER_RESUME_SEC = 3;
export const HLS_BUFFER_BUDGET_BYTES = 48 * 1024 * 1024;
export const HLS_POLL_MS = 800;
export const HLS_REQUEST_TIMEOUT_MS = 15_000;
export const HLS_STARTUP_TIMEOUT_MS = 45_000;
const TRIM_BEHIND_SEC = 30;
const QUOTA_TRIM_BEHIND_SEC = 20;
const TRIM_EVERY_APPENDS = 4;
const MAX_FETCH_ATTEMPTS = 5;

/** Ahead-of-playhead target bounded by both time and estimated bytes. */
export function bufferTargetMs(bytesPerSec, { budgetBytes = HLS_BUFFER_BUDGET_BYTES, minMs = HLS_AHEAD_MIN_MS, maxMs = HLS_AHEAD_MS } = {}) {
  const bps = Number(bytesPerSec);
  if (!Number.isFinite(bps) || bps <= 0) return maxMs;
  return Math.max(minMs, Math.min(maxMs, Math.floor((budgetBytes / bps) * 1000)));
}

export function abortError() {
  const error = new Error('aborted');
  error.name = 'AbortError';
  return error;
}

export function isAbortName(error) {
  return !!error && (error.name === 'AbortError' || error.code === 20);
}

/** Abort-aware sleep (rejects with AbortError when `signal` aborts). */
export function sleep(ms, signal) {
  return new Promise((resolve, reject) => {
    if (signal && signal.aborted) {
      reject(abortError());
      return;
    }
    let timer = 0;
    const onAbort = () => {
      clearTimeout(timer);
      signal.removeEventListener('abort', onAbort);
      reject(abortError());
    };
    timer = setTimeout(() => {
      if (signal) signal.removeEventListener('abort', onAbort);
      resolve();
    }, ms);
    if (signal) signal.addEventListener('abort', onAbort, { once: true });
  });
}

export function resolveUrl(uri, base) {
  try {
    return new URL(uri, base).href;
  } catch {
    return uri;
  }
}

/**
 * Parse an HLS media playlist (VOD or growing event playlist).
 * Handles `#EXT-X-MAP:URI="..."`, `#EXTINF:<secs>,` + URI pairs and
 * `#EXT-X-ENDLIST`; resolves relative URIs against `playlistUrl`.
 * @returns {{mapUrl: string|null, segments: {url: string, duration: number}[], ended: boolean}}
 */
export function parseHlsPlaylist(text, playlistUrl) {
  const lines = String(text || '')
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  let mapUrl = null;
  let ended = false;
  let mediaSequence = 0;
  let pendingDuration = null;
  const segments = [];
  for (const line of lines) {
    if (line.startsWith('#EXT-X-MAP:')) {
      const match = /URI="([^"]+)"/.exec(line);
      if (match) mapUrl = resolveUrl(match[1], playlistUrl);
    } else if (line.startsWith('#EXT-X-MEDIA-SEQUENCE:')) {
      const parsed = Number.parseInt(line.slice('#EXT-X-MEDIA-SEQUENCE:'.length), 10);
      if (Number.isFinite(parsed) && parsed >= 0) mediaSequence = parsed;
    } else if (line.startsWith('#EXT-X-ENDLIST')) {
      ended = true;
    } else if (line.startsWith('#EXTINF:')) {
      const parsed = Number.parseFloat(line.slice('#EXTINF:'.length));
      pendingDuration = Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
    } else if (!line.startsWith('#') && pendingDuration !== null) {
      segments.push({
        url: resolveUrl(line, playlistUrl),
        duration: pendingDuration,
        seq: mediaSequence + segments.length,
      });
      pendingDuration = null;
    }
  }
  return { mapUrl, segments, ended, mediaSequence };
}

/**
 * Loads and feeds one MSE fMP4 HLS session into `video`.
 * Created by `PlaybackEngine` per HLS source; call `start()` once, `stop()` to
 * tear down (idempotent; safe while `start()` is still pending).
 */
export class MseLoader {
  /**
   * @param {{
   *   video: HTMLVideoElement, playlistUrl: string, codecs: string,
   *   segmentFormat?: string, baseMs?: number,
   *   getPositionMs: () => number, isPlaying: () => boolean,
   *   onBuffer?: () => void, onError?: (error: Error) => void,
   *   startupTimeoutMs?: number, requestTimeoutMs?: number,
   * }} options
   */
  constructor({
    video,
    playlistUrl,
    codecs,
    segmentFormat = 'fmp4',
    baseMs = 0,
    getPositionMs,
    isPlaying,
    isSeeking,
    onBuffer,
    onError,
    startupTimeoutMs = HLS_STARTUP_TIMEOUT_MS,
    requestTimeoutMs = HLS_REQUEST_TIMEOUT_MS,
  } = {}) {
    this.video = video;
    // Resolve relative playlist URLs against the document up front so relative
    // init/segment URIs inside the playlist resolve against the stream URL.
    this.playlistUrl = typeof location !== 'undefined' && location && location.href ? resolveUrl(playlistUrl, location.href) : playlistUrl;
    this.codecs = codecs;
    this.segmentFormat = segmentFormat;
    this.baseMs = Number(baseMs) || 0;
    this.getPositionMs = typeof getPositionMs === 'function' ? getPositionMs : () => 0;
    this.isPlaying = typeof isPlaying === 'function' ? isPlaying : () => false;
    this.isSeeking = typeof isSeeking === 'function' ? isSeeking : () => false;
    this.onBuffer = typeof onBuffer === 'function' ? onBuffer : () => {};
    this.onError = typeof onError === 'function' ? onError : () => {};
    this.stopped = false;
    this.mediaSource = null;
    this.sourceBuffer = null;
    this.objectUrl = null;
    this.usesBlob = false;
    this.initialOffsetSec = 0;
    this._srcObject = false;
    this._abort = null;
    this._cancelAppend = null;
    this._cancelOpen = null;
    this._pumpPromise = null;
    this._initialReady = false;
    this._resolveReady = null;
    this._rejectReady = null;
    this._startupTimer = 0;
    this._startupTimeoutMs = Number.isFinite(Number(startupTimeoutMs)) ? Number(startupTimeoutMs) : HLS_STARTUP_TIMEOUT_MS;
    this._requestTimeoutMs = Number.isFinite(Number(requestTimeoutMs)) ? Number(requestTimeoutMs) : HLS_REQUEST_TIMEOUT_MS;
    this._bytesPerSec = 0;
    this._appendCount = 0;
    this._playlistEnded = false;
  }

  getInitialOffsetSec() {
    return Number.isFinite(this.initialOffsetSec) && this.initialOffsetSec >= 0 ? this.initialOffsetSec : 0;
  }

  isEnded() {
    return this._playlistEnded;
  }

  isClosed() {
    return this.stopped || !this.mediaSource || this.mediaSource.readyState === 'closed';
  }

  _isTabHidden() {
    return typeof document !== 'undefined' && document.visibilityState === 'hidden';
  }

  _waitUntilVisible(signal) {
    if (!this._isTabHidden() || typeof document === 'undefined' || typeof document.addEventListener !== 'function') {
      return Promise.resolve();
    }
    return new Promise((resolve, reject) => {
      if (signal && signal.aborted) {
        reject(abortError());
        return;
      }
      const cleanup = () => {
        document.removeEventListener('visibilitychange', onVis);
        if (signal) signal.removeEventListener('abort', onAbort);
      };
      const onVis = () => {
        if (!this._isTabHidden()) {
          cleanup();
          resolve();
        }
      };
      const onAbort = () => {
        cleanup();
        reject(abortError());
      };
      document.addEventListener('visibilitychange', onVis);
      if (signal) signal.addEventListener('abort', onAbort, { once: true });
      if (!this._isTabHidden()) onVis();
    });
  }

  /** Validate support, attach a MediaSource to the video and start pumping. */
  async start() {
    const format = String(this.segmentFormat || 'fmp4').toLowerCase();
    if (format !== 'fmp4') {
      throw playbackError('unsupported', `This stream uses ${format} segments, which this browser cannot play inline.`);
    }
    const MediaSourceCtor = getMediaSourceCtor();
    if (!MediaSourceCtor) {
      throw playbackError('unsupported', 'This browser cannot play adaptive streams (MediaSource Extensions unavailable).');
    }
    const codecs = String(this.codecs || '');
    const mime = `video/mp4; codecs="${codecs}"`;
    let supported = false;
    try {
      supported = !!codecs && MediaSourceCtor.isTypeSupported(mime);
    } catch {
      supported = false;
    }
    if (!supported) {
      throw playbackError(
        'unsupported',
        `This video's codec (${codecs || 'unknown'}) is not supported for inline playback in this browser.`,
      );
    }
    this._abort = new AbortController();
    const ms = new MediaSourceCtor();
    this.mediaSource = ms;
    const openPromise = new Promise((resolve, reject) => {
      const cleanup = () => {
        ms.removeEventListener('sourceopen', onOpen);
        this._cancelOpen = null;
      };
      const onOpen = () => {
        cleanup();
        resolve();
      };
      this._cancelOpen = () => {
        cleanup();
        reject(abortError());
      };
      ms.addEventListener('sourceopen', onOpen);
    });
    // Prefer MediaSourceHandle via srcObject where available: it attaches the
    // MediaSource without a blob: URL, which strict `media-src 'self'` CSPs
    // block. Fall back to an object URL for browsers without handle support.
    let attached = false;
    const handle = typeof MediaSourceHandle !== 'undefined' && ms && 'handle' in ms ? ms.handle : null;
    if (handle) {
      try {
        this.video.srcObject = handle;
        this._srcObject = true;
        attached = true;
      } catch {
        this._srcObject = false;
      }
    }
    if (!attached) {
      this.objectUrl = URL.createObjectURL(ms);
      this.usesBlob = true;
      this.video.src = this.objectUrl;
    }
    await openPromise;
    if (this.stopped) return;
    let sb;
    try {
      sb = ms.addSourceBuffer(mime);
    } catch {
      throw playbackError('unsupported', `This browser rejected the stream codec (${codecs}).`);
    }
    this.sourceBuffer = sb;
    const readyPromise = new Promise((resolve, reject) => {
      this._resolveReady = resolve;
      this._rejectReady = reject;
    });
    this._pumpPromise = this._pump().catch((error) => {
      if (this.stopped || isAbortName(error)) {
        this._settleReady(abortError());
        return;
      }
      const err = error instanceof Error ? error : new Error('Playback failed.');
      if (!this._initialReady) {
        this._settleReady(err);
        return;
      }
      this.onError(err);
    });
    this._startupTimer = setTimeout(() => this._onStartupTimeout(), this._startupTimeoutMs);
    await readyPromise;
  }

  _settleReady(errorOrNull) {
    if (this._initialReady && !errorOrNull) return;
    if (this._startupTimer) {
      clearTimeout(this._startupTimer);
      this._startupTimer = 0;
    }
    const resolve = this._resolveReady;
    const reject = this._rejectReady;
    this._resolveReady = null;
    this._rejectReady = null;
    if (errorOrNull) {
      if (reject) reject(errorOrNull);
    } else {
      this._initialReady = true;
      if (resolve) resolve(this.initialOffsetSec);
    }
  }

  _onStartupTimeout() {
    this._startupTimer = 0;
    if (this.stopped || this._initialReady) return;
    const error = playbackError('startup_timeout', 'Playback is taking too long to start.');
    this._settleReady(error);
    try {
      if (this._abort) this._abort.abort();
    } catch {
      /* ignore */
    }
  }

  /** Stop pumping, abort fetches/waits, close the MediaSource and revoke the URL. */
  stop() {
    if (this.stopped) return;
    this.stopped = true;
    if (this._startupTimer) {
      clearTimeout(this._startupTimer);
      this._startupTimer = 0;
    }
    try {
      if (this._abort) this._abort.abort();
    } catch {
      /* ignore */
    }
    try {
      if (this._cancelAppend) this._cancelAppend();
    } catch {
      /* ignore */
    }
    try {
      if (this._cancelOpen) this._cancelOpen();
    } catch {
      /* ignore */
    }
    this._cancelAppend = null;
    this._cancelOpen = null;
    this._settleReady(abortError());
    try {
      if (this.mediaSource && this.mediaSource.readyState === 'open') this.mediaSource.endOfStream();
    } catch {
      /* ignore */
    }
    this.mediaSource = null;
    this.sourceBuffer = null;
    if (this._srcObject) {
      try {
        if (this.video.srcObject) this.video.srcObject = null;
      } catch {
        /* ignore */
      }
      this._srcObject = false;
    }
    if (this.objectUrl) {
      try {
        URL.revokeObjectURL(this.objectUrl);
      } catch {
        /* ignore */
      }
      this.objectUrl = null;
    }
    this.usesBlob = false;
  }

  // --- Playlist pump ---------------------------------------------------------

  async _pump() {
    const signal = this._abort.signal;
    let playlist = await this._fetchPlaylist();
    this._playlistEnded = !!playlist.ended;
    let initAppended = false;
    let nextSeq = -1;
    let appendedCount = 0;
    let appendedEndSec = 0;
    while (!this.stopped) {
      if (!initAppended && playlist.segments.length > 0) {
        const initUrl = playlist.mapUrl || resolveUrl('init.mp4', this.playlistUrl);
        const initBytes = await this._fetchBytes(initUrl);
        await this._appendWithRetry(this.sourceBuffer, initBytes);
        initAppended = true;
        this.onBuffer();
      }
      for (const segment of playlist.segments) {
        if (segment.seq <= nextSeq) continue;
        while (!this.stopped) {
          if (this._initialReady && this._isTabHidden() && !this.isPlaying()) {
            await this._waitUntilVisible(signal);
            continue;
          }
          const aheadSec = this._bufferedAheadSec(appendedEndSec);
          const targetMs = bufferTargetMs(this._bytesPerSec);
          if (this._initialReady && aheadSec * 1000 >= targetMs) {
            // Real backpressure: do not fetch the next segment until playback
            // consumes enough buffer to get below the time/byte budget.
            await sleep(this.isPlaying() ? 500 : 1200, signal);
            continue;
          }
          break;
        }
        if (this.stopped) return;
        const bytes = await this._fetchBytes(segment.url);
        this._noteSegmentBytes(bytes.byteLength, segment.duration);
        await this._appendWithRetry(this.sourceBuffer, bytes);
        appendedEndSec += segment.duration;
        nextSeq = segment.seq;
        appendedCount += 1;
        if (!this._initialReady || this.initialOffsetSec === 0) {
          const detectedStart = readBufferedStart(this.sourceBuffer);
          if (detectedStart > 0) this.initialOffsetSec = detectedStart;
        }
        if (!this._initialReady) {
          const runwaySec = this._startupBufferedSec(appendedEndSec);
          if (runwaySec >= HLS_START_BUFFER_SEC || playlist.ended || appendedCount >= 4) {
            this._settleReady(null);
          }
        }
        this.onBuffer();
        await this._maybeTrim(signal);
      }
      if (playlist.ended) {
        this._playlistEnded = true;
        this._settleReady(null);
        break;
      }
      if (this._initialReady && this._isTabHidden() && !this.isPlaying()) {
        await this._waitUntilVisible(signal);
        if (this.stopped) return;
      } else {
        await sleep(this._initialReady ? HLS_POLL_MS : 250, signal);
        if (this.stopped) return;
      }
      playlist = await this._fetchPlaylist();
      this._playlistEnded = !!playlist.ended;
    }
    this._settleReady(null);
    if (!this.stopped && playlist.ended) {
      try {
        if (this.mediaSource && this.mediaSource.readyState === 'open') this.mediaSource.endOfStream();
      } catch {
        /* already closed */
      }
    }
  }

  async _fetchPlaylist() {
    let playlist = { mapUrl: null, segments: [], ended: false };
    for (let attempt = 0; attempt < 10; attempt += 1) {
      const text = await this._fetchText(this.playlistUrl);
      playlist = parseHlsPlaylist(text, this.playlistUrl);
      if (playlist.segments.length > 0 || playlist.ended) return playlist;
      await sleep(400, this._abort.signal);
    }
    return playlist;
  }

  async _request(url, mode) {
    const stopSignal = this._abort.signal;
    let lastError = null;
    for (let attempt = 0; attempt < MAX_FETCH_ATTEMPTS; attempt += 1) {
      if (this.stopped || stopSignal.aborted) throw abortError();
      const controller = new AbortController();
      let timedOut = false;
      const onStop = () => controller.abort();
      stopSignal.addEventListener('abort', onStop, { once: true });
      const timer = setTimeout(() => {
        timedOut = true;
        controller.abort();
      }, this._requestTimeoutMs);
      let response = null;
      let body = null;
      let detail = null;
      let failure = null;
      try {
        response = await fetch(url, { signal: controller.signal, credentials: 'same-origin' });
        if (response.ok) {
          body = mode === 'text' ? await response.text() : await response.arrayBuffer();
        } else {
          try {
            const envelope = await response.json();
            detail = envelope && envelope.error ? envelope.error : null;
          } catch {
            detail = null;
          }
        }
      } catch (error) {
        if (stopSignal.aborted || this.stopped) throw abortError();
        if (timedOut) {
          failure = playbackError('timeout', 'The stream request timed out.');
        } else {
          const message = error instanceof Error && error.message ? error.message : 'Network request failed.';
          failure = playbackError('network', message);
        }
      } finally {
        clearTimeout(timer);
        stopSignal.removeEventListener('abort', onStop);
      }
      if (response && response.ok && body !== null) return body;
      if (failure) {
        lastError = failure;
        await sleep(Math.min(2000, 350 * (attempt + 1)), stopSignal);
        continue;
      }
      if (!response) throw lastError || playbackError('network', 'Network request failed.');
      const status = response.status;
      const state = String((detail && detail.details && detail.details.state) || '');
      const retryAfter = Number(detail && detail.details && detail.details.retry_after_ms) || 0;
      const message = (detail && detail.message) || `Stream request failed (${status}).`;
      let kind = 'http';
      if (status === 401 || status === 403) kind = 'auth';
      else if (status === 404) kind = state === 'expired' || !state ? 'session' : 'http';
      else if (status === 503 && state === 'failed') kind = 'transcode';
      else if (status === 503) kind = 'capacity';
      else if (status >= 500) kind = 'server';
      const error = playbackError(kind, message, { status, details: detail && detail.details ? detail.details : null });
      const retryable =
        (kind === 'capacity' && attempt < MAX_FETCH_ATTEMPTS - 1) ||
        (kind === 'server' && attempt < 2);
      if (retryable) {
        lastError = error;
        const backoff = Math.min(2000, Math.max(350 * (attempt + 1), retryAfter));
        await sleep(backoff, stopSignal);
        continue;
      }
      throw error;
    }
    throw lastError || playbackError('network', 'Stream request failed.');
  }

  async _fetchText(url) {
    return this._request(url, 'text');
  }

  async _fetchBytes(url) {
    return this._request(url, 'arrayBuffer');
  }

  // --- SourceBuffer queue ----------------------------------------------------

  _noteSegmentBytes(bytes, durationSec) {
    const seconds = Number(durationSec) > 0 ? Number(durationSec) : 0;
    const size = Number(bytes) || 0;
    if (seconds <= 0 || size <= 0) return;
    const sample = size / seconds;
    this._bytesPerSec = this._bytesPerSec > 0 ? this._bytesPerSec * 0.7 + sample * 0.3 : sample;
  }

  async _appendWithRetry(sb, bytes) {
    for (let attempt = 0; attempt < 2; attempt += 1) {
      try {
        await this._waitForUpdateEnd(sb, 10_000);
        if (this.stopped) throw abortError();
        if (sb.updating) {
          throw playbackError('timeout', 'The media buffer took too long to update.');
        }
        await this._runSourceBufferOp(sb, () => sb.appendBuffer(bytes));
        return;
      } catch (error) {
        if (this.stopped || isAbortName(error)) throw error;
        if (error && error.name === 'QuotaExceededError' && attempt === 0) {
          const trimmed = await this._trimSourceBuffer(sb, QUOTA_TRIM_BEHIND_SEC);
          if (trimmed) continue;
        }
        if (error && (error.name === 'InvalidStateError' || this.isClosed())) {
          throw playbackError('session', 'The media buffer was closed and needs to reconnect.');
        }
        if (error && !error.kind) error.kind = 'media';
        throw error;
      }
    }
    throw playbackError('quota', 'The browser ran out of buffer space for this video.', { name: 'QuotaExceededError' });
  }

  _runSourceBufferOp(sb, startOp) {
    return new Promise((resolve, reject) => {
      let settled = false;
      const cleanup = () => {
        sb.removeEventListener('updateend', onEnd);
        sb.removeEventListener('error', onError);
        this._cancelAppend = null;
      };
      const finish = (error) => {
        if (settled) return;
        settled = true;
        cleanup();
        if (error) reject(error);
        else resolve();
      };
      const onEnd = () => finish(null);
      const onError = () => finish(playbackError('media', 'The browser failed to buffer video data.'));
      this._cancelAppend = () => finish(abortError());
      if (this.stopped) {
        finish(abortError());
        return;
      }
      sb.addEventListener('updateend', onEnd, { once: true });
      sb.addEventListener('error', onError, { once: true });
      try {
        startOp();
      } catch (error) {
        if (error && error.name === 'QuotaExceededError') {
          finish(Object.assign(new Error('buffer quota exceeded'), { name: 'QuotaExceededError' }));
        } else {
          finish(error instanceof Error ? error : playbackError('media', 'Failed to update media buffer.'));
        }
      }
    });
  }

  _startupBufferedSec(fallbackEndSec) {
    try {
      const ranges = this.sourceBuffer ? this.sourceBuffer.buffered : this.video.buffered;
      if (ranges && ranges.length > 0) {
        const origin = this.initialOffsetSec > 0 ? this.initialOffsetSec : readBufferedStart(ranges);
        return bufferedAheadSec(ranges, origin, { gapToleranceSec: 0.05 });
      }
    } catch {
      /* ignore */
    }
    return Math.max(0, Number(fallbackEndSec) || 0);
  }

  _bufferedAheadSec(fallbackEndSec) {
    try {
      const ranges = this.sourceBuffer ? this.sourceBuffer.buffered : this.video.buffered;
      if (ranges && ranges.length > 0) {
        const now = Number.isFinite(this.video.currentTime) ? this.video.currentTime : this.initialOffsetSec;
        const anchor = Math.max(this.initialOffsetSec, now);
        return bufferedAheadSec(ranges, anchor, { gapToleranceSec: 0.05 });
      }
    } catch {
      /* ignore */
    }
    const posRelSec = Math.max(0, (this.getPositionMs() - this.baseMs) / 1000);
    return Math.max(0, fallbackEndSec - posRelSec);
  }

  _waitForUpdateEnd(sb, timeoutMs = 10_000) {
    if (!sb || !sb.updating) return Promise.resolve();
    return new Promise((resolve) => {
      let settled = false;
      let timer = 0;
      const done = () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        sb.removeEventListener('updateend', done);
        sb.removeEventListener('error', done);
        this._cancelAppend = null;
        resolve();
      };
      this._cancelAppend = done;
      sb.addEventListener('updateend', done, { once: true });
      sb.addEventListener('error', done, { once: true });
      timer = setTimeout(done, timeoutMs);
    });
  }

  /**
   * Drop already-played media well behind the active GOP so `sb.remove()`
   * never evicts keyframe dependencies of the current playhead.
   */
  async _trimSourceBuffer(sb, keepBehindSec = TRIM_BEHIND_SEC) {
    if (!sb || this.stopped || this.isSeeking()) return false;
    await this._waitForUpdateEnd(sb);
    try {
      if (this.stopped || this.isSeeking() || sb.updating || !sb.buffered || sb.buffered.length === 0) return false;
      const cur = Number.isFinite(this.video.currentTime) ? this.video.currentTime : 0;
      const start = sb.buffered.start(0);
      const keepFrom = cur - keepBehindSec;
      if (keepFrom <= start + 2) return false;
      await this._runSourceBufferOp(sb, () => sb.remove(start, keepFrom));
      return true;
    } catch {
      return false;
    }
  }

  async _maybeTrim(signal) {
    if (this.stopped || signal.aborted || !this._initialReady || this.isSeeking()) return;
    this._appendCount += 1;
    if (this._appendCount < TRIM_EVERY_APPENDS) return;
    this._appendCount = 0;
    try {
      const sb = this.sourceBuffer;
      if (!sb || sb.updating || !sb.buffered || sb.buffered.length === 0) return;
      if (this.video.readyState < 2) return;
      const start = sb.buffered.start(0);
      if ((this.video.currentTime || 0) - start <= TRIM_BEHIND_SEC + 10) return;
      await this._trimSourceBuffer(sb, TRIM_BEHIND_SEC);
    } catch {
      /* best effort */
    }
  }
}

export default MseLoader;
