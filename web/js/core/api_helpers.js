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
