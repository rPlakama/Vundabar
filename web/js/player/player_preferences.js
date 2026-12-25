// Vundabar Web Shell — Watch player preference storage.
//
// Account preferences (language/subtitle defaults + auto-play-next) live on
// the server and are cached per account in localStorage so playback starts
// without waiting on an extra round trip. Device preferences (volume, quality
// ceiling, subtitle timing/style) and the short-lived Up-Next track handoff
// stay in this browser/session only.

import { getAuthState } from '../core/api.js';
import {
  getPlaybackPreferences as fetchServerPreferences,
  savePlaybackPreferences as putServerPreferences,
} from '../spaces/watch/api_watch.js';

export const SUBTITLE_MODES = Object.freeze([
  { value: 'auto', label: 'Automatic (default or forced tracks)' },
  { value: 'always', label: 'Always show subtitles' },
  { value: 'forced', label: 'Forced subtitles only' },
  { value: 'off', label: 'Off' },
]);

export const SUBTITLE_STYLES = Object.freeze([
  { value: 'system', label: 'System default' },
  { value: 'large', label: 'Large' },
  { value: 'contrast', label: 'High contrast' },
]);

export const QUALITY_OPTIONS = Object.freeze([
  { value: 0, label: 'Original' },
  { value: 1080, label: 'Up to 1080p' },
  { value: 720, label: 'Up to 720p' },
  { value: 480, label: 'Up to 480p' },
]);

export const PLAYBACK_SPEEDS = Object.freeze([0.5, 0.75, 1, 1.25, 1.5, 2]);

export const DEFAULT_PLAYBACK_PREFERENCES = Object.freeze({
  audio_language: null,
  subtitle_language: null,
  subtitle_mode: 'auto',
  auto_play_next: true,
});

export const DEFAULT_DEVICE_PREFERENCES = Object.freeze({
  volume: 1,
  muted: false,
  qualityCap: 0,
  subtitleOffsetMs: 0,
  subtitleStyle: 'system',
});

const ACCOUNT_CACHE_PREFIX = 'vnd.playback.preferences.v1';
const DEVICE_KEY = 'vnd.player.device.v1';
const HANDOFF_KEY = 'vnd.player.track-handoff.v1';

let cachedPrefs = null;
let cachedAccount = null;

function storageAvailable(area) {
  try {
    return typeof area !== 'undefined' && area && typeof area.getItem === 'function';
  } catch {
    return false;
  }
}

function readJson(area, key) {
  if (!storageAvailable(area)) return null;
  try {
    const raw = area.getItem(key);
    return raw ? JSON.parse(raw) : null;
  } catch {
    return null;
  }
}

function writeJson(area, key, value) {
  if (!storageAvailable(area)) return;
  try {
    if (value === null || value === undefined) area.removeItem(key);
    else area.setItem(key, JSON.stringify(value));
  } catch {
    /* storage can be unavailable or full; preferences are best effort */
  }
}

function currentAccountId() {
  try {
    const state = getAuthState();
    return state && state.account && state.account.id ? String(state.account.id) : 'anonymous';
  } catch {
    return 'anonymous';
  }
}

function accountCacheKey(accountId) {
  return `${ACCOUNT_CACHE_PREFIX}:${accountId}`;
}

function localArea() {
  try {
    return typeof localStorage !== 'undefined' ? localStorage : null;
  } catch {
    return null;
  }
}

function sessionArea() {
  try {
    return typeof sessionStorage !== 'undefined' ? sessionStorage : null;
  } catch {
    return null;
  }
}

export function normalizeLanguage(value) {
  if (value === null || value === undefined) return null;
  const raw = String(value).trim().replace(/_/g, '-').toLowerCase();
  if (!raw) return null;
  if (raw.length > 35 || !/^[a-z]{2,8}(?:-[a-z0-9]{1,8})*$/.test(raw)) return null;
  return raw;
}

export function normalizeSubtitleMode(value) {
  const raw = String(value || '').toLowerCase();
  return SUBTITLE_MODES.some((mode) => mode.value === raw) ? raw : 'auto';
}

export function normalizePlaybackPreferences(raw) {
  const source = raw && typeof raw === 'object' ? raw : {};
  return {
    audio_language: normalizeLanguage(source.audio_language),
    subtitle_language: normalizeLanguage(source.subtitle_language),
    subtitle_mode: normalizeSubtitleMode(source.subtitle_mode),
    auto_play_next: source.auto_play_next === undefined ? true : !!source.auto_play_next,
  };
}

export function toEnginePreferences(preferences) {
  const prefs = normalizePlaybackPreferences(preferences);
  return {
    audioLanguage: prefs.audio_language,
    subtitleLanguage: prefs.subtitle_language,
    subtitleMode: prefs.subtitle_mode === 'auto' ? 'auto' : prefs.subtitle_mode,
  };
}

export function getCachedPlaybackPreferences() {
  const account = currentAccountId();
  if (cachedPrefs && cachedAccount === account) return cachedPrefs;
  const stored = readJson(localArea(), accountCacheKey(account));
  cachedPrefs = normalizePlaybackPreferences(stored || {});
  cachedAccount = account;
  return cachedPrefs;
}

function rememberPreferences(preferences, account) {
  cachedPrefs = normalizePlaybackPreferences(preferences);
  cachedAccount = account;
  writeJson(localArea(), accountCacheKey(account), cachedPrefs);
  return cachedPrefs;
}

function withTimeout(promise, timeoutMs) {
  const ms = Number(timeoutMs);
  if (!Number.isFinite(ms) || ms <= 0) return Promise.resolve(promise);
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('Playback preferences request timed out.')), ms);
    Promise.resolve(promise).then(
      (value) => {
        clearTimeout(timer);
        resolve(value);
      },
      (error) => {
        clearTimeout(timer);
        reject(error);
      },
    );
  });
}

async function fetchAndCache(timeoutMs) {
  const account = currentAccountId();
  const remote = await withTimeout(fetchServerPreferences(), timeoutMs);
  return rememberPreferences(remote, account);
}

/**
 * Load account preferences for playback. Cached/local values are returned
 * immediately and refreshed in the background; a first-time load waits at most
 * `timeoutMs` before falling back to defaults. Never throws.
 */
export async function loadPlaybackPreferences({ timeoutMs = 1500, force = false } = {}) {
  const account = currentAccountId();
  if (!force) {
    const ready = getCachedPlaybackPreferences();
    const stored = readJson(localArea(), accountCacheKey(account));
    if (stored) {
      void fetchAndCache(timeoutMs).catch(() => {});
      return ready;
    }
  }
  try {
    return await fetchAndCache(timeoutMs);
  } catch {
    return getCachedPlaybackPreferences();
  }
}

/** Force a server refresh (Settings page); falls back to cached/defaults. */
export async function refreshPlaybackPreferences({ timeoutMs = 5000 } = {}) {
  try {
    return await fetchAndCache(timeoutMs);
  } catch {
    return getCachedPlaybackPreferences();
  }
}

/** Persist to the server, updating the local cache only on success. Throws on rejection. */
export async function savePlaybackPreferences(preferences) {
  const normalized = normalizePlaybackPreferences(preferences);
  const saved = await putServerPreferences(normalized);
  return rememberPreferences(saved, currentAccountId());
}

export function getDevicePreferences() {
  const stored = readJson(localArea(), DEVICE_KEY);
  return normalizeDevicePreferences(stored || {});
}

export function normalizeDevicePreferences(raw) {
  const source = raw && typeof raw === 'object' ? raw : {};
  const volume = Number(source.volume);
  const quality = Number(source.qualityCap);
  const offset = Number(source.subtitleOffsetMs);
  return {
    volume: Number.isFinite(volume) ? Math.min(1, Math.max(0, volume)) : 1,
    muted: !!source.muted,
    qualityCap: QUALITY_OPTIONS.some((option) => option.value === quality) ? quality : 0,
    subtitleOffsetMs: Number.isFinite(offset) ? Math.min(10_000, Math.max(-10_000, Math.round(offset / 100) * 100)) : 0,
    subtitleStyle: SUBTITLE_STYLES.some((style) => style.value === source.subtitleStyle) ? source.subtitleStyle : 'system',
  };
}

export function updateDevicePreferences(patch = {}) {
  const next = normalizeDevicePreferences({ ...getDevicePreferences(), ...(patch || {}) });
  writeJson(localArea(), DEVICE_KEY, next);
  return next;
}

/**
 * Compose the track handoff for the next episode from carried prefs and the
 * viewer's manual choices. Only keys that were explicitly chosen/carried are
 * emitted so absent keys keep following account defaults.
 */
export function buildTrackHandoff({ carried = null, manualAudio = false, manualSubtitle = false, trackState = {} } = {}) {
  const out = carried && typeof carried === 'object' ? { ...carried } : {};
  const state = trackState && typeof trackState === 'object' ? trackState : {};
  if (manualAudio) {
    const stream = (state.audioStreams || []).find((entry) => entry && Number(entry.index) === Number(state.selectedAudio));
    out.audio_language = stream && stream.language ? String(stream.language) : null;
  }
  if (manualSubtitle) {
    if (state.selectedSubtitle === null || state.selectedSubtitle === undefined) {
      out.subtitle_mode = 'off';
    } else {
      const track = (state.subtitleTracks || []).find((entry) => entry && Number(entry.index) === Number(state.selectedSubtitle));
      if (track) {
        out.subtitle_language = track.language ? String(track.language) : null;
        out.subtitle_mode = track.is_forced && !track.is_default ? 'forced' : 'always';
      }
    }
  }
  return Object.keys(out).length ? out : null;
}

/** One-shot handoff for auto-advancing tracks to the next episode. */
export function writeTrackHandoff(handoff) {
  const source = handoff && typeof handoff === 'object' ? handoff : null;
  if (!source) {
    writeJson(sessionArea(), HANDOFF_KEY, null);
    return;
  }
  const out = {};
  if (Object.prototype.hasOwnProperty.call(source, 'audio_language')) {
    out.audio_language = normalizeLanguage(source.audio_language);
  }
  if (Object.prototype.hasOwnProperty.call(source, 'subtitle_language')) {
    out.subtitle_language = normalizeLanguage(source.subtitle_language);
  }
  if (Object.prototype.hasOwnProperty.call(source, 'subtitle_mode')) {
    out.subtitle_mode = normalizeSubtitleMode(source.subtitle_mode);
  }
  writeJson(sessionArea(), HANDOFF_KEY, Object.keys(out).length ? out : null);
}

export function consumeTrackHandoff() {
  const raw = readJson(sessionArea(), HANDOFF_KEY);
  writeJson(sessionArea(), HANDOFF_KEY, null);
  if (!raw || typeof raw !== 'object') return null;
  const out = {};
  if (Object.prototype.hasOwnProperty.call(raw, 'audio_language')) {
    out.audio_language = normalizeLanguage(raw.audio_language);
  }
  if (Object.prototype.hasOwnProperty.call(raw, 'subtitle_language')) {
    out.subtitle_language = normalizeLanguage(raw.subtitle_language);
  }
  if (Object.prototype.hasOwnProperty.call(raw, 'subtitle_mode')) {
    out.subtitle_mode = normalizeSubtitleMode(raw.subtitle_mode);
  }
  return Object.keys(out).length ? out : null;
}

export default loadPlaybackPreferences;
