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
// playlist polls continue until ENDLIST, the buffer is kept bounded ahead of
// the playhead, quota errors trim played media and retry, and `stop()` aborts
// fetches, cancels pending `updateend` waits, closes the MediaSource and
// revokes the object URL. Errors are reported once through `onError`.

export const HLS_AHEAD_MS = 90_000;
export const HLS_AHEAD_HARD_MS = 360_000;
export const HLS_POLL_MS = 800;

const MAX_FETCH_ATTEMPTS = 8;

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
  let pendingDuration = null;
  const segments = [];
  for (const line of lines) {
    if (line.startsWith('#EXT-X-MAP:')) {
      const match = /URI="([^"]+)"/.exec(line);
      if (match) mapUrl = resolveUrl(match[1], playlistUrl);
    } else if (line.startsWith('#EXT-X-ENDLIST')) {
      ended = true;
    } else if (line.startsWith('#EXTINF:')) {
      const parsed = Number.parseFloat(line.slice('#EXTINF:'.length));
      pendingDuration = Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
    } else if (!line.startsWith('#') && pendingDuration !== null) {
      segments.push({ url: resolveUrl(line, playlistUrl), duration: pendingDuration });
      pendingDuration = null;
    }
  }
  return { mapUrl, segments, ended };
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
   * }} options
   */
  constructor({ video, playlistUrl, codecs, segmentFormat = 'fmp4', baseMs = 0, getPositionMs, isPlaying, onBuffer, onError } = {}) {
    this.video = video;
    // Resolve relative playlist URLs against the document up front so relative
    // init/segment URIs inside the playlist resolve against the stream URL.
    this.playlistUrl = typeof location !== 'undefined' && location && location.href ? resolveUrl(playlistUrl, location.href) : playlistUrl;
    this.codecs = codecs;
    this.segmentFormat = segmentFormat;
    this.baseMs = Number(baseMs) || 0;
    this.getPositionMs = typeof getPositionMs === 'function' ? getPositionMs : () => 0;
    this.isPlaying = typeof isPlaying === 'function' ? isPlaying : () => false;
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
  }

  getInitialOffsetSec() {
    return Number.isFinite(this.initialOffsetSec) && this.initialOffsetSec >= 0 ? this.initialOffsetSec : 0;
  }

  /** Validate support, attach a MediaSource to the video and start pumping. */
  async start() {
    const format = String(this.segmentFormat || 'fmp4').toLowerCase();
    if (format !== 'fmp4') {
      throw new Error(`This stream uses ${format} segments, which this browser cannot play inline.`);
    }
    if (typeof MediaSource === 'undefined') {
      throw new Error('This browser cannot play adaptive streams (MediaSource Extensions unavailable).');
    }
    const codecs = String(this.codecs || '');
    const mime = `video/mp4; codecs="${codecs}"`;
    let supported = false;
    try {
      supported = !!codecs && MediaSource.isTypeSupported(mime);
    } catch {
      supported = false;
    }
    if (!supported) {
      throw new Error(
        `This video's codec (${codecs || 'unknown'}) is not supported for inline playback in this browser.`,
      );
    }
    this._abort = new AbortController();
    const ms = new MediaSource();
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
      throw new Error(`This browser rejected the stream codec (${codecs}).`);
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
    await readyPromise;
  }

  _settleReady(errorOrNull) {
    if (this._initialReady && !errorOrNull) return;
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

  /** Stop pumping, abort fetches/waits, close the MediaSource and revoke the URL. */
  stop() {
    if (this.stopped) return;
    this.stopped = true;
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
    let initAppended = false;
    let segIndex = 0;
    let appendedEndSec = 0;
    while (!this.stopped) {
      if (!initAppended && playlist.segments.length > 0) {
        const initUrl = playlist.mapUrl || resolveUrl('init.mp4', this.playlistUrl);
        const initBytes = await this._fetchBytes(initUrl);
        await this._appendWithRetry(this.sourceBuffer, initBytes);
        initAppended = true;
        this.onBuffer();
      }
      while (segIndex < playlist.segments.length) {
        if (this.stopped) return;
        const bufferedAheadSec = this._bufferedAheadSec(appendedEndSec);
        const aheadMs = bufferedAheadSec * 1000;
        if (aheadMs > HLS_AHEAD_MS) {
          if (this.isPlaying()) await sleep(1200, signal);
          else if (aheadMs > HLS_AHEAD_HARD_MS) await sleep(1500, signal);
        }
        if (this.stopped) return;
        const segment = playlist.segments[segIndex];
        const bytes = await this._fetchBytes(segment.url);
        await this._appendWithRetry(this.sourceBuffer, bytes);
        appendedEndSec += segment.duration;
        if (segIndex === 0) {
          this.initialOffsetSec = this._readBufferedStart(this.sourceBuffer);
          this._settleReady(null);
        }
        segIndex += 1;
        this.onBuffer();
      }
      if (playlist.ended) {
        this._settleReady(null);
        break;
      }
      await sleep(HLS_POLL_MS, signal);
      if (this.stopped) return;
      playlist = await this._fetchPlaylist();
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

  async _fetchWithRetry(url) {
    const signal = this._abort.signal;
    let lastError = null;
    for (let attempt = 0; attempt < MAX_FETCH_ATTEMPTS; attempt += 1) {
      if (this.stopped || signal.aborted) throw abortError();
      let response;
      try {
        response = await fetch(url, { signal, credentials: 'same-origin' });
      } catch (error) {
        if (signal.aborted || this.stopped) throw abortError();
        lastError = error instanceof Error ? error : new Error('Network request failed.');
        await sleep(Math.min(2000, 350 * (attempt + 1)), signal);
        continue;
      }
      if (response.ok) return response;
      let envelope = null;
      try {
        envelope = await response.json();
      } catch {
        envelope = null;
      }
      const detail = envelope && envelope.error ? envelope.error : null;
      const retryAfter = Number(detail && detail.details && detail.details.retry_after_ms) || 0;
      if (response.status === 503 && attempt < MAX_FETCH_ATTEMPTS - 1) {
        await sleep(Math.min(2000, Math.max(200, retryAfter || 500)), signal);
        continue;
      }
      const message = (detail && detail.message) || `Stream request failed (${response.status}).`;
      const error = new Error(message);
      error.status = response.status;
      lastError = error;
      if (response.status >= 500 && attempt < 4) {
        await sleep(500, signal);
        continue;
      }
      throw error;
    }
    throw lastError || new Error('Stream request failed.');
  }

  async _fetchText(url) {
    const response = await this._fetchWithRetry(url);
    return response.text();
  }

  async _fetchBytes(url) {
    const response = await this._fetchWithRetry(url);
    return response.arrayBuffer();
  }

  // --- SourceBuffer queue ----------------------------------------------------

  async _appendWithRetry(sb, bytes) {
    try {
      await this._appendBuffer(sb, bytes);
    } catch (error) {
      if (this.stopped || isAbortName(error)) throw error;
      if (error && error.name === 'QuotaExceededError') {
        await this._trimSourceBuffer(sb);
        await this._appendBuffer(sb, bytes);
        return;
      }
      throw error;
    }
  }

  _appendBuffer(sb, bytes) {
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
      const onError = () => finish(new Error('The browser failed to buffer video data.'));
      this._cancelAppend = () => finish(abortError());
      if (this.stopped) {
        finish(abortError());
        return;
      }
      sb.addEventListener('updateend', onEnd, { once: true });
      sb.addEventListener('error', onError, { once: true });
      try {
        sb.appendBuffer(bytes);
      } catch (error) {
        if (error && error.name === 'QuotaExceededError') {
          finish(Object.assign(new Error('buffer quota exceeded'), { name: 'QuotaExceededError' }));
        } else {
          finish(error instanceof Error ? error : new Error('Failed to append video data.'));
        }
      }
    });
  }

  _readBufferedStart(sb) {
    try {
      if (sb && sb.buffered && sb.buffered.length > 0) {
        const start = sb.buffered.start(0);
        if (Number.isFinite(start) && start >= 0) return start;
      }
    } catch {
      /* ignore */
    }
    return 0;
  }

  _bufferedAheadSec(fallbackEndSec) {
    try {
      const ranges = this.sourceBuffer ? this.sourceBuffer.buffered : this.video.buffered;
      if (ranges && ranges.length > 0) {
        const now = Number.isFinite(this.video.currentTime) ? this.video.currentTime : this.initialOffsetSec;
        for (let i = 0; i < ranges.length; i += 1) {
          if (now >= ranges.start(i) - 0.5 && now <= ranges.end(i) + 0.5) {
            return Math.max(0, ranges.end(i) - now);
          }
        }
        const maxEnd = ranges.end(ranges.length - 1);
        return Math.max(0, maxEnd - Math.max(this.initialOffsetSec, now));
      }
    } catch {
      /* ignore */
    }
    const posRelSec = Math.max(0, (this.getPositionMs() - this.baseMs) / 1000);
    return Math.max(0, fallbackEndSec - posRelSec);
  }

  /** Drop already-played media so the SourceBuffer quota is freed (best effort). */
  _trimSourceBuffer(sb) {
    return new Promise((resolve) => {
      try {
        if (!sb || sb.updating || sb.buffered.length === 0) {
          resolve();
          return;
        }
        const start = sb.buffered.start(0);
        const keepFrom = Math.max(start + 0.5, (this.video.currentTime || 0) - 15);
        if (keepFrom <= start + 1) {
          resolve();
          return;
        }
        let settled = false;
        let timer = 0;
        const done = () => {
          if (settled) return;
          settled = true;
          clearTimeout(timer);
          sb.removeEventListener('updateend', done);
          resolve();
        };
        sb.addEventListener('updateend', done, { once: true });
        timer = setTimeout(done, 1200);
        sb.remove(start, keepFrom);
      } catch {
        resolve();
      }
    });
  }
}

export default MseLoader;
