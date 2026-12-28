// Pure URL/query/error helpers shared across core, Watch, Read, and Admin API modules.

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
