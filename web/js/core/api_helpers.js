// Pure URL/query/error/auth helpers shared across core, Watch, Read, and Admin modules.

export const CSRF_COOKIE = 'vundabar_csrf';
export const CSRF_HEADER = 'X-CSRF-Token';

/** Return true if a router context (`{ auth }`) or auth state object has the admin role. */
export function isAdminAuth(ctxOrAuth) {
  if (!ctxOrAuth || typeof ctxOrAuth !== 'object') return false;
  const auth = Object.prototype.hasOwnProperty.call(ctxOrAuth, 'auth') ? ctxOrAuth.auth : ctxOrAuth;
  if (!auth || typeof auth !== 'object') return false;
  return auth.role === 'admin' || Boolean(auth.account && auth.account.role === 'admin');
}

export function encodeSeg(value) {
  return encodeURIComponent(String(value));
}

/** Serialize a plain object into a query string, skipping empty values. Supports arrays. */
export function toQuery(params = {}) {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params || {})) {
    if (value === undefined || value === null || value === '') continue;
    if (Array.isArray(value)) {
      for (const item of value) {
        if (item !== undefined && item !== null && item !== '') search.append(key, String(item));
      }
      continue;
    }
    search.set(key, String(value));
  }
  const text = search.toString();
  return text ? `?${text}` : '';
}

/** Human-readable message for an ApiError / Error / string, never empty. */
export function errorMessage(err, fallback = 'Something went wrong. Please try again.') {
  if (typeof err === 'string' && err.trim()) return err.trim();
  if (err && typeof err.message === 'string' && err.message.trim()) return err.message.trim();
  if (err && typeof err.code === 'string' && err.code.trim()) {
    return err.code.trim().replace(/_/g, ' ');
  }
  return fallback;
}

/** Strict 6-digit `#rrggbb` hex color pattern. */
export const HEX_COLOR_RE = /^#[0-9a-fA-F]{6}$/;

/** Display labels for Watch, Read, and Listen library kinds. */
export const LIBRARY_KIND_LABELS = Object.freeze({
  films: 'Films',
  series: 'Series',
  anime: 'Anime',
  manga: 'Manga',
  novels: 'Novels',
  books: 'Books',
  music: 'Music',
});

/** Human label for a library kind wire value. */
export function libraryKindLabel(kind, fallback = 'Library') {
  return LIBRARY_KIND_LABELS[String(kind || '').toLowerCase()] || fallback;
}

/** Clamp a percentage into `0..100` (non-finite => `0`); optional rounding decimals. */
export function clampPct(value, { decimals = 0 } = {}) {
  const n = Number(value);
  if (!Number.isFinite(n)) return 0;
  const clamped = Math.min(100, Math.max(0, n));
  if (decimals > 0) {
    const factor = 10 ** decimals;
    return Math.round(clamped * factor) / factor;
  }
  return clamped;
}

/** 0:01:32 (under an hour) or 1:02:03; invalid/negative => "0:00". */
export function formatDuration(ms) {
  const n = Number(ms);
  if (!Number.isFinite(n) || n <= 0) return '0:00';
  const totalSeconds = Math.floor(n / 1000);
  const seconds = totalSeconds % 60;
  const minutes = Math.floor(totalSeconds / 60) % 60;
  const hours = Math.floor(totalSeconds / 3600);
  const ss = String(seconds).padStart(2, '0');
  if (hours > 0) return `${hours}:${String(minutes).padStart(2, '0')}:${ss}`;
  return `${Math.floor(totalSeconds / 60)}:${ss}`;
}

function pad2(value) {
  return String(Math.max(0, Number(value) || 0)).padStart(2, '0');
}

/** `S01E02` (or `E02`) for episode items; empty string otherwise. */
export function episodeLabel(item) {
  if (!item) return '';
  const season = item.season_number;
  const episode = item.episode_number;
  if (season !== null && season !== undefined && episode !== null && episode !== undefined) {
    return `S${pad2(season)}E${pad2(episode)}`;
  }
  if (episode !== null && episode !== undefined) return `E${pad2(episode)}`;
  return '';
}
