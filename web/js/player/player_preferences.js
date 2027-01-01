// Vundabar Web Shell — Watch player preference storage.
//
// Account preferences (language/subtitle defaults + auto-play-next) and
// subtitle appearance styles synchronize via `preferences_sync`
// (`GET|PATCH /api/v1/account/preferences`) and are cached per account for
// instant startup. Strictly device-local playback settings (volume, muted,
// quality ceiling, subtitle timing offset) stay in `vnd.player.device.v1`,
// and the short-lived Up-Next track handoff stays in sessionStorage.

import { getAuthState } from '../core/api.js';
import {
  getCachedPreferencesSnapshot,
  pullPreferences,
  queuePatch,
  registerPreferenceListener,
} from '../core/preferences_sync.js';

export const SUBTITLE_MODES = Object.freeze([
  { value: 'auto', label: 'Default (default or forced tracks)', hint: 'Follows default and forced flags on each file, preferring your subtitle language.' },
  { value: 'smart', label: 'Smart (only for foreign audio)', hint: 'Loads subtitles in your preferred language whenever the audio is in a different language.' },
  { value: 'always', label: 'Always play subtitles', hint: 'Always enables a subtitle track in your preferred language (or the first available text track).' },
  { value: 'forced', label: 'Only forced subtitles', hint: 'Only enables tracks flagged as forced (for foreign dialogue and signs).' },
  { value: 'off', label: 'No subtitles', hint: 'Never enables subtitles automatically; you can still pick a track in the player.' },
]);

export const SUBTITLE_STYLES = Object.freeze([
  { value: 'system', label: 'System default' },
  { value: 'custom', label: 'Custom (appearance below)' },
  { value: 'large', label: 'Large' },
  { value: 'contrast', label: 'High contrast' },
]);

export const SUBTITLE_TEXT_SIZES = Object.freeze([
  { value: 'smaller', label: 'Smaller' },
  { value: 'small', label: 'Small' },
  { value: 'normal', label: 'Normal' },
  { value: 'large', label: 'Large' },
  { value: 'extra_large', label: 'Extra large' },
]);

export const SUBTITLE_TEXT_WEIGHTS = Object.freeze([
  { value: 'normal', label: 'Normal' },
  { value: 'bold', label: 'Bold' },
]);

export const SUBTITLE_FONT_FAMILIES = Object.freeze([
  { value: 'default', label: 'Default (Sans-serif)' },
  { value: 'serif', label: 'Serif' },
  { value: 'mono', label: 'Monospace' },
  { value: 'casual', label: 'Casual / Rounded' },
]);

export const SUBTITLE_TEXT_COLORS = Object.freeze([
  { value: 'white', label: 'White' },
  { value: 'yellow', label: 'Yellow' },
  { value: 'cyan', label: 'Cyan' },
  { value: 'silver', label: 'Light gray' },
  { value: 'green', label: 'Green' },
]);

export const SUBTITLE_EDGE_STYLES = Object.freeze([
  { value: 'drop_shadow', label: 'Drop shadow' },
  { value: 'outline', label: 'Uniform outline' },
  { value: 'raised', label: 'Raised' },
  { value: 'depressed', label: 'Depressed' },
  { value: 'none', label: 'None' },
]);

export const SUBTITLE_BACKGROUNDS = Object.freeze([
  { value: 'none', label: 'Transparent (none)' },
  { value: 'semi', label: 'Semi-transparent black' },
  { value: 'black', label: 'Solid black' },
  { value: 'gray', label: 'Dark gray' },
]);

export const SUBTITLE_POSITIONS = Object.freeze([
  { value: 'bottom', label: 'Bottom (default)' },
  { value: 'lower', label: 'Slightly raised' },
  { value: 'top', label: 'Top' },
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
  subtitleTextSize: 'normal',
  subtitleTextWeight: 'normal',
  subtitleFontFamily: 'default',
  subtitleTextColor: 'white',
  subtitleEdgeStyle: 'drop_shadow',
  subtitleBackground: 'semi',
  subtitlePosition: 'bottom',
  preferPlainSubtitles: false,
});

const ACCOUNT_CACHE_PREFIX = 'vnd.playback.preferences.v1';
const DEVICE_KEY = 'vnd.player.device.v1';
const HANDOFF_KEY = 'vnd.player.track-handoff.v1';

// Strictly device-local keys: never synchronized across devices.
const DEVICE_ONLY_KEYS = Object.freeze(['volume', 'muted', 'qualityCap', 'subtitleOffsetMs']);
// Subtitle appearance mapping between local camelCase fields and server DTO snake_case fields.
const SUBTITLE_SYNC_MAP = Object.freeze([
  ['subtitleStyle', 'mode'],
  ['subtitleTextSize', 'text_size'],
  ['subtitleFontFamily', 'font_family'],
  ['subtitleTextWeight', 'text_weight'],
  ['subtitleTextColor', 'text_color'],
  ['subtitleEdgeStyle', 'edge_style'],
  ['subtitleBackground', 'background'],
  ['subtitlePosition', 'position'],
  ['preferPlainSubtitles', 'prefer_plain_subtitles'],
]);

let cachedPrefs = null;
let cachedAccount = null;
let syncListenersBound = false;

function ensureSyncListeners() {
  if (syncListenersBound) return;
  syncListenersBound = true;
  registerPreferenceListener('playback', applyRemotePlayback);
  registerPreferenceListener('subtitles', applyRemoteSubtitles);
}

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
  ensureSyncListeners();
  const account = currentAccountId();
  if (cachedPrefs && cachedAccount === account) return cachedPrefs;
  const synced = getCachedPreferencesSnapshot();
  if (synced && synced.playback && typeof synced.playback === 'object') {
    cachedPrefs = normalizePlaybackPreferences(synced.playback);
    cachedAccount = account;
    return cachedPrefs;
  }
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

function applyRemotePlayback(playbackDto) {
  if (!playbackDto || typeof playbackDto !== 'object') return;
  rememberPreferences(playbackDto, currentAccountId());
}

function applyRemoteSubtitles(subtitlesDto) {
  if (!subtitlesDto || typeof subtitlesDto !== 'object') return;
  // Preserve strictly device-local keys (`volume`, `muted`, `qualityCap`, `subtitleOffsetMs`).
  const current = normalizeDevicePreferences(readJson(localArea(), DEVICE_KEY) || {});
  const nextPatch = {};
  for (const [localKey, remoteKey] of SUBTITLE_SYNC_MAP) {
    if (Object.prototype.hasOwnProperty.call(subtitlesDto, remoteKey)) {
      nextPatch[localKey] = subtitlesDto[remoteKey];
    }
  }
  const next = normalizeDevicePreferences({ ...current, ...nextPatch });
  writeJson(localArea(), DEVICE_KEY, next);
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
  ensureSyncListeners();
  const account = currentAccountId();
  const snapshot = await withTimeout(pullPreferences(), timeoutMs);
  if (snapshot && snapshot.playback && typeof snapshot.playback === 'object') {
    return rememberPreferences(snapshot.playback, account);
  }
  return getCachedPlaybackPreferences();
}

/**
 * Load account preferences for playback. Cached/local values are returned
 * immediately and refreshed in the background via `preferences_sync`; a
 * first-time load waits at most `timeoutMs` before falling back to defaults.
 * Never throws.
 */
export async function loadPlaybackPreferences({ timeoutMs = 1500, force = false } = {}) {
  ensureSyncListeners();
  const account = currentAccountId();
  if (!force) {
    const ready = getCachedPlaybackPreferences();
    const synced = getCachedPreferencesSnapshot();
    const stored = readJson(localArea(), accountCacheKey(account));
    if ((synced && synced.playback) || stored) {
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

/** Force a server refresh via `preferences_sync` (Settings page); falls back to cached/defaults. */
export async function refreshPlaybackPreferences({ timeoutMs = 5000 } = {}) {
  try {
    return await fetchAndCache(timeoutMs);
  } catch {
    return getCachedPlaybackPreferences();
  }
}

/** Persist playback defaults immediately locally and queue a synced PATCH. */
export async function savePlaybackPreferences(preferences) {
  ensureSyncListeners();
  const normalized = normalizePlaybackPreferences(preferences);
  const remembered = rememberPreferences(normalized, currentAccountId());
  queuePatch({ playback: remembered });
  return remembered;
}

export function getDevicePreferences() {
  ensureSyncListeners();
  const rawDevice = normalizeDevicePreferences(readJson(localArea(), DEVICE_KEY) || {});
  const synced = getCachedPreferencesSnapshot();
  if (!synced || !synced.subtitles || typeof synced.subtitles !== 'object') {
    return rawDevice;
  }
  const merged = { ...rawDevice };
  for (const [localKey, remoteKey] of SUBTITLE_SYNC_MAP) {
    if (Object.prototype.hasOwnProperty.call(synced.subtitles, remoteKey)) {
      merged[localKey] = synced.subtitles[remoteKey];
    }
  }
  // Explicitly preserve strictly device-local keys from `vnd.player.device.v1`.
  for (const key of DEVICE_ONLY_KEYS) {
    merged[key] = rawDevice[key];
  }
  return normalizeDevicePreferences(merged);
}

function pickOption(options, value, fallback) {
  return options.some((opt) => opt.value === value) ? value : fallback;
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
    subtitleStyle: pickOption(SUBTITLE_STYLES, source.subtitleStyle, 'system'),
    subtitleTextSize: pickOption(SUBTITLE_TEXT_SIZES, source.subtitleTextSize, 'normal'),
    subtitleTextWeight: pickOption(SUBTITLE_TEXT_WEIGHTS, source.subtitleTextWeight, 'normal'),
    subtitleFontFamily: pickOption(SUBTITLE_FONT_FAMILIES, source.subtitleFontFamily, 'default'),
    subtitleTextColor: pickOption(SUBTITLE_TEXT_COLORS, source.subtitleTextColor, 'white'),
    subtitleEdgeStyle: pickOption(SUBTITLE_EDGE_STYLES, source.subtitleEdgeStyle, 'drop_shadow'),
    subtitleBackground: pickOption(SUBTITLE_BACKGROUNDS, source.subtitleBackground, 'semi'),
    subtitlePosition: pickOption(SUBTITLE_POSITIONS, source.subtitlePosition, 'bottom'),
    preferPlainSubtitles: !!source.preferPlainSubtitles,
  };
}

export function updateDevicePreferences(patch = {}) {
  ensureSyncListeners();
  const input = patch && typeof patch === 'object' ? patch : {};
  const next = normalizeDevicePreferences({ ...getDevicePreferences(), ...input });
  writeJson(localArea(), DEVICE_KEY, next);

  // Sync subtitle appearance styles only; keep volume/muted/qualityCap/subtitleOffsetMs local.
  const subtitlesPatch = {};
  for (const [localKey, remoteKey] of SUBTITLE_SYNC_MAP) {
    if (Object.prototype.hasOwnProperty.call(input, localKey)) {
      subtitlesPatch[remoteKey] = next[localKey];
    }
  }
  if (Object.keys(subtitlesPatch).length > 0) {
    queuePatch({ subtitles: subtitlesPatch });
  }
  return next;
}

ensureSyncListeners();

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
