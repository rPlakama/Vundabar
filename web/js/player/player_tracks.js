// Vundabar Web Shell — subtitle track controller (VTTCue + lazy JASSUB + burn-in).
//
// Replaces `<track src>` elements:
//   - WebVTT/SRT tracks: `fetch` with retry/backoff (`subtitle_fetch.js`) ->
//     `parseWebVtt` -> `video.addTextTrack('subtitles', label, lang)` +
//     `new VTTCue(...)`. Abortable on track switch/exit; transient failures
//     never permanently lock a track out (re-selecting or `setTracks` retries).
//   - ASS/SSA tracks: fetch raw ASS (`raw_url || url + '?format=raw'`) and
//     render through lazily loaded `AssRenderer` (jassub); on any ASS failure
//     automatically fall back to WebVTT cues from `track.url`.
//   - Image tracks (`requires_burn_in`): never fetched / no text track; the
//     engine renegotiates a server-side burn-in transcode and only records the
//     selected index here.
//
// Public contract:
//   new TrackController(video, { onError, onLoading, loadAssRenderer?,
//     fetchImpl?, sleepImpl?, fonts?, loadModule?, assReadyTimeoutMs? })
//   controller.setTracks(tracks, selected, { fonts }?) -> normalized selected
//   controller.select(index) -> normalized selected (same index = no-op)
//   controller.clear(), controller.setCueOffset(ms), controller.destroy()
//   properties: errors (Map<index, message>), loading (Set<index>), selected
//
// `onError(index, message)` fires once per failed load; `onLoading(index, bool)`
// brackets real text/ASS loading only (burn-in and Off never set loading).
// Every load is epoch-guarded: switching tracks aborts the old fetch and late
// results/failures are discarded.

import { AssRenderer, normalizeFontUrls } from './ass_renderer.js';
import {
  SUBTITLE_FETCH_ATTEMPTS,
  SUBTITLE_FETCH_BASE_DELAY_MS,
  SubtitleFetchError,
  buildVttCues,
  fetchTextWithRetry,
  isAbortError,
  parseWebVtt,
} from './subtitle_fetch.js';

export { applyCueOffset, applyOffsetToCues, buildVttCues, parseWebVtt } from './subtitle_fetch.js';

export const CUE_OFFSET_LIMIT_MS = 10_000;
export const CUE_OFFSET_STEP_MS = 100;

const VTT_ALIGN_VALUES = new Set(['start', 'center', 'end', 'left', 'right']);
const VTT_LINE_ALIGN_VALUES = new Set(['start', 'center', 'end']);
const VTT_POSITION_ALIGN_VALUES = new Set(['start', 'center', 'end', 'auto', 'line-left', 'line-right']);
const PERCENT_RE = /^(-?\d+(?:\.\d+)?)%$/;
const NUMBER_RE = /^-?\d+(?:\.\d+)?$/;

export function normalizeLang(language) {
  const raw = String(language || '').trim().replace(/_/g, '-');
  return /^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$/.test(raw) ? raw : 'und';
}

export function normalizeSubtitleIndex(value) {
  if (value === null || value === undefined || value === '') return null;
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
}

/** Clamp to ±10 s and round to 100 ms steps; non-finite values reset to 0. */
export function normalizeCueOffset(offsetMs) {
  const raw = Number(offsetMs);
  if (!Number.isFinite(raw)) return 0;
  const rounded = Math.round(raw / CUE_OFFSET_STEP_MS) * CUE_OFFSET_STEP_MS;
  const clamped = Math.min(CUE_OFFSET_LIMIT_MS, Math.max(-CUE_OFFSET_LIMIT_MS, rounded));
  return clamped === 0 ? 0 : clamped;
}

export function isAssCodec(codec) {
  const value = String(codec || '').trim().toLowerCase();
  return value === 'ass' || value === 'ssa';
}

/** `'burn-in'` (image subtitles) takes precedence over ASS codec detection. */
export function trackKind(track) {
  if (!track || typeof track !== 'object') return 'vtt';
  if (track.requires_burn_in) return 'burn-in';
  if (isAssCodec(track.codec)) return 'ass';
  return 'vtt';
}

/** Raw ASS source URL: server-provided `raw_url`, else `<url>?format=raw`. */
export function assRawUrl(track) {
  if (!track || typeof track !== 'object') return '';
  const raw = typeof track.raw_url === 'string' ? track.raw_url.trim() : '';
  if (raw) return raw;
  const base = typeof track.url === 'string' ? track.url.trim() : '';
  if (!base) return '';
  return base.includes('?') ? `${base}&format=raw` : `${base}?format=raw`;
}

/** User-facing track label (title, then language, then stream index). */
export function subtitleTrackLabel(track) {
  const title = track && track.title ? String(track.title).trim() : '';
  if (title) return title;
  const language = track && track.language ? String(track.language).trim() : '';
  if (language) return language;
  const index = track && track.index !== undefined && track.index !== null ? track.index : '';
  return `Subtitle ${index}`.trim();
}

function describeFailure(error) {
  if (!error) return '';
  if (error.kind === 'http') {
    if (error.status) return `HTTP ${error.status}`;
    if (error.details && error.details.reason === 'missing-url') return 'missing source';
    return 'request failed';
  }
  if (error.kind === 'network') return 'network error';
  if (error.kind === 'abort' || error.name === 'AbortError') return 'cancelled';
  return '';
}

/**
 * Build the `errors` Map / notice message for a failed subtitle load. Never
 * includes the request URL; ASS failures note that the WebVTT fallback failed.
 */
export function formatSubtitleErrorMessage(label, error, { assError } = {}) {
  const base = `Subtitle track "${label}" could not be loaded`;
  const detail = describeFailure(error);
  if (assError) {
    const assDetail = describeFailure(assError);
    const fallbackDetail = detail || 'WebVTT fallback failed';
    // Only spell out the ASS failure detail when it differs from the fallback
    // failure (e.g. raw ASS 404 + VTT 404 would otherwise read "HTTP 404; HTTP 404").
    const assPart = assDetail && assDetail !== detail ? `ASS failed: ${assDetail}` : 'ASS failed';
    return `${base} (${assPart}; ${fallbackDetail}).`;
  }
  return detail ? `${base} (${detail}).` : `${base}.`;
}

function missingSourceError() {
  return new SubtitleFetchError('Subtitle source URL is missing.', {
    kind: 'http',
    status: null,
    details: { reason: 'missing-url', attempts: 0, retries: 0, retryable: false },
  });
}

function normalizeTrackList(subtitleTracks) {
  const list = Array.isArray(subtitleTracks) ? subtitleTracks : [];
  const out = [];
  for (const track of list) {
    if (!track || typeof track !== 'object') continue;
    const index = Number(track.index);
    if (!Number.isFinite(index) || index < 0) continue;
    out.push(track);
  }
  return out;
}

function normalizeSelection(tracks, value) {
  const index = normalizeSubtitleIndex(value);
  if (index === null) return null;
  return tracks.some((track) => Number(track.index) === index) ? index : null;
}

function destroyRenderer(renderer) {
  if (renderer && typeof renderer.destroy === 'function') {
    try {
      const result = renderer.destroy();
      if (result && typeof result.catch === 'function') result.catch(() => {});
    } catch {
      /* teardown must never throw */
    }
  }
}

function setTrackMode(track, mode) {
  if (!track) return;
  try {
    track.mode = mode;
  } catch {
    /* ignore */
  }
}

function createVttCue(startTime, endTime, text) {
  const Ctor = globalThis.VTTCue || globalThis.TextTrackCue;
  if (typeof Ctor === 'function') {
    try {
      return new Ctor(startTime, endTime, text);
    } catch {
      /* fall through to a plain record for stub tracks */
    }
  }
  return { startTime, endTime, text };
}

function addCueToTrack(track, cue) {
  if (!track || !cue) return false;
  try {
    if (typeof track.addCue === 'function') {
      track.addCue(cue);
      return true;
    }
    if (track.cues && typeof track.cues.push === 'function') {
      track.cues.push(cue);
      return true;
    }
  } catch {
    /* ignore */
  }
  return false;
}

function clearTextTrackCues(track) {
  if (!track) return;
  try {
    let guard = 0;
    while (track.cues && track.cues.length > 0 && guard < 100_000) {
      guard += 1;
      const before = track.cues.length;
      const cue = track.cues[before - 1];
      if (typeof track.removeCue === 'function') track.removeCue(cue);
      else if (Array.isArray(track.cues)) track.cues.pop();
      else break;
      if (track.cues && track.cues.length >= before) break;
    }
  } catch {
    /* ignore */
  }
}

/** Map WebVTT cue settings onto VTTCue properties (best effort per browser). */
function applyCueSettings(cue, settings) {
  if (!cue || !settings) return;
  for (const token of String(settings).trim().split(/\s+/)) {
    const split = token.indexOf(':');
    if (split <= 0) continue;
    const key = token.slice(0, split);
    const value = token.slice(split + 1);
    try {
      if (key === 'align') {
        const next = value === 'middle' ? 'center' : value;
        if (VTT_ALIGN_VALUES.has(next)) cue.align = next;
      } else if (key === 'line') {
        const pct = PERCENT_RE.exec(value);
        const num = NUMBER_RE.exec(value);
        if (pct) {
          if ('snapToLines' in cue) cue.snapToLines = false;
          cue.line = Number(pct[1]);
        } else if (num) {
          if ('snapToLines' in cue) cue.snapToLines = true;
          cue.line = Number(value);
        }
      } else if (key === 'lineAlign') {
        if (VTT_LINE_ALIGN_VALUES.has(value)) cue.lineAlign = value;
      } else if (key === 'position') {
        const pct = PERCENT_RE.exec(value);
        if (pct) cue.position = Number(pct[1]);
      } else if (key === 'positionAlign') {
        if (VTT_POSITION_ALIGN_VALUES.has(value)) cue.positionAlign = value;
      } else if (key === 'size') {
        const pct = PERCENT_RE.exec(value);
        if (pct) cue.size = Number(pct[1]);
      } else if (key === 'vertical') {
        if (value === 'rl' || value === 'lr') cue.vertical = value;
      }
    } catch {
      /* unsupported VTTCue property on this browser */
    }
  }
}

export class TrackController {
  /**
   * @param {HTMLVideoElement} video
   * @param {{
   *   onError?: (index: number, message: string) => void,
   *   onLoading?: (index: number, loading: boolean) => void,
   *   loadAssRenderer?: (params: {video: any, subContent: string, fontUrls: string[], offsetMs: number}) => Promise<any>,
   *   fetchImpl?: typeof fetch,
   *   sleepImpl?: (ms: number, signal?: AbortSignal) => Promise<void>,
   *   fonts?: any[],
   *   loadModule?: () => Promise<any>,
   *   assReadyTimeoutMs?: number,
   * }} options
   */
  constructor(video, options = {}) {
    const {
      onError,
      onLoading,
      loadAssRenderer,
      fetchImpl,
      sleepImpl,
      fonts,
      loadModule,
      assReadyTimeoutMs,
      preferPlainSubtitles = false,
      subtitlePosition = 'bottom',
    } = options || {};
    this.video = video || null;
    this.tracks = [];
    this.selected = null;
    this.errors = new Map();
    this.loading = new Set();
    this.cueOffsetMs = 0;
    this._preferPlainSubtitles = !!preferPlainSubtitles;
    this._subtitlePosition = subtitlePosition === 'top' || subtitlePosition === 'lower' ? subtitlePosition : 'bottom';
    this._onError = typeof onError === 'function' ? onError : () => {};
    this._onLoading = typeof onLoading === 'function' ? onLoading : () => {};
    this._fetchImpl = typeof fetchImpl === 'function' ? fetchImpl : undefined;
    this._sleepImpl = typeof sleepImpl === 'function' ? sleepImpl : undefined;
    this._fontUrls = normalizeFontUrls(fonts);
    this._assModuleOptions = {
      loadModule: typeof loadModule === 'function' ? loadModule : undefined,
      readyTimeoutMs: assReadyTimeoutMs,
    };
    this._loadAssRenderer =
      typeof loadAssRenderer === 'function'
        ? loadAssRenderer
        : (params) => this._defaultLoadAssRenderer(params);
    this._textTracks = new Map();
    this._activeVtt = null;
    this._activeAss = null;
    this._activeAssIndex = null;
    this._abort = null;
    this._epoch = 0;
    this._destroyed = false;
  }

  /** Update the ASS font URL list (accepts `PlaybackInfo.fonts` or URL strings). */
  setFonts(fontUrls) {
    this._fontUrls = normalizeFontUrls(fontUrls);
    return this._fontUrls;
  }

  /**
   * Replace the subtitle track list and selection. Resets errors/loading and
   * stops any previous fetch/renderer before loading the selected text/ASS
   * track (burn-in and Off never load). Returns the normalized selection.
   */
  setTracks(subtitleTracks, selected, options = {}) {
    if (this._destroyed) return null;
    if (Array.isArray(options)) this.setFonts(options);
    else if (options && typeof options === 'object' && Object.prototype.hasOwnProperty.call(options, 'fonts')) {
      this.setFonts(options.fonts);
    }
    this._cancelActive();
    this.tracks = normalizeTrackList(subtitleTracks);
    this.errors.clear();
    this.selected = normalizeSelection(this.tracks, selected);
    if (this.selected !== null) this._startSelected();
    return this.selected;
  }

  /**
   * Select a track by stream index (or `null`/invalid for Off). Burn-in indices
   * are accepted without fetching/rendering. Selecting an already-rendering or
   * loading track is a no-op (never refetches); selecting a failed/unrendered
   * text or ASS track retries it (transient failures never lock a track out).
   * Returns the normalized selection.
   */
  select(index, options = {}) {
    if (this._destroyed) return null;
    const fontsProvided =
      options && typeof options === 'object' && !Array.isArray(options) && Object.prototype.hasOwnProperty.call(options, 'fonts');
    if (fontsProvided) {
      this.setFonts(options.fonts);
    }
    const target = normalizeSelection(this.tracks, index);
    if (target === this.selected) {
      // Re-selecting a text/ASS track that previously failed (or that is
      // selected but no longer rendering and not loading) retries it: transient
      // failures must never permanently lock a track out. Burn-in tracks are
      // passive (the engine renegotiates) and never start a load here.
      const current = target === null ? null : this.tracks.find((entry) => Number(entry.index) === target) || null;
      const rendering =
        target !== null &&
        ((this._activeVtt !== null && Number(this._activeVtt.index) === target) ||
          (this._activeAss !== null && this._activeAssIndex === target));
      if (target !== null && trackKind(current) !== 'burn-in' && !this.loading.has(target) && (this.errors.has(target) || !rendering)) {
        this._cancelActive();
        this._startSelected();
      } else {
        this._applyTextModes();
      }
      return target;
    }
    const nextTrack = target === null ? null : this.tracks.find((entry) => Number(entry.index) === target) || null;
    const preserveAss = !fontsProvided && nextTrack !== null && trackKind(nextTrack) === 'ass' && this._canReuseActiveAss();
    this._cancelActive({ preserveAss });
    this.selected = target;
    if (target !== null) this._startSelected();
    return target;
  }

  /** Stop fetches/rendering and turn subtitles off while keeping the track list. */
  clear() {
    if (this._destroyed) return;
    this._cancelActive();
    this.selected = null;
  }

  /**
   * Shift cue timing (positive = subtitles later) by at most ±10 s in 100 ms
   * steps. Rebuilds the active VTT cues and updates the ASS renderer offset.
   * @returns {number} clamped offset in ms
   */
  setCueOffset(offsetMs) {
    const next = normalizeCueOffset(offsetMs);
    this.cueOffsetMs = next;
    if (!this._destroyed) {
      if (this._activeVtt) this._rebuildActiveVtt();
      if (this._activeAss) this._applyAssOffset(this._activeAss, next);
    }
    return next;
  }

  /**
   * Synchronize the currently rendered subtitle track (ASS or WebVTT) to the
   * video's live playback position so newly applied tracks match the content
   * immediately (even while paused or right after a seek).
   */
  sync() {
    if (this._destroyed) return false;
    if (this._activeAss) {
      if (typeof this._activeAss.syncToMedia === 'function') {
        return !!this._activeAss.syncToMedia();
      }
      this._applyAssOffset(this._activeAss, this.cueOffsetMs);
      return true;
    }
    if (this._activeVtt) {
      const entry = this._textTracks.get(this._activeVtt.index);
      if (entry && entry.track) {
        // Flipping hidden -> showing forces browsers to re-evaluate cues that
        // span the current `video.currentTime` without waiting for a seek.
        setTrackMode(entry.track, 'hidden');
        setTrackMode(entry.track, 'showing');
        return true;
      }
    }
    return false;
  }

  /** Stop everything and release tracks/errors/loading; callbacks are muted. */
  destroy() {
    if (this._destroyed) return;
    this._destroyed = true;
    this._cancelActive({ notify: false });
    this.tracks = [];
    this.errors.clear();
    this.loading.clear();
    this.selected = null;
    this._activeVtt = null;
    this._activeAss = null;
    this._activeAssIndex = null;
    this._textTracks.clear();
  }

  // --- Internal loading ------------------------------------------------------

  _defaultLoadAssRenderer({ video, subContent, fontUrls, offsetMs, signal }) {
    const renderer = new AssRenderer(this._assModuleOptions);
    return renderer.load({ video, subContent, fontUrls, offsetMs, signal }).then(() => renderer);
  }

  _startSelected() {
    const index = this.selected;
    if (index === null) return;
    const track = this.tracks.find((entry) => Number(entry.index) === index);
    if (!track) return;
    const kind = trackKind(track);
    if (kind === 'burn-in') return; // engine renegotiates; no fetch / text track
    const epoch = this._epoch;
    this._abort = typeof AbortController === 'function' ? new AbortController() : null;
    this.errors.delete(index);
    this.loading.add(index);
    this._notifyLoading(index, true);
    if (epoch !== this._epoch || this._destroyed) return;
    if (kind === 'ass' && !this._preferPlainSubtitles) void this._loadAss(index, track, epoch);
    else void this._loadVtt(index, track, epoch);
  }

  async _loadVtt(index, track, epoch) {
    const signal = this._abort ? this._abort.signal : undefined;
    try {
      const url = typeof track.url === 'string' ? track.url.trim() : '';
      if (!url) throw missingSourceError();
      const text = await fetchTextWithRetry(url, {
        attempts: SUBTITLE_FETCH_ATTEMPTS,
        baseDelayMs: SUBTITLE_FETCH_BASE_DELAY_MS,
        signal,
        fetchImpl: this._fetchImpl,
        sleepImpl: this._sleepImpl,
      });
      if (epoch !== this._epoch || this._destroyed) return;
      const parsed = parseWebVtt(text);
      const cues = buildVttCues(parsed, this.cueOffsetMs);
      this._showVttCues(index, track, parsed, cues);
      this._finishLoading(index, epoch);
    } catch (error) {
      this._handleLoadFailure(index, track, epoch, error);
    }
  }

  async _loadAss(index, track, epoch) {
    const signal = this._abort ? this._abort.signal : undefined;
    let assError = null;
    try {
      const rawUrl = assRawUrl(track);
      if (!rawUrl) throw missingSourceError();
      const rawText = await fetchTextWithRetry(rawUrl, {
        attempts: SUBTITLE_FETCH_ATTEMPTS,
        baseDelayMs: SUBTITLE_FETCH_BASE_DELAY_MS,
        signal,
        fetchImpl: this._fetchImpl,
        sleepImpl: this._sleepImpl,
      });
      if (epoch !== this._epoch || this._destroyed) return;
      const offsetAtStart = this.cueOffsetMs;
      if (this._canReuseActiveAss()) {
        try {
          await this._activeAss.setTrack(rawText, { offsetMs: offsetAtStart, signal });
          if (epoch !== this._epoch || this._destroyed) return;
          this._activeAssIndex = index;
          if (this.cueOffsetMs !== offsetAtStart) this._applyAssOffset(this._activeAss, this.cueOffsetMs);
          else this.sync();
          this._finishLoading(index, epoch);
          return;
        } catch (reuseError) {
          if (epoch !== this._epoch || this._destroyed) return;
          if (isAbortError(reuseError)) {
            this._finishLoading(index, epoch);
            return;
          }
          // Worker crashed or rejected swap: tear down and fall back to a fresh instance.
          this._destroyAssRenderer();
        }
      } else if (this._activeAss) {
        this._destroyAssRenderer();
      }
      const renderer = await this._loadAssRenderer({
        video: this.video,
        subContent: rawText,
        fontUrls: this._fontUrls.slice(),
        offsetMs: offsetAtStart,
        signal,
      });
      if (epoch !== this._epoch || this._destroyed) {
        destroyRenderer(renderer);
        return;
      }
      if (!renderer || typeof renderer !== 'object') throw new Error('ASS renderer was not created.');
      this._activeAss = renderer;
      this._activeAssIndex = index;
      if (this.cueOffsetMs !== offsetAtStart) this._applyAssOffset(renderer, this.cueOffsetMs);
      else this.sync();
      this._finishLoading(index, epoch);
      return;
    } catch (error) {
      if (epoch !== this._epoch || this._destroyed) return;
      if (isAbortError(error)) {
        this._finishLoading(index, epoch);
        return;
      }
      this._destroyAssRenderer();
      assError = error;
    }
    // ASS failed (raw fetch or jassub init): fall back to WebVTT cues.
    try {
      const url = typeof track.url === 'string' ? track.url.trim() : '';
      if (!url) throw missingSourceError();
      const text = await fetchTextWithRetry(url, {
        attempts: SUBTITLE_FETCH_ATTEMPTS,
        baseDelayMs: SUBTITLE_FETCH_BASE_DELAY_MS,
        signal: this._abort ? this._abort.signal : signal,
        fetchImpl: this._fetchImpl,
        sleepImpl: this._sleepImpl,
      });
      if (epoch !== this._epoch || this._destroyed) return;
      const parsed = parseWebVtt(text);
      const cues = buildVttCues(parsed, this.cueOffsetMs);
      this._showVttCues(index, track, parsed, cues);
      this._finishLoading(index, epoch);
    } catch (fallbackError) {
      this._handleLoadFailure(index, track, epoch, fallbackError, { assError });
    }
  }

  _handleLoadFailure(index, track, epoch, error, context) {
    if (epoch !== this._epoch || this._destroyed) return;
    if (isAbortError(error)) {
      this._finishLoading(index, epoch);
      return;
    }
    const message = formatSubtitleErrorMessage(subtitleTrackLabel(track), error, context);
    this.errors.set(index, message);
    this._activeVtt = null;
    this._applyTextModes();
    this._finishLoading(index, epoch);
    try {
      this._onError(index, message);
    } catch {
      /* a listener must never break subtitle state */
    }
  }

  // --- Internal rendering ----------------------------------------------------

  _showVttCues(index, track, parsed, cues) {
    const textTrack = this._ensureTextTrack(index, track);
    if (!textTrack) throw new Error('Subtitle text track could not be created.');
    this._activeVtt = null;
    for (const entry of this._textTracks.values()) {
      if (entry.track === textTrack) continue;
      clearTextTrackCues(entry.track);
      setTrackMode(entry.track, 'disabled');
    }
    this._replaceCues(textTrack, parsed, cues);
    this._activeVtt = { index, parsed };
    this._applyTextModes();
    this.sync();
  }

  _replaceCues(textTrack, parsed, cues) {
    // Put the track in `showing` before populating it: some engines ignore /
    // defer cue additions while mode is `disabled`, and the failure path
    // (`_handleLoadFailure`) re-disables every track via `_applyTextModes()`.
    setTrackMode(textTrack, 'showing');
    clearTextTrackCues(textTrack);
    const sourceCues = parsed && Array.isArray(parsed.cues) ? parsed.cues : [];
    let added = 0;
    for (let i = 0; i < cues.length; i += 1) {
      const built = cues[i];
      const cue = createVttCue(built.startTime, built.endTime, built.text);
      const source = sourceCues[i];
      if (source && source.settings) applyCueSettings(cue, source.settings);
      else if (this._subtitlePosition === 'top') applyCueSettings(cue, 'line:8%');
      else if (this._subtitlePosition === 'lower') applyCueSettings(cue, 'line:78%');
      if (addCueToTrack(textTrack, cue)) added += 1;
    }
    if (cues.length > 0 && added === 0) throw new Error('Subtitle cues could not be added.');
  }

  _rebuildActiveVtt() {
    const active = this._activeVtt;
    if (!active) return;
    const entry = this._textTracks.get(active.index);
    if (!entry || !entry.track) return;
    try {
      const cues = buildVttCues(active.parsed, this.cueOffsetMs);
      this._replaceCues(entry.track, active.parsed, cues);
    } catch {
      /* keep the track state consistent even if rebuilding fails */
    }
    this._applyTextModes();
  }

  _ensureTextTrack(index, track) {
    const label = subtitleTrackLabel(track);
    const language = normalizeLang(track.language);
    const existing = this._textTracks.get(index);
    if (existing && existing.track && existing.label === label && existing.lang === language) return existing.track;
    let textTrack = null;
    // Reuse a matching subtitle track left on the element (e.g. after an
    // engine re-creation) instead of accumulating disabled duplicates; there
    // is no standard API to remove TextTracks created via addTextTrack().
    try {
      const list = this.video && this.video.textTracks;
      const length = list ? Number(list.length) || 0 : 0;
      for (let i = 0; i < length; i += 1) {
        const candidate = list[i];
        if (!candidate || candidate.kind !== 'subtitles') continue;
        if (String(candidate.label || '') !== label) continue;
        const candidateLang = String(candidate.language || '');
        if (candidateLang && candidateLang !== language) continue;
        textTrack = candidate;
        break;
      }
    } catch {
      textTrack = null;
    }
    if (!textTrack) {
      try {
        if (this.video && typeof this.video.addTextTrack === 'function') {
          textTrack = this.video.addTextTrack('subtitles', label, language);
        }
      } catch {
        textTrack = null;
      }
    }
    if (!textTrack) {
      // Last resort for stub videos without addTextTrack(): match any caption
      // track with the same label.
      try {
        const list = this.video && this.video.textTracks;
        const length = list ? Number(list.length) || 0 : 0;
        for (let i = 0; i < length; i += 1) {
          const candidate = list[i];
          if (!candidate) continue;
          if ((candidate.kind === 'subtitles' || candidate.kind === 'captions') && String(candidate.label || '') === label) {
            textTrack = candidate;
            break;
          }
        }
      } catch {
        textTrack = null;
      }
    }
    if (!textTrack) return null;
    this._textTracks.set(index, { track: textTrack, label, lang: language });
    return textTrack;
  }

  _applyTextModes() {
    const activeIndex = this._activeVtt ? this._activeVtt.index : null;
    const activeEntry = activeIndex === null ? null : this._textTracks.get(activeIndex);
    const activeTrack = activeEntry ? activeEntry.track : null;
    for (const [index, entry] of this._textTracks) {
      setTrackMode(entry.track, activeTrack && Number(index) === Number(activeIndex) ? 'showing' : 'disabled');
    }
    // Any caption/subtitle track we did not create (e.g. a stale <track>) is disabled.
    try {
      const list = this.video && this.video.textTracks;
      const length = list ? Number(list.length) || 0 : 0;
      for (let i = 0; i < length; i += 1) {
        const candidate = list[i];
        if (!candidate || candidate === activeTrack) continue;
        if (candidate.kind === 'subtitles' || candidate.kind === 'captions') setTrackMode(candidate, 'disabled');
      }
    } catch {
      /* ignore */
    }
  }

  // --- Internal lifecycle ----------------------------------------------------

  _cancelActive({ notify = true, preserveAss = false } = {}) {
    this._epoch += 1;
    const abort = this._abort;
    this._abort = null;
    if (abort) {
      try {
        abort.abort();
      } catch {
        /* ignore */
      }
    }
    const pending = [...this.loading];
    this.loading.clear();
    if (notify && !this._destroyed) {
      for (const index of pending) this._notifyLoading(index, false);
    }
    this._activeVtt = null;
    if (!preserveAss) this._destroyAssRenderer();
    for (const entry of this._textTracks.values()) {
      clearTextTrackCues(entry.track);
      setTrackMode(entry.track, 'disabled');
    }
    this._applyTextModes();
  }

  _canReuseActiveAss() {
    const active = this._activeAss;
    if (!active || typeof active !== 'object' || typeof active.setTrack !== 'function') return false;
    return active.canReuseTrack !== false && active.isActive !== false;
  }

  _destroyAssRenderer() {
    const renderer = this._activeAss;
    this._activeAss = null;
    this._activeAssIndex = null;
    destroyRenderer(renderer);
  }

  _applyAssOffset(renderer, offsetMs) {
    if (!renderer) return;
    try {
      if (typeof renderer.setOffset === 'function') {
        const result = renderer.setOffset(offsetMs);
        if (result && typeof result.catch === 'function') result.catch(() => {});
        return;
      }
      renderer.timeOffset = offsetMs === 0 ? 0 : -offsetMs / 1000;
    } catch {
      /* ignore */
    }
  }

  _finishLoading(index, epoch) {
    if (epoch !== this._epoch || this._destroyed) return;
    if (this.loading.delete(index)) this._notifyLoading(index, false);
  }

  _notifyLoading(index, isLoading) {
    if (this._destroyed) return;
    try {
      this._onLoading(index, isLoading);
    } catch {
      /* a listener must never break subtitle state */
    }
  }
}

export default TrackController;
