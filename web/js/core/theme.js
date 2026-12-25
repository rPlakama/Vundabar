// Vundabar — theme controller: Dark / Light / Auto persistence plus scoped,
// cover-derived M3 HCT palettes applied through adopted constructable
// CSSStyleSheets (strict-CSP safe: no inline style attributes, no <style> tags).
//
// Resting tokens live in tokens.css (`:root` = dark, `html[data-theme="light"]`
// = light). `html[data-appearance]` records the user preference
// (`dark|light|auto`) and `html[data-theme]` the resolved `dark|light`.

const STORAGE_KEY = 'vundabar.theme';
const VALID_PREFERENCES = new Set(['dark', 'light', 'auto']);
const PALETTE_ATTR = 'data-palette-scope';
const SYSTEM_DARK = '(prefers-color-scheme: dark)';

let preference = 'auto';
let resolved = 'dark';
let initialized = false;
let mediaQuery = null;
let mediaHandler = null;
let storageHandler = null;

const changeHandlers = new Set();
/** @type {Map<Element, {id: string, palette: object, sheet: CSSStyleSheet | null}>} */
const scopeRegistry = new Map();
const cssCache = new Map();
let scopeCounter = 0;

function safeStorageGet() {
  try {
    return window.localStorage.getItem(STORAGE_KEY);
  } catch {
    return null;
  }
}

function safeStorageSet(value) {
  try {
    window.localStorage.setItem(STORAGE_KEY, value);
  } catch {
    /* private mode / quota: preference stays in memory */
  }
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
}

function notify() {
  const detail = { preference, resolved, theme: resolved };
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
  const stored = safeStorageGet();
  preference = VALID_PREFERENCES.has(stored) ? stored : 'auto';
  resolved = resolvePreference(preference);

  try {
    if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
      mediaQuery = window.matchMedia(SYSTEM_DARK);
      mediaHandler = () => {
        if (preference !== 'auto') return;
        const next = resolvePreference('auto');
        if (next === resolved) return;
        resolved = next;
        paint();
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
        if (!event || event.key !== STORAGE_KEY) return;
        const nextPref = VALID_PREFERENCES.has(event.newValue) ? event.newValue : 'auto';
        if (nextPref === preference) return;
        preference = nextPref;
        const nextResolved = resolvePreference(preference);
        const changed = nextResolved !== resolved;
        resolved = nextResolved;
        paint();
        refreshCoverPalettes();
        if (changed || nextPref !== event.oldValue) notify();
      };
      window.addEventListener('storage', storageHandler);
    }
  } catch {
    /* ignore */
  }

  paint();
  refreshCoverPalettes();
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
  if (resolvedChanged) refreshCoverPalettes();
  if (prefChanged || resolvedChanged) notify();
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
  if (cached !== undefined) return cached || null;
  const parts = [];
  for (const [role, rawValue] of Object.entries(roles)) {
    const value = safeRoleValue(rawValue);
    if (!value) continue;
    const name = role.startsWith('--') ? role : `--md-sys-color-${role}`;
    if (!/^--[a-zA-Z0-9-]+$/.test(name)) continue;
    parts.push(`${name}: ${value};`);
  }
  const decls = parts.length > 0 ? parts.join(' ') : null;
  if (cssCache.size >= 64) {
    const oldest = cssCache.keys().next().value;
    if (oldest !== undefined) cssCache.delete(oldest);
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
    if (entry.sheet) mountScopeSheet(entry, decls);
    else mountScopeSheet(entry, decls);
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
  onChange,
  applyCoverPalette,
  clearCoverPalette,
};
