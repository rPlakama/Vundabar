// Vundabar Web Shell — per-account synchronized user preferences client.
//
// Talks to `GET|PATCH /api/v1/account/preferences` with strong ETag caching
// (`If-None-Match` / `If-Match`), `base_revision` optimistic concurrency,
// 400ms debounced PATCH batching, conflict rebase retries (max 2), and
// per-account localStorage isolation so account A's cached/dirty preferences
// never leak into account B.

import { api, csrfToken, getAuthState } from './api.js';
import { CSRF_HEADER } from './api_helpers.js';

const PREFERENCES_URL = '/api/v1/account/preferences';
const CACHE_PREFIX = 'vundabar.prefs.v1:';
const DIRTY_PREFIX = 'vundabar.prefs.dirty.v1:';
const ETAG_PREFIX = 'vundabar.prefs.etag.v1:';

const SCHEMA_VERSION = 1;
const PATCH_DEBOUNCE_MS = 400;
const MAX_CONFLICT_RETRIES = 2;
const MAX_BODY_BYTES = 8 * 1024;
const STRICT_HEX_COLOR_RE = /^#[0-9a-f]{6}$/;
const LANG_TAG_RE = /^[a-z]{2,8}(?:-[a-z0-9]{1,8})*$/;

const VALID_THEME_MODES = new Set(['auto', 'dark', 'light']);
const VALID_SUBTITLE_MODES = new Set(['auto', 'smart', 'always', 'forced', 'off']);
const VALID_SUBTITLE_STYLE_MODES = new Set(['system', 'custom', 'large', 'contrast']);
const VALID_SUBTITLE_TEXT_SIZES = new Set(['smaller', 'small', 'normal', 'large', 'extra_large']);
const VALID_SUBTITLE_FONT_FAMILIES = new Set(['default', 'serif', 'mono', 'casual']);
const VALID_SUBTITLE_TEXT_WEIGHTS = new Set(['normal', 'bold']);
const VALID_SUBTITLE_TEXT_COLORS = new Set(['white', 'yellow', 'cyan', 'silver', 'green']);
const VALID_SUBTITLE_EDGE_STYLES = new Set(['drop_shadow', 'outline', 'raised', 'depressed', 'none']);
const VALID_SUBTITLE_BACKGROUNDS = new Set(['none', 'semi', 'black', 'gray']);
const VALID_SUBTITLE_POSITIONS = new Set(['bottom', 'lower', 'top']);

const listeners = {
  theme: new Set(),
  locale: new Set(),
  playback: new Set(),
  subtitles: new Set(),
};

let activeAccountId = null;
let memorySnapshot = null;
let memoryEtag = null;
let memoryDirty = null;
let debounceTimer = 0;
let inFlightPull = null;
let inFlightFlush = null;
let generation = 0;

function hasOwn(obj, key) {
  return Object.prototype.hasOwnProperty.call(obj, key);
}

function isPlainObject(value) {
  return Boolean(value) && typeof value === 'object' && !Array.isArray(value);
}

function clonePlain(value) {
  if (isPlainObject(value)) {
    const out = {};
    for (const [k, v] of Object.entries(value)) out[k] = clonePlain(v);
    return out;
  }
  if (Array.isArray(value)) return value.map(clonePlain);
  return value;
}

function localArea() {
  try {
    return typeof window !== 'undefined' && window.localStorage ? window.localStorage : null;
  } catch {
    return null;
  }
}

function readStorage(key) {
  const area = localArea();
  if (!area) return null;
  try {
    return area.getItem(key);
  } catch {
    return null;
  }
}

function writeStorage(key, value) {
  const area = localArea();
  if (!area) return;
  try {
    if (value === null || value === undefined) area.removeItem(key);
    else area.setItem(key, value);
  } catch {
    /* private mode or quota: keep in memory */
  }
}

function readJsonStorage(key) {
  const raw = readStorage(key);
  if (!raw) return null;
  try {
    return JSON.parse(raw);
  } catch {
    return null;
  }
}

function writeJsonStorage(key, value) {
  if (value === null || value === undefined) writeStorage(key, null);
  else {
    try {
      writeStorage(key, JSON.stringify(value));
    } catch {
      /* ignore serialization errors */
    }
  }
}

function cacheKey(accountId) {
  return `${CACHE_PREFIX}${accountId}`;
}

function dirtyKey(accountId) {
  return `${DIRTY_PREFIX}${accountId}`;
}

function etagKey(accountId) {
  return `${ETAG_PREFIX}${accountId}`;
}

function resolveAccountId() {
  try {
    const state = getAuthState();
    if (!state || !state.authenticated || !state.account) return null;
    const id = state.account.id;
    if (id === null || id === undefined || id === '') return null;
    return String(id);
  } catch {
    return null;
  }
}

function normalizeStrictAccentHex(raw, { allowLowercase = false } = {}) {
  if (raw === null) return null;
  if (typeof raw !== 'string') return undefined;
  const candidate = allowLowercase ? raw.trim().toLowerCase() : raw;
  return STRICT_HEX_COLOR_RE.test(candidate) ? candidate : undefined;
}

function normalizeLangTag(raw) {
  if (raw === null) return null;
  if (typeof raw !== 'string') return undefined;
  const tag = raw.trim().replace(/_/g, '-').toLowerCase();
  if (!tag) return null;
  if (tag.length > 35 || !LANG_TAG_RE.test(tag)) return undefined;
  return tag;
}

function defaultSnapshot() {
  return {
    schema_version: SCHEMA_VERSION,
    revision: 0,
    updated_at: 0,
    ui_language: null,
    theme: {
      mode: 'auto',
      amoled_dark: false,
      accent_hex: null,
      dynamic_cover_palette: true,
    },
    playback: {
      audio_language: null,
      subtitle_language: null,
      subtitle_mode: 'auto',
      auto_play_next: true,
    },
    subtitles: {
      mode: 'system',
      text_size: 'normal',
      font_family: 'default',
      text_weight: 'normal',
      text_color: 'white',
      edge_style: 'drop_shadow',
      background: 'none',
      position: 'bottom',
      prefer_plain_subtitles: false,
    },
  };
}

function sanitizeTheme(raw, base) {
  const out = { ...base };
  if (!isPlainObject(raw)) return out;
  if (VALID_THEME_MODES.has(raw.mode)) out.mode = raw.mode;
  if (typeof raw.amoled_dark === 'boolean') out.amoled_dark = raw.amoled_dark;
  if (hasOwn(raw, 'accent_hex')) {
    const hex = normalizeStrictAccentHex(raw.accent_hex, { allowLowercase: false });
    if (hex !== undefined) out.accent_hex = hex;
  }
  if (typeof raw.dynamic_cover_palette === 'boolean') {
    out.dynamic_cover_palette = raw.dynamic_cover_palette;
  }
  return out;
}

function sanitizePlayback(raw, base) {
  const out = { ...base };
  if (!isPlainObject(raw)) return out;
  if (hasOwn(raw, 'audio_language')) {
    const tag = normalizeLangTag(raw.audio_language);
    if (tag !== undefined) out.audio_language = tag;
  }
  if (hasOwn(raw, 'subtitle_language')) {
    const tag = normalizeLangTag(raw.subtitle_language);
    if (tag !== undefined) out.subtitle_language = tag;
  }
  if (VALID_SUBTITLE_MODES.has(raw.subtitle_mode)) out.subtitle_mode = raw.subtitle_mode;
  if (typeof raw.auto_play_next === 'boolean') out.auto_play_next = raw.auto_play_next;
  return out;
}

function sanitizeSubtitles(raw, base) {
  const out = { ...base };
  if (!isPlainObject(raw)) return out;
  if (VALID_SUBTITLE_STYLE_MODES.has(raw.mode)) out.mode = raw.mode;
  if (VALID_SUBTITLE_TEXT_SIZES.has(raw.text_size)) out.text_size = raw.text_size;
  if (VALID_SUBTITLE_FONT_FAMILIES.has(raw.font_family)) out.font_family = raw.font_family;
  if (VALID_SUBTITLE_TEXT_WEIGHTS.has(raw.text_weight)) out.text_weight = raw.text_weight;
  if (VALID_SUBTITLE_TEXT_COLORS.has(raw.text_color)) out.text_color = raw.text_color;
  if (VALID_SUBTITLE_EDGE_STYLES.has(raw.edge_style)) out.edge_style = raw.edge_style;
  if (VALID_SUBTITLE_BACKGROUNDS.has(raw.background)) out.background = raw.background;
  if (VALID_SUBTITLE_POSITIONS.has(raw.position)) out.position = raw.position;
  if (typeof raw.prefer_plain_subtitles === 'boolean') {
    out.prefer_plain_subtitles = raw.prefer_plain_subtitles;
  }
  return out;
}

function sanitizeSnapshot(raw) {
  if (!isPlainObject(raw)) return null;
  const fallback = defaultSnapshot();
  const rev = Number(raw.revision);
  const updated = Number(raw.updated_at);
  let uiLanguage = fallback.ui_language;
  if (hasOwn(raw, 'ui_language')) {
    const tag = normalizeLangTag(raw.ui_language);
    if (tag !== undefined) uiLanguage = tag;
  }
  return {
    schema_version: SCHEMA_VERSION,
    revision: Number.isInteger(rev) && rev >= 0 ? rev : 0,
    updated_at: Number.isFinite(updated) && updated >= 0 ? Math.trunc(updated) : 0,
    ui_language: uiLanguage,
    theme: sanitizeTheme(raw.theme, fallback.theme),
    playback: sanitizePlayback(raw.playback, fallback.playback),
    subtitles: sanitizeSubtitles(raw.subtitles, fallback.subtitles),
  };
}

function sanitizeThemePatch(raw) {
  if (!isPlainObject(raw)) return null;
  const out = {};
  if (VALID_THEME_MODES.has(raw.mode)) out.mode = raw.mode;
  if (typeof raw.amoled_dark === 'boolean') out.amoled_dark = raw.amoled_dark;
  if (hasOwn(raw, 'accent_hex')) {
    const hex = normalizeStrictAccentHex(raw.accent_hex, { allowLowercase: true });
    if (hex !== undefined) out.accent_hex = hex;
  }
  if (typeof raw.dynamic_cover_palette === 'boolean') {
    out.dynamic_cover_palette = raw.dynamic_cover_palette;
  }
  return Object.keys(out).length > 0 ? out : null;
}

function sanitizePlaybackPatch(raw) {
  if (!isPlainObject(raw)) return null;
  const out = {};
  if (hasOwn(raw, 'audio_language')) {
    const tag = normalizeLangTag(raw.audio_language);
    if (tag !== undefined) out.audio_language = tag;
  }
  if (hasOwn(raw, 'subtitle_language')) {
    const tag = normalizeLangTag(raw.subtitle_language);
    if (tag !== undefined) out.subtitle_language = tag;
  }
  if (VALID_SUBTITLE_MODES.has(raw.subtitle_mode)) out.subtitle_mode = raw.subtitle_mode;
  if (typeof raw.auto_play_next === 'boolean') out.auto_play_next = raw.auto_play_next;
  return Object.keys(out).length > 0 ? out : null;
}

function sanitizeSubtitlesPatch(raw) {
  if (!isPlainObject(raw)) return null;
  const out = {};
  if (VALID_SUBTITLE_STYLE_MODES.has(raw.mode)) out.mode = raw.mode;
  if (VALID_SUBTITLE_TEXT_SIZES.has(raw.text_size)) out.text_size = raw.text_size;
  if (VALID_SUBTITLE_FONT_FAMILIES.has(raw.font_family)) out.font_family = raw.font_family;
  if (VALID_SUBTITLE_TEXT_WEIGHTS.has(raw.text_weight)) out.text_weight = raw.text_weight;
  if (VALID_SUBTITLE_TEXT_COLORS.has(raw.text_color)) out.text_color = raw.text_color;
  if (VALID_SUBTITLE_EDGE_STYLES.has(raw.edge_style)) out.edge_style = raw.edge_style;
  if (VALID_SUBTITLE_BACKGROUNDS.has(raw.background)) out.background = raw.background;
  if (VALID_SUBTITLE_POSITIONS.has(raw.position)) out.position = raw.position;
  if (typeof raw.prefer_plain_subtitles === 'boolean') {
    out.prefer_plain_subtitles = raw.prefer_plain_subtitles;
  }
  return Object.keys(out).length > 0 ? out : null;
}

function sanitizePatch(raw) {
  if (!isPlainObject(raw)) return null;
  const out = {};
  if (hasOwn(raw, 'ui_language')) {
    const tag = normalizeLangTag(raw.ui_language);
    if (tag !== undefined) out.ui_language = tag;
  }
  const theme = sanitizeThemePatch(raw.theme);
  if (theme) out.theme = theme;
  const playback = sanitizePlaybackPatch(raw.playback);
  if (playback) out.playback = playback;
  const subtitles = sanitizeSubtitlesPatch(raw.subtitles);
  if (subtitles) out.subtitles = subtitles;
  return Object.keys(out).length > 0 ? out : null;
}

function mergePatch(base, patch) {
  const out = isPlainObject(base) ? clonePlain(base) : {};
  if (!isPlainObject(patch)) return out;
  if (hasOwn(patch, 'ui_language')) out.ui_language = patch.ui_language;
  if (isPlainObject(patch.theme)) out.theme = { ...(out.theme || {}), ...patch.theme };
  if (isPlainObject(patch.playback)) out.playback = { ...(out.playback || {}), ...patch.playback };
  if (isPlainObject(patch.subtitles)) out.subtitles = { ...(out.subtitles || {}), ...patch.subtitles };
  return out;
}

function applyPatchToSnapshot(snapshot, patch) {
  const base = sanitizeSnapshot(snapshot) || defaultSnapshot();
  if (!isPlainObject(patch)) return base;
  return {
    ...base,
    ui_language: hasOwn(patch, 'ui_language') ? patch.ui_language : base.ui_language,
    theme: isPlainObject(patch.theme) ? sanitizeTheme(patch.theme, base.theme) : base.theme,
    playback: isPlainObject(patch.playback) ? sanitizePlayback(patch.playback, base.playback) : base.playback,
    subtitles: isPlainObject(patch.subtitles) ? sanitizeSubtitles(patch.subtitles, base.subtitles) : base.subtitles,
  };
}

function diffUnsentPatch(current, sent) {
  if (!isPlainObject(current)) return null;
  if (!isPlainObject(sent)) return clonePlain(current);
  const out = {};
  for (const key of Object.keys(current)) {
    const curVal = current[key];
    if (!hasOwn(sent, key)) {
      out[key] = clonePlain(curVal);
      continue;
    }
    const sentVal = sent[key];
    if (isPlainObject(curVal) && isPlainObject(sentVal)) {
      const nested = diffUnsentPatch(curVal, sentVal);
      if (nested && Object.keys(nested).length > 0) out[key] = nested;
    } else if (curVal !== sentVal) {
      out[key] = clonePlain(curVal);
    }
  }
  return Object.keys(out).length > 0 ? out : null;
}

function hasDirtyPatch() {
  return Boolean(memoryDirty && Object.keys(memoryDirty).length > 0);
}

function clearDebounceTimer() {
  if (debounceTimer) {
    clearTimeout(debounceTimer);
    debounceTimer = 0;
  }
}

function resetMemoryState() {
  generation += 1;
  clearDebounceTimer();
  activeAccountId = null;
  memorySnapshot = null;
  memoryEtag = null;
  memoryDirty = null;
  inFlightPull = null;
  inFlightFlush = null;
}

function ensureAccountContext() {
  const id = resolveAccountId();
  if (id !== activeAccountId) {
    resetMemoryState();
    activeAccountId = id;
    if (id !== null) {
      memorySnapshot = sanitizeSnapshot(readJsonStorage(cacheKey(id)));
      const storedEtag = readStorage(etagKey(id));
      memoryEtag = typeof storedEtag === 'string' && storedEtag.trim() ? storedEtag.trim() : null;
      memoryDirty = sanitizePatch(readJsonStorage(dirtyKey(id)));
    }
  }
  return activeAccountId;
}

function persistSnapshot(accountId, snapshot) {
  if (!accountId) return;
  writeJsonStorage(cacheKey(accountId), snapshot);
}

function persistEtag(accountId, etag) {
  if (!accountId) return;
  writeStorage(etagKey(accountId), etag || null);
}

function persistDirty(accountId, dirty) {
  if (!accountId) return;
  writeJsonStorage(dirtyKey(accountId), dirty && Object.keys(dirty).length > 0 ? dirty : null);
}

function safeEtagHeader(raw) {
  if (typeof raw !== 'string') return null;
  const trimmed = raw.trim();
  if (!trimmed || trimmed.startsWith('W/')) return null;
  return trimmed;
}

function synthesizeEtag(accountId, snapshot) {
  if (!accountId || !snapshot || !Number.isInteger(snapshot.revision)) return null;
  return `"pref-${accountId}-r${snapshot.revision}"`;
}

function notifySection(section, payload) {
  const set = listeners[section];
  if (!set || set.size === 0) return;
  for (const cb of Array.from(set)) {
    try {
      cb(payload);
    } catch (err) {
      console.warn(`[vundabar] preferences listener (${section}) failed:`, err);
    }
  }
}

function notifyAllListeners(snapshot) {
  if (!snapshot) return;
  notifySection('theme', { ...snapshot.theme });
  notifySection('locale', snapshot.ui_language);
  notifySection('playback', { ...snapshot.playback });
  notifySection('subtitles', { ...snapshot.subtitles });
}

function scheduleFlush() {
  clearDebounceTimer();
  debounceTimer = setTimeout(() => {
    debounceTimer = 0;
    void flushPreferences();
  }, PATCH_DEBOUNCE_MS);
}

function parseJsonSafe(text) {
  if (!text) return null;
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

/** Register a listener for a preference section (`theme|locale|playback|subtitles`). */
export function registerPreferenceListener(section, handler) {
  if (!hasOwn(listeners, section) || typeof handler !== 'function') return () => {};
  listeners[section].add(handler);
  return () => listeners[section].delete(handler);
}

/** Convenience helper to register multiple preference section listeners at once. */
export function registerPreferenceListeners({ onTheme, onLocale, onPlayback, onSubtitles } = {}) {
  const unsubs = [];
  if (typeof onTheme === 'function') unsubs.push(registerPreferenceListener('theme', onTheme));
  if (typeof onLocale === 'function') unsubs.push(registerPreferenceListener('locale', onLocale));
  if (typeof onPlayback === 'function') unsubs.push(registerPreferenceListener('playback', onPlayback));
  if (typeof onSubtitles === 'function') unsubs.push(registerPreferenceListener('subtitles', onSubtitles));
  return () => {
    for (const off of unsubs) off();
  };
}

/** Return the currently cached preference snapshot for the signed-in account, or null. */
export function getCachedPreferencesSnapshot() {
  if (!ensureAccountContext()) return null;
  return memorySnapshot ? clonePlain(memorySnapshot) : null;
}

/** Clear in-memory ETag, dirty queue, timers, and active account binding on sign-out. */
export function onPreferencesSignOut() {
  resetMemoryState();
}

/**
 * Fetch the signed-in account's preferences (`GET /api/v1/account/preferences`)
 * with `If-None-Match`. Applies remote values only when no local dirty patch is
 * queued; when a dirty patch exists, rebases it on top of the server revision
 * and schedules a flush. Never throws.
 */
export async function pullPreferences({ force = false } = {}) {
  const accountId = ensureAccountContext();
  if (!accountId) return null;
  if (inFlightPull && !force) return inFlightPull;

  const myGen = generation;
  const task = (async () => {
    const headers = { Accept: 'application/json' };
    if (!force && memoryEtag && memorySnapshot) {
      headers['If-None-Match'] = memoryEtag;
    }

    let res;
    try {
      res = await fetch(PREFERENCES_URL, {
        method: 'GET',
        credentials: 'same-origin',
        cache: 'no-store',
        headers,
      });
    } catch {
      return memorySnapshot ? clonePlain(memorySnapshot) : null;
    }

    if (myGen !== generation) return null;

    if (res.status === 401) {
      api.emit('auth:expired', { reason: 'unauthorized' });
      return null;
    }

    const responseEtag = safeEtagHeader(res.headers.get('ETag'));
    if (res.status === 304) {
      if (responseEtag) {
        memoryEtag = responseEtag;
        persistEtag(accountId, memoryEtag);
      }
      if (hasDirtyPatch()) scheduleFlush();
      return memorySnapshot ? clonePlain(memorySnapshot) : null;
    }

    if (!res.ok) {
      return memorySnapshot ? clonePlain(memorySnapshot) : null;
    }

    let text = '';
    try {
      text = await res.text();
    } catch {
      return memorySnapshot ? clonePlain(memorySnapshot) : null;
    }

    if (myGen !== generation) return null;

    const remote = sanitizeSnapshot(parseJsonSafe(text));
    if (!remote) return memorySnapshot ? clonePlain(memorySnapshot) : null;

    memoryEtag = responseEtag || synthesizeEtag(accountId, remote);
    persistEtag(accountId, memoryEtag);

    if (hasDirtyPatch()) {
      memorySnapshot = applyPatchToSnapshot(remote, memoryDirty);
      persistSnapshot(accountId, memorySnapshot);
      scheduleFlush();
      return clonePlain(memorySnapshot);
    }

    memorySnapshot = remote;
    persistSnapshot(accountId, memorySnapshot);
    notifyAllListeners(memorySnapshot);
    return clonePlain(memorySnapshot);
  })();

  inFlightPull = task;
  try {
    return await task;
  } finally {
    if (inFlightPull === task) inFlightPull = null;
  }
}

/**
 * Queue a partial preference update. Updates local memory/cache immediately and
 * flushes after a 400ms debounce window. No-op when signed out.
 */
export function queuePatch(partial) {
  const accountId = ensureAccountContext();
  if (!accountId) return false;
  const clean = sanitizePatch(partial);
  if (!clean) return false;

  memoryDirty = mergePatch(memoryDirty || {}, clean);
  persistDirty(accountId, memoryDirty);

  memorySnapshot = applyPatchToSnapshot(memorySnapshot || defaultSnapshot(), clean);
  persistSnapshot(accountId, memorySnapshot);

  scheduleFlush();
  return true;
}

/**
 * Immediately send any queued dirty patch (`PATCH /api/v1/account/preferences`)
 * with `base_revision` and `If-Match`. On `409 Conflict`, rebases against the
 * snapshot returned in `error.details.current` and replays up to 2 times.
 * Network errors keep the dirty queue persisted for reconnect replay.
 */
export async function flushPreferences() {
  const accountId = ensureAccountContext();
  clearDebounceTimer();
  if (!accountId || !hasDirtyPatch()) {
    return memorySnapshot ? clonePlain(memorySnapshot) : null;
  }
  if (inFlightFlush) return inFlightFlush;

  const myGen = generation;
  const task = (async () => {
    let attempt = 0;

    while (attempt <= MAX_CONFLICT_RETRIES) {
      if (myGen !== generation || !hasDirtyPatch()) break;

      const patchToSend = clonePlain(memoryDirty);
      const bodyObj = { ...patchToSend };
      if (memorySnapshot && Number.isInteger(memorySnapshot.revision) && memorySnapshot.revision > 0) {
        bodyObj.base_revision = memorySnapshot.revision;
      }

      let serialized;
      try {
        serialized = JSON.stringify(bodyObj);
      } catch {
        break;
      }
      const byteLength = typeof TextEncoder === 'function'
        ? new TextEncoder().encode(serialized).length
        : serialized.length;
      if (byteLength > MAX_BODY_BYTES) {
        api.emit('preferences:status', { state: 'error', reason: 'payload_too_large' });
        break;
      }

      const headers = {
        Accept: 'application/json',
        'Content-Type': 'application/json',
      };
      if (memoryEtag) headers['If-Match'] = memoryEtag;
      const csrf = csrfToken();
      if (csrf) headers[CSRF_HEADER] = csrf;

      let res;
      try {
        res = await fetch(PREFERENCES_URL, {
          method: 'PATCH',
          credentials: 'same-origin',
          cache: 'no-store',
          headers,
          body: serialized,
        });
      } catch {
        // Offline / network error: preserve dirty queue for reconnect replay.
        return null;
      }

      if (myGen !== generation) return null;

      if (res.status === 401) {
        api.emit('auth:expired', { reason: 'unauthorized' });
        return null;
      }

      let text = '';
      try {
        text = await res.text();
      } catch {
        text = '';
      }

      if (myGen !== generation) return null;

      const data = parseJsonSafe(text);
      const responseEtag = safeEtagHeader(res.headers.get('ETag'));

      if (res.status === 409) {
        const currentRaw =
          data &&
          isPlainObject(data.error) &&
          isPlainObject(data.error.details) &&
          isPlainObject(data.error.details.current)
            ? data.error.details.current
            : null;
        const remote = sanitizeSnapshot(currentRaw);
        if (!remote) {
          void pullPreferences({ force: true });
          return null;
        }

        memoryEtag = responseEtag || synthesizeEtag(accountId, remote);
        persistEtag(accountId, memoryEtag);
        memorySnapshot = applyPatchToSnapshot(remote, memoryDirty);
        persistSnapshot(accountId, memorySnapshot);

        if (attempt < MAX_CONFLICT_RETRIES) {
          attempt += 1;
          continue;
        }
        return clonePlain(memorySnapshot);
      }

      if (res.ok) {
        const remote = sanitizeSnapshot(data);
        memoryDirty = diffUnsentPatch(memoryDirty, patchToSend);
        persistDirty(accountId, memoryDirty);

        if (remote) {
          memoryEtag = responseEtag || synthesizeEtag(accountId, remote);
          persistEtag(accountId, memoryEtag);
          memorySnapshot = memoryDirty ? applyPatchToSnapshot(remote, memoryDirty) : remote;
          persistSnapshot(accountId, memorySnapshot);
        } else if (responseEtag) {
          memoryEtag = responseEtag;
          persistEtag(accountId, memoryEtag);
        }

        if (hasDirtyPatch()) scheduleFlush();
        return memorySnapshot ? clonePlain(memorySnapshot) : null;
      }

      // Drop permanently rejected patches (validation/payload errors) so they cannot loop,
      // and notify listeners so the UI can warn the user instead of failing silently.
      if (res.status === 400 || res.status === 422 || res.status === 413) {
        memoryDirty = diffUnsentPatch(memoryDirty, patchToSend);
        persistDirty(accountId, memoryDirty);
        api.emit('preferences:status', { state: 'error', status: res.status });
        return memorySnapshot ? clonePlain(memorySnapshot) : null;
      }

      // Transient failures (429/5xx): keep dirty queue persisted for retry.
      return null;
    }

    return memorySnapshot ? clonePlain(memorySnapshot) : null;
  })();

  inFlightFlush = task;
  try {
    return await task;
  } finally {
    if (inFlightFlush === task) inFlightFlush = null;
  }
}

export default {
  pullPreferences,
  queuePatch,
  flushPreferences,
  onPreferencesSignOut,
  getCachedPreferencesSnapshot,
  registerPreferenceListener,
  registerPreferenceListeners,
};
