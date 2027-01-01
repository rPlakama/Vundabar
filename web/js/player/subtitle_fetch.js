// Vundabar Web Shell — subtitle source fetching + WebVTT parsing.
//
// Shared by the WebVTT (`VTTCue`) and ASS (`jassub`) paths in `player_tracks.js`:
//   - `fetchTextWithRetry`: abortable fetch with exponential backoff for
//     transient failures (429/502/503/504 and network errors). Non-retryable
//     HTTP failures (e.g. 404) fail immediately. Error messages never include
//     the request URL.
//   - `parseWebVtt`: tolerant WebVTT parser (BOM, CRLF, optional cue id,
//     `hh:mm:ss.mmm` / `mm:ss.mmm`, settings, NOTE/STYLE/REGION blocks).
//   - `applyOffsetToCues` / `buildVttCues`: pure timing-offset helpers.
//
// Pure ES module with no DOM access so Node tests can exercise it directly.

export const SUBTITLE_FETCH_ATTEMPTS = 3;
export const SUBTITLE_FETCH_BASE_DELAY_MS = 300;
export const SUBTITLE_RETRY_BACKOFF_FACTOR = 3;
export const RETRYABLE_STATUSES = Object.freeze(new Set([429, 502, 503, 504]));

/** Structured fetch failure: `kind` is `'network' | 'http' | 'abort'`. */
export class SubtitleFetchError extends Error {
  constructor(message, { kind = 'network', status = null, details = {}, name } = {}) {
    super(message);
    this.name = name || (kind === 'abort' ? 'AbortError' : 'SubtitleFetchError');
    this.kind = kind;
    this.status = status === undefined ? null : status;
    this.details = details && typeof details === 'object' ? details : {};
  }
}

/** True for AbortError-shaped failures from fetch, DOMException or our helpers. */
export function isAbortError(error) {
  if (!error) return false;
  if (error.kind === 'abort') return true;
  if (error.name === 'AbortError') return true;
  if (error.code === 20) return true;
  return !!(error.error && error.error.name === 'AbortError');
}

function abortError(details = {}) {
  return new SubtitleFetchError('Subtitle request was cancelled.', {
    kind: 'abort',
    status: null,
    details,
    name: 'AbortError',
  });
}

/** Abort-aware sleep used between retry attempts. */
export function sleepWithSignal(ms, signal) {
  return new Promise((resolve, reject) => {
    if (signal && signal.aborted) {
      reject(abortError());
      return;
    }
    let timer = 0;
    const cleanup = () => {
      try {
        if (signal && typeof signal.removeEventListener === 'function') {
          signal.removeEventListener('abort', onAbort);
        }
      } catch {
        /* ignore */
      }
    };
    const onAbort = () => {
      clearTimeout(timer);
      cleanup();
      reject(abortError());
    };
    timer = setTimeout(() => {
      cleanup();
      resolve();
    }, Math.max(0, Number(ms) || 0));
    try {
      if (signal && typeof signal.addEventListener === 'function') {
        signal.addEventListener('abort', onAbort, { once: true });
      }
    } catch {
      /* ignore */
    }
  });
}

async function waitBeforeRetry(sleepImpl, delayMs, signal, attempt) {
  if (signal && signal.aborted) throw abortError({ attempts: attempt, retries: attempt - 1 });
  try {
    await sleepImpl(delayMs, signal);
  } catch (error) {
    if (isAbortError(error) || (signal && signal.aborted)) {
      throw abortError({ attempts: attempt, retries: attempt - 1 });
    }
    throw error;
  }
  if (signal && signal.aborted) throw abortError({ attempts: attempt, retries: attempt - 1 });
}

/**
 * Fetch a subtitle document as text with retry/backoff.
 *
 * Retries 429/502/503/504 and network/body-read failures up to `attempts`
 * total attempts with delays `baseDelayMs * 3^(attempt-1)` (default 300/900ms).
 * Other HTTP statuses fail immediately. Aborting rejects with an `AbortError`
 * (`kind: 'abort'`).
 */
export async function fetchTextWithRetry(url, options = {}) {
  const {
    attempts = SUBTITLE_FETCH_ATTEMPTS,
    signal,
    baseDelayMs = SUBTITLE_FETCH_BASE_DELAY_MS,
    fetchImpl,
    sleepImpl,
  } = options || {};
  const target = typeof url === 'string' ? url.trim() : '';
  if (!target) {
    throw new SubtitleFetchError('Subtitle source URL is missing.', {
      kind: 'http',
      status: null,
      details: { reason: 'missing-url', attempts: 0, retries: 0, retryable: false },
    });
  }
  const doFetch =
    typeof fetchImpl === 'function'
      ? fetchImpl
      : typeof globalThis.fetch === 'function'
        ? globalThis.fetch.bind(globalThis)
        : null;
  if (!doFetch) {
    throw new SubtitleFetchError('Subtitle request failed: fetch is unavailable.', {
      kind: 'network',
      status: null,
      details: { reason: 'fetch-unavailable', attempts: 0, retries: 0, retryable: true },
    });
  }
  const doSleep = typeof sleepImpl === 'function' ? sleepImpl : sleepWithSignal;
  const totalAttempts = Math.max(1, Math.floor(Number(attempts) || 1));
  const base = Number.isFinite(Number(baseDelayMs)) ? Math.max(0, Number(baseDelayMs)) : SUBTITLE_FETCH_BASE_DELAY_MS;
  let lastError = null;
  let attemptsMade = 0;

  for (let attempt = 1; attempt <= totalAttempts; attempt += 1) {
    attemptsMade = attempt;
    if (signal && signal.aborted) throw abortError({ attempts: attempt - 1, retries: attempt - 1 });
    const init = { credentials: 'same-origin', signal };
    let response;
    try {
      response = await doFetch(target, init);
    } catch (error) {
      if (isAbortError(error) || (signal && signal.aborted)) {
        throw abortError({ attempts: attempt, retries: attempt - 1 });
      }
      lastError = new SubtitleFetchError('Subtitle request failed due to a network error.', {
        kind: 'network',
        status: null,
        details: { attempts: attempt, retries: attempt - 1, retryable: true },
      });
      if (attempt >= totalAttempts) break;
      await waitBeforeRetry(doSleep, base * SUBTITLE_RETRY_BACKOFF_FACTOR ** (attempt - 1), signal, attempt);
      continue;
    }

    if (!response) {
      lastError = new SubtitleFetchError('Subtitle request returned no response.', {
        kind: 'network',
        status: null,
        details: { attempts: attempt, retries: attempt - 1, retryable: true },
      });
      if (attempt >= totalAttempts) break;
      await waitBeforeRetry(doSleep, base * SUBTITLE_RETRY_BACKOFF_FACTOR ** (attempt - 1), signal, attempt);
      continue;
    }

    const status = Number(response.status);
    const ok =
      typeof response.ok === 'boolean'
        ? response.ok
        : Number.isFinite(status) && status >= 200 && status < 300;
    if (ok) {
      try {
        const text = await response.text();
        return typeof text === 'string' ? text : text === null || text === undefined ? '' : String(text);
      } catch (error) {
        if (isAbortError(error) || (signal && signal.aborted)) {
          throw abortError({ attempts: attempt, retries: attempt - 1 });
        }
        lastError = new SubtitleFetchError('Subtitle response could not be read.', {
          kind: 'network',
          status: null,
          details: { attempts: attempt, retries: attempt - 1, retryable: true },
        });
        if (attempt >= totalAttempts) break;
        await waitBeforeRetry(doSleep, base * SUBTITLE_RETRY_BACKOFF_FACTOR ** (attempt - 1), signal, attempt);
        continue;
      }
    }

    const httpStatus = Number.isFinite(status) ? status : null;
    const retryable = httpStatus !== null && RETRYABLE_STATUSES.has(httpStatus);
    lastError = new SubtitleFetchError(`Subtitle request failed with HTTP ${httpStatus === null ? 'error' : httpStatus}.`, {
      kind: 'http',
      status: httpStatus,
      details: { attempts: attempt, retries: attempt - 1, retryable },
    });
    if (!retryable || attempt >= totalAttempts) break;
    await waitBeforeRetry(doSleep, base * SUBTITLE_RETRY_BACKOFF_FACTOR ** (attempt - 1), signal, attempt);
  }

  if (lastError) {
    lastError.details = {
      ...lastError.details,
      attempts: attemptsMade,
      retries: Math.max(0, attemptsMade - 1),
      retryable: lastError.kind === 'network' ? true : RETRYABLE_STATUSES.has(lastError.status),
    };
    throw lastError;
  }
  throw new SubtitleFetchError('Subtitle request failed.', {
    kind: 'network',
    status: null,
    details: { attempts: attemptsMade, retries: Math.max(0, attemptsMade - 1), retryable: true },
  });
}

// --- WebVTT parsing ---------------------------------------------------------

const TIMESTAMP_PATTERN = '(?:(\\d+):)?(\\d{1,3}):(\\d{2})[.,](\\d{1,3})';
const TIMING_LINE_RE = new RegExp(
  `^[ \\t]*${TIMESTAMP_PATTERN}[ \\t]*-->[ \\t]*${TIMESTAMP_PATTERN}(?:[ \\t]+(.*?))?[ \\t]*$`,
);
const WEBVTT_HEADER_RE = /^WEBVTT(?:[ \t]|$)/;
const NOTE_BLOCK_RE = /^NOTE(?:[ \t]|$)/;
const STYLE_BLOCK_RE = /^STYLE(?:[ \t]|$)/;
const REGION_BLOCK_RE = /^REGION(?:[ \t]|$)/;
const HEADER_META_RE = /^(?:Kind|Language|Region|X-TIMESTAMP-MAP)[ \t]*[:=]/i;

function matchTimingLine(line) {
  return typeof line === 'string' ? TIMING_LINE_RE.exec(line) : null;
}

function isTimingLine(line) {
  return matchTimingLine(line) !== null;
}

function timestampToMs(hoursToken, minutesToken, secondsToken, fractionToken) {
  const hours = hoursToken === undefined ? null : Number(hoursToken);
  const minutes = Number(minutesToken);
  const seconds = Number(secondsToken);
  const fraction = String(fractionToken || '').padEnd(3, '0').slice(0, 3);
  const millis = Number(fraction);
  if (![minutes, seconds, millis].every(Number.isFinite)) return null;
  if (hours !== null && !Number.isFinite(hours)) return null;
  if (seconds > 59) return null;
  if (hours !== null && minutes > 59) return null;
  const totalSeconds = (hours || 0) * 3600 + minutes * 60 + seconds;
  return Math.round(totalSeconds * 1000 + millis);
}

function buildCue(lines, timingIndex, match) {
  if (!match) return null;
  const startMs = timestampToMs(match[1], match[2], match[3], match[4]);
  const endMs = timestampToMs(match[5], match[6], match[7], match[8]);
  if (startMs === null || endMs === null || endMs < startMs) return null;
  const payloadLines = lines.slice(timingIndex + 1).map((line) => line.replace(/[ \t]+$/g, ''));
  const text = payloadLines.join('\n').trim();
  if (!text) return null;
  return {
    startMs,
    endMs,
    text,
    settings: String(match[9] || '').trim(),
  };
}

function parseCueBlock(lines) {
  if (!Array.isArray(lines) || lines.length === 0) return null;
  const firstMatch = matchTimingLine(lines[0]);
  if (firstMatch) return buildCue(lines, 0, firstMatch);
  if (lines.length > 1) {
    const secondMatch = matchTimingLine(lines[1]);
    if (secondMatch) return buildCue(lines, 1, secondMatch);
  }
  return null;
}

function splitBlocks(text) {
  const normalized = String(text).replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n');
  const blocks = [];
  let current = [];
  for (const line of normalized.split('\n')) {
    if (line.trim() === '') {
      if (current.length) {
        blocks.push(current);
        current = [];
      }
    } else {
      current.push(line);
    }
  }
  if (current.length) blocks.push(current);
  return blocks;
}

/**
 * Parse WebVTT text into plain cue records.
 *
 * @param {string} text
 * @returns {{ cues: {startMs:number,endMs:number,text:string,settings:string}[], styles: string[] }}
 */
export function parseWebVtt(text) {
  const result = { cues: [], styles: [] };
  if (typeof text !== 'string' || !text.trim()) return result;
  let blocks;
  try {
    blocks = splitBlocks(text);
  } catch {
    return result;
  }
  for (const block of blocks) {
    if (!block.length) continue;
    const first = block[0].trim();
    if (NOTE_BLOCK_RE.test(first) || REGION_BLOCK_RE.test(first)) continue;
    if (STYLE_BLOCK_RE.test(first)) {
      const css = block.slice(1).join('\n').trim();
      if (css) result.styles.push(css);
      continue;
    }
    if (WEBVTT_HEADER_RE.test(first)) {
      // Usually the header is its own block; tolerate a missing blank line by
      // stripping the header line + metadata and looking for a cue underneath.
      const rest = block.slice(1);
      let i = 0;
      while (i < rest.length && !isTimingLine(rest[i]) && HEADER_META_RE.test(rest[i].trim())) i += 1;
      const cue = parseCueBlock(rest.slice(i));
      if (cue) result.cues.push(cue);
      continue;
    }
    const cue = parseCueBlock(block);
    if (cue) result.cues.push(cue);
  }
  return result;
}

/**
 * Shift parsed cue timings by `offsetMs` (positive = subtitles later), clamping
 * `startMs >= 0` and `endMs >= startMs`. Returns new cue objects.
 */
export function applyOffsetToCues(cues, offsetMs) {
  const list = Array.isArray(cues) ? cues : [];
  const raw = Number(offsetMs);
  const shift = Number.isFinite(raw) ? Math.round(raw) : 0;
  const out = [];
  for (const cue of list) {
    if (!cue || typeof cue !== 'object') continue;
    const start = Number(cue.startMs);
    const end = Number(cue.endMs);
    if (!Number.isFinite(start) || !Number.isFinite(end)) continue;
    const shiftedStart = Math.max(0, Math.round(start + shift));
    const shiftedEnd = Math.max(shiftedStart, Math.round(end + shift));
    out.push({ ...cue, startMs: shiftedStart, endMs: shiftedEnd });
  }
  return out;
}

/** Alias matching the `applyCueOffset` name used in the player contract. */
export { applyOffsetToCues as applyCueOffset };

/**
 * Build `{ startTime, endTime, text }` tuples in seconds for `VTTCue`.
 * @param {{cues?: any[]}|any[]} parsed
 * @param {number} [offsetMs]
 */
export function buildVttCues(parsed, offsetMs = 0) {
  const cues = Array.isArray(parsed) ? parsed : parsed && Array.isArray(parsed.cues) ? parsed.cues : [];
  return applyOffsetToCues(cues, offsetMs).map((cue) => ({
    startTime: cue.startMs / 1000,
    endTime: cue.endMs / 1000,
    text: cue.text,
  }));
}
