// Vundabar Fixed-Page Reader — pure LRU bitmap ring.
//
// The OffscreenCanvas worker (`worker.js`) keeps decoded `ImageBitmap`s in this
// ring keyed by `<workId>:<pageIdx>`. The ring enforces a strict byte budget
// (default 128 MiB, well under the 150 MiB reader cap) and an entry-count
// budget; the least-recently-used entries are evicted until both hold.
//
// Invariants:
//   * `stats().bytes` is never greater than `maxBytes` after `put()` returns.
//   * `put(key, entry)` stores the entry with O(1) bookkeeping and returns
//     `true`, or returns `false` without storing when the entry alone exceeds
//     the byte budget (the ring is drained first so no stale bitmaps linger).
//   * `get(key)` refreshes recency; `has(key)` does not.
//   * No DOM/global access at import time, so Node tests import this directly.

export const DEFAULT_MAX_BYTES = 128 * 1024 * 1024;
export const DEFAULT_MAX_ENTRIES = 24;

/** Coerce a positive finite byte budget; invalid values fall back. */
function budgetBytes(value, fallback) {
  const n = Number(value);
  if (!Number.isFinite(n) || n <= 0) return fallback;
  return Math.max(1, Math.floor(n));
}

/** Coerce a positive integer entry budget; invalid values fall back. */
function budgetEntries(value, fallback) {
  const n = Number(value);
  if (!Number.isFinite(n) || n < 1) return fallback;
  return Math.max(1, Math.floor(n));
}

/** Coerce an entry's `bytes` field; returns null when unusable. */
function entryBytes(entry) {
  if (entry === null || typeof entry !== 'object') return null;
  const n = Number(entry.bytes);
  if (!Number.isFinite(n) || n < 0) return null;
  return Math.ceil(n);
}

/**
 * Create a least-recently-used bitmap ring.
 *
 * @param {{ maxBytes?: number, maxEntries?: number }} [options]
 * @returns {{
 *   put: (key: string, entry: { bytes: number } & Record<string, unknown>) => boolean,
 *   get: (key: string) => (object | undefined),
 *   has: (key: string) => boolean,
 *   delete: (key: string) => boolean,
 *   clear: () => number,
 *   keys: () => string[],
 *   stats: () => { bytes: number, entries: number, evicted: number, maxBytes: number, maxEntries: number },
 * }}
 */
export function createBitmapRing({ maxBytes = DEFAULT_MAX_BYTES, maxEntries = DEFAULT_MAX_ENTRIES } = {}) {
  const byteBudget = budgetBytes(maxBytes, DEFAULT_MAX_BYTES);
  const entryBudget = budgetEntries(maxEntries, DEFAULT_MAX_ENTRIES);
  /** @type {Map<string, { entry: object, bytes: number }>} */
  const entries = new Map();
  let usedBytes = 0;
  let evicted = 0;

  function drop(key) {
    const record = entries.get(key);
    if (!record) return false;
    entries.delete(key);
    usedBytes -= record.bytes;
    if (usedBytes < 0) usedBytes = 0;
    return true;
  }

  function drain(countEvicted = true) {
    const count = entries.size;
    entries.clear();
    usedBytes = 0;
    if (countEvicted) evicted += count;
    return count;
  }

  function normalizeKey(key) {
    if (key === undefined || key === null) return null;
    return typeof key === 'string' ? key : String(key);
  }

  function put(key, entry) {
    const k = normalizeKey(key);
    if (k === null) return false;
    const bytes = entryBytes(entry);
    if (bytes === null) return false;

    // Remove an existing copy first so the new value is always the most recent
    // and bytes are accounted exactly once.
    if (entries.has(k)) drop(k);

    // A single entry that cannot fit is rejected, and stale bitmaps are
    // drained eagerly so memory is returned to the browser right away.
    if (bytes > byteBudget || entryBudget < 1) {
      drain();
      return false;
    }

    entries.set(k, { entry, bytes });
    usedBytes += bytes;

    // Evict oldest entries until both budgets hold. The just-inserted key is
    // the newest, so iterating from the front never evicts it while others
    // remain; the loop condition also guards the degenerate single-entry case.
    while ((usedBytes > byteBudget || entries.size > entryBudget) && entries.size > 1) {
      const oldest = entries.keys().next();
      if (oldest.done) break;
      if (oldest.value === k) break;
      drop(oldest.value);
      evicted += 1;
    }
    return true;
  }

  function get(key) {
    const k = normalizeKey(key);
    if (k === null) return undefined;
    const record = entries.get(k);
    if (!record) return undefined;
    // Refresh recency: re-insert at the tail of the Map iteration order.
    entries.delete(k);
    entries.set(k, record);
    return record.entry;
  }

  function has(key) {
    const k = normalizeKey(key);
    return k !== null && entries.has(k);
  }

  function remove(key) {
    const k = normalizeKey(key);
    if (k === null) return false;
    return drop(k);
  }

  function clear() {
    return drain(false);
  }

  function keys() {
    return Array.from(entries.keys());
  }

  function stats() {
    let bytes = 0;
    for (const record of entries.values()) bytes += record.bytes;
    return {
      bytes,
      entries: entries.size,
      evicted,
      maxBytes: byteBudget,
      maxEntries: entryBudget,
    };
  }

  return { put, get, has, delete: remove, clear, keys, stats };
}

export default createBitmapRing;
