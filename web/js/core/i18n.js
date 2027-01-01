// Vundabar Web Shell — lightweight, zero-dependency, strict-CSP i18n module.
//
// Resolution order:
//   1. Explicit user preference stored in localStorage (`vundabar.locale`).
//   2. Browser language (`navigator.languages` / `navigator.language`).
//   3. Fallback `'en'`.
//
// Usage:
//   import { t, initI18n, getLocale, setLocale, SUPPORTED_LOCALES } from './i18n.js';
//   t('player.startsIn', { seconds: 10 });

import en from './locales/en.js';
import ptBR from './locales/pt-BR.js';
import { queuePatch, registerPreferenceListener } from './preferences_sync.js';

export const LOCALE_STORAGE_KEY = 'vundabar.locale';
export const DEFAULT_LOCALE = 'en';

export const SUPPORTED_LOCALES = Object.freeze([
  Object.freeze({ code: 'en', label: 'English', nativeLabel: 'English' }),
  Object.freeze({ code: 'pt-BR', label: 'Portuguese (Brazil)', nativeLabel: 'Português (Brasil)' }),
]);

const CATALOGS = Object.freeze({
  en,
  'pt-BR': ptBR,
});

const listeners = new Set();
let activeLocale = DEFAULT_LOCALE;
let initialized = false;

/** Normalize an arbitrary BCP-47 tag into a supported locale code, or null. */
export function matchSupportedLocale(raw) {
  if (typeof raw !== 'string') return null;
  const tag = raw.trim().replace(/_/g, '-').toLowerCase();
  if (!tag) return null;
  if (tag === 'pt-br' || tag === 'pt' || tag.startsWith('pt-')) return 'pt-BR';
  if (tag === 'en' || tag.startsWith('en-')) return 'en';
  return null;
}

function readStoredLocale() {
  try {
    if (typeof localStorage === 'undefined') return null;
    return matchSupportedLocale(localStorage.getItem(LOCALE_STORAGE_KEY));
  } catch {
    return null;
  }
}

function writeStoredLocale(code) {
  try {
    if (typeof localStorage === 'undefined') return;
    if (code === null) localStorage.removeItem(LOCALE_STORAGE_KEY);
    else localStorage.setItem(LOCALE_STORAGE_KEY, code);
  } catch {
    /* private mode or quota: keep in-memory only */
  }
}

function detectBrowserLocale() {
  try {
    if (typeof navigator === 'undefined') return null;
    const list = Array.isArray(navigator.languages) && navigator.languages.length
      ? navigator.languages
      : navigator.language
        ? [navigator.language]
        : [];
    for (const candidate of list) {
      const matched = matchSupportedLocale(candidate);
      if (matched) return matched;
    }
  } catch {
    /* ignore */
  }
  return null;
}

function applyDocumentLang(code) {
  try {
    if (typeof document !== 'undefined' && document.documentElement) {
      document.documentElement.lang = code;
    }
  } catch {
    /* ignore */
  }
}

function emitLocaleChange(next) {
  for (const cb of listeners) {
    try {
      cb(next);
    } catch {
      /* listener errors must never block locale switching */
    }
  }
  try {
    if (typeof window !== 'undefined' && typeof CustomEvent === 'function') {
      window.dispatchEvent(new CustomEvent('vundabar:localechange', { detail: { locale: next } }));
    }
  } catch {
    /* ignore */
  }
}

function applyLocaleInternal(next) {
  const changed = !initialized || next !== activeLocale;
  activeLocale = next;
  initialized = true;
  writeStoredLocale(next);
  applyDocumentLang(next);
  if (changed) emitLocaleChange(next);
  return next;
}

/** Resolve and apply the initial locale before first paint. */
export function initI18n() {
  activeLocale = readStoredLocale() || detectBrowserLocale() || DEFAULT_LOCALE;
  initialized = true;
  applyDocumentLang(activeLocale);
  registerPreferenceListener('locale', applyRemoteLocale);
  return activeLocale;
}

/** Currently active locale code (`'en'` | `'pt-BR'`). */
export function getLocale() {
  if (!initialized) initI18n();
  return activeLocale;
}

/**
 * Switch the active locale, persist it, update `<html lang>`, notify
 * subscribers, and queue a preference sync PATCH. Returns the resolved code.
 */
export function setLocale(code) {
  const next = matchSupportedLocale(code) || DEFAULT_LOCALE;
  applyLocaleInternal(next);
  queuePatch({ ui_language: next.toLowerCase() });
  return next;
}

/**
 * Apply a remote `ui_language` preference tag without re-queuing a PATCH.
 * `null` (server system default) preserves the resolved local/browser locale.
 */
export function applyRemoteLocale(uiLang) {
  if (!initialized) initI18n();
  if (uiLang === null || uiLang === undefined || uiLang === '') return activeLocale;
  const matched = matchSupportedLocale(uiLang);
  if (!matched) return activeLocale;
  return applyLocaleInternal(matched);
}

/** Subscribe to locale changes. Returns an unsubscribe function. */
export function onLocaleChange(listener) {
  if (typeof listener !== 'function') return () => {};
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/**
 * Translate `key` using the active locale, falling back to `en` and finally
 * the key itself. Replaces `{name}` placeholders from `params`.
 */
export function t(key, params) {
  if (!initialized) initI18n();
  const dict = CATALOGS[activeLocale] || CATALOGS[DEFAULT_LOCALE];
  const fallback = CATALOGS[DEFAULT_LOCALE];
  const template =
    dict && Object.prototype.hasOwnProperty.call(dict, key)
      ? dict[key]
      : fallback && Object.prototype.hasOwnProperty.call(fallback, key)
        ? fallback[key]
        : String(key);
  if (!params || typeof params !== 'object') return template;
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, name) =>
    Object.prototype.hasOwnProperty.call(params, name) && params[name] !== undefined && params[name] !== null
      ? String(params[name])
      : match,
  );
}

export default {
  SUPPORTED_LOCALES,
  DEFAULT_LOCALE,
  initI18n,
  getLocale,
  setLocale,
  applyRemoteLocale,
  onLocaleChange,
  matchSupportedLocale,
  t,
};
