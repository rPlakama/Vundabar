// Vundabar Reflowable Novel Reader — chapter/cache flow helpers.
//
// Owns the offline-first chapter source: online `GET /chapters/:idx?lang=...
// &original=1` with a ledger fallback (`ledger.getChapter`), ledger caching of
// fetched chapters, prefetch of the current + next + previous chapter, and the
// cached annotation/bookmark lists used when the network is unavailable.

import { ledger } from '../core/offline_ledger.js';
import * as apiRead from '../spaces/read/api_read.js';

/**
 * @param {{
 *   workId: number|string,
 *   targetLang: string,
 *   isOfflineNow: () => boolean,
 * }} options
 */
export function createNovelSource({ workId, targetLang = 'en', isOfflineNow } = {}) {
  const prefetched = new Set();
  const prefetching = new Set();
  let destroyed = false;

  function offline() {
    try {
      if (isOfflineNow && isOfflineNow()) return true;
    } catch {
      /* ignore */
    }
    return typeof navigator !== 'undefined' && navigator.onLine === false;
  }

  function offlineError() {
    const error = new Error('offline');
    error.offline = true;
    return error;
  }

  /**
   * Fetch a chapter (translated HTML + original when available), falling back
   * to the ledger cache. Throws an `offline`-flagged error when nothing is
   * cached; rethrows HTTP errors when online.
   * @returns {Promise<{chapter: object, fromCache: boolean}>}
   */
  async function fetchChapter(idx) {
    const cacheKey = `${workId}:${idx}`;
    if (offline()) {
      const cached = await ledger.getChapter(workId, idx).catch(() => null);
      if (cached) return { chapter: cached, fromCache: true };
      throw offlineError();
    }
    try {
      const data = await apiRead.getChapter(workId, idx, { lang: targetLang, original: true });
      if (data && typeof data === 'object') {
        prefetched.add(cacheKey);
        ledger.cacheChapter(workId, idx, data).catch(() => {});
      }
      return { chapter: data, fromCache: false };
    } catch (err) {
      if (err && err.name === 'AbortError') throw err;
      const cached = await ledger.getChapter(workId, idx).catch(() => null);
      if (cached) return { chapter: cached, fromCache: true };
      if (offline()) throw offlineError();
      throw err;
    }
  }

  /**
   * Best-effort prefetch of current + next + previous chapters into the
   * ledger (`ledger.cacheChapter`) so offline page turns keep working.
   */
  function prefetchChapters(centerIdx, chapterCount = 0) {
    if (destroyed || offline()) return;
    const total = Math.max(1, Math.floor(Number(chapterCount) || 0));
    for (const idx of [centerIdx, centerIdx + 1, centerIdx - 1]) {
      if (idx < 0 || idx >= total) continue;
      const cacheKey = `${workId}:${idx}`;
      if (prefetched.has(cacheKey) || prefetching.has(cacheKey)) continue;
      prefetching.add(cacheKey);
      apiRead
        .getChapter(workId, idx, { lang: targetLang, original: true })
        .then((data) => {
          if (!data || typeof data !== 'object') return null;
          prefetched.add(cacheKey);
          return ledger.cacheChapter(workId, idx, data);
        })
        .catch(() => {
          /* best effort */
        })
        .finally(() => {
          prefetching.delete(cacheKey);
        });
    }
  }

  /** Fetch the work's annotations, falling back to the cached list. */
  async function loadAnnotations() {
    try {
      const list = await apiRead.getAnnotations(workId);
      const array = Array.isArray(list) ? list : [];
      ledger.cacheJson(`annotations:${workId}`, array).catch(() => {});
      return array;
    } catch {
      const cached = await ledger.getJson(`annotations:${workId}`).catch(() => null);
      return Array.isArray(cached) ? cached : [];
    }
  }

  /** Fetch the work's bookmarks, falling back to the cached list. */
  async function fetchBookmarks() {
    try {
      const list = await apiRead.getBookmarks(workId);
      const array = Array.isArray(list) ? list : [];
      ledger.cacheJson(`bookmarks:${workId}`, array).catch(() => {});
      return array;
    } catch {
      const cached = await ledger.getJson(`bookmarks:${workId}`).catch(() => null);
      return Array.isArray(cached) ? cached : [];
    }
  }

  function destroy() {
    destroyed = true;
    prefetched.clear();
    prefetching.clear();
  }

  return { fetchChapter, prefetchChapters, loadAnnotations, fetchBookmarks, destroy };
}

export default createNovelSource;
