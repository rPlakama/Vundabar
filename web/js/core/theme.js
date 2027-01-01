// Vundabar — theme controller: Dark / Light / Auto persistence plus scoped,
// cover-derived M3 HCT palettes applied through adopted constructable
// CSSStyleSheets (strict-CSP safe: no inline style attributes, no <style> tags).
//
// Resting tokens live in tokens.css (`:root` = dark, `html[data-theme="light"]`
// = light). `html[data-appearance]` records the user preference
// (`dark|light|auto`) and `html[data-theme]` the resolved `dark|light`.

import { HEX_COLOR_RE } from './api_helpers.js';
import { queuePatch, registerPreferenceListener } from './preferences_sync.js';
import { paletteCssVars } from './wasm.js';

const STORAGE_KEY = 'vundabar.theme';
const ACCENT_STORAGE_KEY = 'vundabar.accent';
const AMOLED_STORAGE_KEY = 'vundabar.amoled';
const VALID_PREFERENCES = new Set(['dark', 'light', 'auto']);
const PALETTE_ATTR = 'data-palette-scope';
const SYSTEM_DARK = '(prefers-color-scheme: dark)';
const AMOLED_SURFACE_DECLS =
  '--md-sys-color-background: #000000; --md-sys-color-surface: #000000; ' +
  '--md-sys-color-surface-dim: #000000; --md-sys-color-surface-container-lowest: #000000; ' +
  '--md-sys-color-surface-container-low: #0a0a0d; --md-sys-color-surface-container: #121216; ' +
  '--md-sys-color-surface-container-high: #1a1a20; --md-sys-color-surface-container-highest: #22222a;';

let preference = 'auto';
let resolved = 'dark';
let amoledDark = false;
let accentHex = null;
let accentPalette = null;
let accentSheet = null;
let accentLoadSeq = 0;
let initialized = false;
let mediaQuery = null;
let mediaHandler = null;
let storageHandler = null;

const changeHandlers = new Set();
/** @type {Map<Element, {id: string, palette: object, sheet: CSSStyleSheet | null}>} */
const scopeRegistry = new Map();
const cssCache = new Map();
const CSS_CACHE_MAX = 64;
let scopeCounter = 0;

function safeStorageGet(key = STORAGE_KEY) {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function safeStorageSet(value, key = STORAGE_KEY) {
  try {
    if (value === null || value === undefined || value === '') window.localStorage.removeItem(key);
    else window.localStorage.setItem(key, value);
  } catch {
    /* private mode / quota: preference stays in memory */
  }
}

function normalizeAccent(raw) {
  if (typeof raw !== 'string') return null;
  const trimmed = raw.trim().toLowerCase();
  return HEX_COLOR_RE.test(trimmed) ? trimmed : null;
}

function hexToSeedArgb(hex) {
  const rgb = parseInt(hex.slice(1), 16);
  return (0xff000000 | rgb) >>> 0;
}

function mountAccentSheet() {
  if (!supportsAdoptedSheets()) return;
  if (!accentHex || !accentPalette) {
    removeAdoptedSheet(accentSheet);
    accentSheet = null;
    return;
  }
  const mode = resolved === 'light' ? 'light' : 'dark';
  const decls = declarationsFor(accentPalette, mode);
  if (!decls) {
    removeAdoptedSheet(accentSheet);
    accentSheet = null;
    return;
  }
  const amoledDecls = mode === 'dark' && amoledDark ? `\n  ${AMOLED_SURFACE_DECLS}` : '';
  const css = `:root, html[data-theme="dark"], html[data-theme="light"], html[data-appearance="dark"], html[data-appearance="light"] {\n  ${decls}${amoledDecls}\n}`;
  try {
    if (accentSheet) {
      accentSheet.replaceSync(css);
      return;
    }
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(css);
    accentSheet = sheet;
    // Prepend so scoped cover palettes (appended later) still override on detail/reader views.
    document.adoptedStyleSheets = [sheet, ...document.adoptedStyleSheets];
  } catch {
    /* ignore */
  }
}

async function applyAccentAsync(hex) {
  const seq = ++accentLoadSeq;
  if (!hex) {
    accentPalette = null;
    mountAccentSheet();
    return;
  }
  const vars = await paletteCssVars(hexToSeedArgb(hex));
  if (seq !== accentLoadSeq) return;
  accentPalette = vars;
  mountAccentSheet();
}

function systemTheme() {
  try {
    if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
      return window.matchMedia(SYSTEM_DARK).matches ? 'dark' : 'light';
    }
  } catch {
    /* ignore */
  }
  return 'dark';
}

function resolvePreference(pref) {
  if (pref === 'dark' || pref === 'light') return pref;
  return systemTheme();
}

function paint() {
  if (typeof document === 'undefined' || !document.documentElement) return;
  const root = document.documentElement;
  root.setAttribute('data-appearance', preference);
  root.setAttribute('data-theme', resolved);
  root.setAttribute('data-amoled', amoledDark ? 'true' : 'false');
}

function notify() {
  const detail = { preference, resolved, theme: resolved, accent: accentHex, amoled: amoledDark };
  for (const handler of Array.from(changeHandlers)) {
    try {
      handler(detail);
    } catch (err) {
      console.warn('[vundabar] theme change handler failed:', err);
    }
  }
}

/**
 * Restore the stored preference (`vundabar.theme`), apply
 * `data-appearance`/`data-theme` to `<html>` and subscribe to system theme
 * changes while the preference is `auto`. Idempotent and safe before first paint.
 * @returns {'dark'|'light'} resolved theme
 */
export function initTheme() {
  if (initialized) {
    paint();
    return resolved;
  }
  initialized = true;
  const stored = safeStorageGet(STORAGE_KEY);
  preference = VALID_PREFERENCES.has(stored) ? stored : 'auto';
  resolved = resolvePreference(preference);
  amoledDark = safeStorageGet(AMOLED_STORAGE_KEY) === 'true';
  accentHex = normalizeAccent(safeStorageGet(ACCENT_STORAGE_KEY));

  try {
    if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
      mediaQuery = window.matchMedia(SYSTEM_DARK);
      mediaHandler = () => {
        if (preference !== 'auto') return;
        const next = resolvePreference('auto');
        if (next === resolved) return;
        resolved = next;
        paint();
        mountAccentSheet();
        refreshCoverPalettes();
        notify();
      };
      if (typeof mediaQuery.addEventListener === 'function') mediaQuery.addEventListener('change', mediaHandler);
      else if (typeof mediaQuery.addListener === 'function') mediaQuery.addListener(mediaHandler);
    }
  } catch {
    mediaQuery = null;
  }

  try {
    if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
      storageHandler = (event) => {
        if (!event) return;
        if (event.key === AMOLED_STORAGE_KEY) {
          const nextAmoled = event.newValue === 'true';
          if (nextAmoled === amoledDark) return;
          amoledDark = nextAmoled;
          paint();
          mountAccentSheet();
          notify();
          return;
        }
        if (event.key === ACCENT_STORAGE_KEY) {
          const nextAccent = normalizeAccent(event.newValue);
          if (nextAccent === accentHex) return;
          accentHex = nextAccent;
          void applyAccentAsync(accentHex);
          notify();
          return;
        }
        if (event.key !== STORAGE_KEY) return;
        const nextPref = VALID_PREFERENCES.has(event.newValue) ? event.newValue : 'auto';
        if (nextPref === preference) return;
        preference = nextPref;
        const nextResolved = resolvePreference(preference);
        const changed = nextResolved !== resolved;
        resolved = nextResolved;
        paint();
        mountAccentSheet();
        refreshCoverPalettes();
        if (changed || nextPref !== event.oldValue) notify();
      };
      window.addEventListener('storage', storageHandler);
    }
  } catch {
    /* ignore */
  }

  paint();
  if (accentHex) void applyAccentAsync(accentHex);
  refreshCoverPalettes();
  registerPreferenceListener('theme', applyRemoteTheme);
  return resolved;
}

/** Current stored preference: `'dark' | 'light' | 'auto'`. */
export function getThemePreference() {
  return preference;
}

/** Resolved theme currently applied to `<html data-theme>`: `'dark' | 'light'`. */
export function getResolvedTheme() {
  return resolved === 'light' ? 'light' : 'dark';
}

/**
 * Persist + apply a theme preference (`'dark' | 'light' | 'auto'`).
 * @returns {'dark'|'light'} the resolved theme
 */
export function setThemePreference(pref) {
  const nextPref = VALID_PREFERENCES.has(pref) ? pref : 'auto';
  if (!initialized) initTheme();
  const prefChanged = nextPref !== preference;
  preference = nextPref;
  safeStorageSet(preference);
  const nextResolved = resolvePreference(preference);
  const resolvedChanged = nextResolved !== resolved;
  resolved = nextResolved;
  paint();
  if (resolvedChanged) {
    mountAccentSheet();
    refreshCoverPalettes();
  }
  if (prefChanged || resolvedChanged) notify();
  queuePatch({ theme: { mode: preference } });
  return resolved;
}

/** Whether AMOLED true-black dark mode is enabled. */
export function getAmoledDark() {
  return amoledDark;
}

/** Persist + apply AMOLED true-black dark mode. */
export function setAmoledDark(enabled) {
  if (!initialized) initTheme();
  const next = Boolean(enabled);
  const changed = next !== amoledDark;
  amoledDark = next;
  safeStorageSet(amoledDark ? 'true' : 'false', AMOLED_STORAGE_KEY);
  paint();
  if (changed) {
    mountAccentSheet();
    notify();
  }
  queuePatch({ theme: { amoled_dark: amoledDark } });
  return amoledDark;
}

/** Current user accent color (`'#rrggbb'` or `null` for M3 baseline default). */
export function getAccentColor() {
  return accentHex;
}

/** Persist + apply a user accent color (`'#rrggbb'` or `null`/empty to reset). */
export function setAccentColor(hex) {
  if (!initialized) initTheme();
  const next = normalizeAccent(hex);
  const changed = next !== accentHex;
  accentHex = next;
  safeStorageSet(accentHex, ACCENT_STORAGE_KEY);
  void applyAccentAsync(accentHex);
  if (changed) notify();
  queuePatch({ theme: { accent_hex: accentHex } });
  return accentHex;
}

/**
 * Apply a remote `ThemePreferencesDto` snapshot without re-queuing a PATCH.
 * Updates both memory state and first-paint localStorage keys for zero-FOUC reloads.
 */
export function applyRemoteTheme(themeDto) {
  if (!themeDto || typeof themeDto !== 'object') return resolved;
  if (!initialized) initTheme();
  const nextPref = VALID_PREFERENCES.has(themeDto.mode) ? themeDto.mode : preference;
  const nextAmoled = typeof themeDto.amoled_dark === 'boolean' ? themeDto.amoled_dark : amoledDark;
  const hasAccent = Object.prototype.hasOwnProperty.call(themeDto, 'accent_hex');
  const nextAccent = hasAccent
    ? (typeof themeDto.accent_hex === 'string' && /^#[0-9a-f]{6}$/.test(themeDto.accent_hex)
      ? themeDto.accent_hex
      : null)
    : accentHex;

  const prefChanged = nextPref !== preference;
  const amoledChanged = nextAmoled !== amoledDark;
  const accentChanged = nextAccent !== accentHex;

  preference = nextPref;
  amoledDark = nextAmoled;
  accentHex = nextAccent;

  safeStorageSet(preference, STORAGE_KEY);
  safeStorageSet(amoledDark ? 'true' : 'false', AMOLED_STORAGE_KEY);
  safeStorageSet(accentHex, ACCENT_STORAGE_KEY);

  const nextResolved = resolvePreference(preference);
  const resolvedChanged = nextResolved !== resolved;
  resolved = nextResolved;

  paint();
  if (accentChanged) {
    void applyAccentAsync(accentHex);
  } else if (resolvedChanged || amoledChanged) {
    mountAccentSheet();
  }
  if (resolvedChanged) refreshCoverPalettes();
  if (prefChanged || resolvedChanged || amoledChanged || accentChanged) notify();
  return resolved;
}

/**
 * Subscribe to theme changes (preference or resolved). Returns an unsubscribe fn.
 * Handler receives `{ preference, resolved, theme }`.
 */
export function onChange(handler) {
  if (typeof handler !== 'function') return () => {};
  changeHandlers.add(handler);
  return () => changeHandlers.delete(handler);
}

/* ------------------------------------------------------------------ */
/* Scoped cover palettes (adopted constructable stylesheets)           */
/* ------------------------------------------------------------------ */
function supportsAdoptedSheets() {
  try {
    return (
      typeof document !== 'undefined' &&
      typeof CSSStyleSheet !== 'undefined' &&
      typeof CSSStyleSheet.prototype.replaceSync === 'function' &&
      'adoptedStyleSheets' in document &&
      Array.isArray(document.adoptedStyleSheets)
    );
  } catch {
    return false;
  }
}

function safeRoleValue(value) {
  if (typeof value !== 'string') return null;
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > 64) return null;
  if (!/^[#0-9a-zA-Z(),.%\s/-]+$/.test(trimmed)) return null;
  if (trimmed.includes(';') || trimmed.includes('{') || trimmed.includes('}')) return null;
  return trimmed;
}

function declarationsFor(paletteScheme, mode) {
  if (!paletteScheme || typeof paletteScheme !== 'object') return null;
  const roles = paletteScheme[mode];
  if (!roles || typeof roles !== 'object') return null;
  const key = `${mode}|${JSON.stringify(roles)}`;
  const cached = cssCache.get(key);
  if (cached !== undefined) {
    // Refresh recency so eviction removes the least recently used entry.
    cssCache.delete(key);
    cssCache.set(key, cached);
    return cached || null;
  }
  const parts = [];
  for (const [role, rawValue] of Object.entries(roles)) {
    const value = safeRoleValue(rawValue);
    if (!value) continue;
    const name = role.startsWith('--') ? role : `--md-sys-color-${role}`;
    if (!/^--[a-zA-Z0-9-]+$/.test(name)) continue;
    parts.push(`${name}: ${value};`);
  }
  const decls = parts.length > 0 ? parts.join(' ') : null;
  while (cssCache.size >= CSS_CACHE_MAX) {
    const oldest = cssCache.keys().next().value;
    if (oldest === undefined) break;
    cssCache.delete(oldest);
  }
  cssCache.set(key, decls || '');
  return decls;
}

function removeAdoptedSheet(sheet) {
  if (!sheet || !supportsAdoptedSheets()) return;
  try {
    document.adoptedStyleSheets = document.adoptedStyleSheets.filter((item) => item !== sheet);
  } catch {
    /* ignore */
  }
}

function mountScopeSheet(entry, decls) {
  const css = `:where([${PALETTE_ATTR}="${entry.id}"]) {\n  ${decls}\n}`;
  try {
    if (entry.sheet) {
      entry.sheet.replaceSync(css);
      return true;
    }
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(css);
    entry.sheet = sheet;
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    return true;
  } catch {
    return false;
  }
}

function refreshCoverPalettes() {
  if (scopeRegistry.size === 0) return;
  const mode = resolved === 'light' ? 'light' : 'dark';
  for (const [element, entry] of Array.from(scopeRegistry.entries())) {
    if (!element || !element.isConnected) {
      removeAdoptedSheet(entry.sheet);
      scopeRegistry.delete(element);
      continue;
    }
    const decls = declarationsFor(entry.palette, mode);
    if (!decls) {
      removeAdoptedSheet(entry.sheet);
      entry.sheet = null;
      continue;
    }
    mountScopeSheet(entry, decls);
  }
}

/**
 * Apply a cover-derived `PaletteScheme` (`{ dark: { role: '#hex' }, light: {...} }`,
 * from a detail DTO or `themeForSeed`) to one container boundary. Builds/updates
 * a constructable stylesheet scoped by `data-palette-scope="vnd-N"` on the
 * element and adopts it. Scoped tokens inherit to descendants only.
 * The matching mode (current resolved theme) is applied; theme changes rebuild
 * the declarations automatically. Never throws; returns the scope id or null.
 */
export function applyCoverPalette(element, paletteScheme) {
  try {
    if (!element || typeof element.setAttribute !== 'function') return null;
    if (!paletteScheme || typeof paletteScheme !== 'object') {
      clearCoverPalette(element);
      return null;
    }
    if (!initialized) initTheme();
    if (!supportsAdoptedSheets()) return null;
    const mode = resolved === 'light' ? 'light' : 'dark';
    const decls = declarationsFor(paletteScheme, mode);
    if (!decls) {
      clearCoverPalette(element);
      return null;
    }
    let entry = scopeRegistry.get(element);
    if (!entry) {
      scopeCounter += 1;
      entry = { id: `vnd-${scopeCounter}`, palette: paletteScheme, sheet: null };
      scopeRegistry.set(element, entry);
      element.setAttribute(PALETTE_ATTR, entry.id);
    }
    entry.palette = paletteScheme;
    if (!mountScopeSheet(entry, decls)) {
      scopeRegistry.delete(element);
      element.removeAttribute(PALETTE_ATTR);
      return null;
    }
    return entry.id;
  } catch (err) {
    console.warn('[vundabar] applyCoverPalette failed:', err);
    return null;
  }
}

/**
 * Remove a scoped cover palette from an element and detach its adopted sheet.
 * Safe to call with null or an element without a palette.
 */
export function clearCoverPalette(element) {
  try {
    if (!element || typeof element.removeAttribute !== 'function') return;
    const entry = scopeRegistry.get(element);
    if (entry) {
      removeAdoptedSheet(entry.sheet);
      scopeRegistry.delete(element);
    }
    element.removeAttribute(PALETTE_ATTR);
  } catch {
    /* ignore */
  }
}

export default {
  initTheme,
  getThemePreference,
  getResolvedTheme,
  setThemePreference,
  getAccentColor,
  setAccentColor,
  getAmoledDark,
  setAmoledDark,
  applyRemoteTheme,
  onChange,
  applyCoverPalette,
  clearCoverPalette,
};
