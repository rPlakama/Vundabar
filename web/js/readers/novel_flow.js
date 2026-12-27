// Vundabar Reflowable Novel Reader — chapter/cache flow helpers.
//
// Owns the offline-first chapter source: online `GET /chapters/:idx?lang=...
// &original=1` with a ledger fallback (`ledger.getChapter`), ledger caching of
// fetched chapters, prefetch of the current + next + previous chapter, and the
// cached annotation/bookmark lists used when the network is unavailable.

import { showSnackbar } from '../core/components.js';
import { ledger } from '../core/offline_ledger.js';
import * as apiRead from '../spaces/read/api_read.js';
import { blockExcerpt } from './novel_measure.js';
import { measureScroll } from './novel_pager.js';
import { chapterLabel } from './novel_chrome.js';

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

function finite(value, fallback = 0) {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

function clampInt(value, min, max) {
  const n = Math.round(finite(value, min));
  return Math.max(min, Math.min(max, n));
}

export function normalizeChapters(manifest, work) {
  const raw = Array.isArray(manifest?.chapters) ? manifest.chapters : [];
  const list = raw.map((chapter, position) => ({
    index: Number.isFinite(Number(chapter?.index)) ? Number(chapter.index) : position,
    title: chapter && chapter.title ? String(chapter.title) : `Chapter ${position + 1}`,
    word_count: Number(chapter?.word_count) || 0,
    has_translation: Boolean(chapter?.has_translation),
  }));
  if (list.length) {
    list.sort((a, b) => a.index - b.index);
    return list;
  }
  const count = Math.max(1, Math.floor(finite(work?.chapter_count, 1)));
  return Array.from({ length: count }, (_, i) => ({ index: i, title: `Chapter ${i + 1}`, word_count: 0, has_translation: false }));
}

export function resolveNovelStart({ query, work, chapterCount }) {
  const getQuery = (name) => (query && typeof query.get === 'function' ? query.get(name) : null);
  const qChapter = getQuery('chapter');
  const qPage = getQuery('page');
  const qPos = getQuery('pos');
  const hasExplicitChapter = qChapter !== null && qChapter !== '';
  const progress = work?.progress || null;
  let startChapter = hasExplicitChapter ? clampInt(qChapter, 0, chapterCount - 1) : 0;
  const startSpec = { page: null, pos: null, blockIdx: null, charOffset: 0, pageLast: false };
  const posValue = qPos === null ? null : String(qPos).toLowerCase();
  if (posValue === 'end' || posValue === 'last') {
    startSpec.pos = 'end';
    if (!hasExplicitChapter) startChapter = chapterCount - 1;
  } else if (posValue === 'start' || posValue === 'first') {
    startSpec.pos = 'start';
    if (!hasExplicitChapter) startChapter = 0;
  } else if (qPage === 'last' || qPage === 'end') {
    startSpec.pageLast = true;
    if (!hasExplicitChapter && progress) startChapter = clampInt(progress.chapter_idx, 0, chapterCount - 1);
  } else if (qPage !== null && qPage !== '') {
    startSpec.page = Math.max(0, Math.round(finite(qPage, 0)));
    if (!hasExplicitChapter && progress) startChapter = clampInt(progress.chapter_idx, 0, chapterCount - 1);
  } else if (hasExplicitChapter) {
    startSpec.page = 0;
  } else if (progress) {
    startChapter = clampInt(progress.chapter_idx, 0, chapterCount - 1);
    const blockIdx = Math.round(finite(progress.block_idx, 0));
    const charOffset = Math.max(0, Math.round(finite(progress.char_offset, 0)));
    if (blockIdx > 0 || charOffset > 0) {
      startSpec.blockIdx = blockIdx;
      startSpec.charOffset = charOffset;
    } else startSpec.page = Math.max(0, Math.round(finite(progress.page_idx, 0)));
  } else {
    startSpec.page = 0;
  }
  return { startChapter, startSpec };
}

export function buildNovelEdgeConfig({
  mode,
  chapterIdx,
  chapterCount,
  chapterList,
  prevWork,
  nextWork,
  getPage,
  getPageCount,
  getScroller,
  onBackward,
  onForward,
}) {
  const hasPrevWork = Boolean(prevWork);
  const hasNextWork = Boolean(nextWork);
  return {
    axis: mode === 'scroll' ? 'y' : 'x',
    rtl: false,
    isBoundary: (dir) => {
      if (mode === 'scroll') {
        const info = measureScroll({ scroller: getScroller() });
        return dir === 'backward' ? info.atTop : info.atBottom;
      }
      return dir === 'backward' ? getPage() <= 0 : getPage() >= getPageCount() - 1;
    },
    canGo: (dir) => (dir === 'backward' ? chapterIdx > 0 || hasPrevWork : chapterIdx < chapterCount - 1 || hasNextWork),
    labelFor: (dir) => {
      if (dir === 'backward') {
        if (chapterIdx > 0) return `Previous chapter: ${chapterLabel(chapterList, chapterIdx - 1)}`;
        return prevWork ? `Previous: ${prevWork.title || 'book'}` : 'Previous';
      }
      if (chapterIdx < chapterCount - 1) return `Next chapter: ${chapterLabel(chapterList, chapterIdx + 1)}`;
      return nextWork ? `Next: ${nextWork.title || 'book'}` : 'Next';
    },
    onCommit: (dir) => {
      if (dir === 'backward') void onBackward();
      else void onForward();
    },
  };
}

export async function saveNovelBookmark({ workId, content, chapterIdx, page, anchor, pct, announce }) {
  try {
    const excerpt = blockExcerpt({ content, blockIdx: anchor.blockIdx, maxChars: 42 });
    const base = `Ch. ${chapterIdx + 1}`;
    const label = (excerpt ? `${base} · ${excerpt}` : `${base} · Page ${page + 1}`).slice(0, 120);
    await apiRead.addBookmark(workId, {
      chapter_idx: chapterIdx,
      block_idx: anchor.blockIdx,
      char_offset: anchor.charOffset,
      pct,
      label,
    });
    showSnackbar('Bookmark saved', { variant: 'success' });
    if (typeof announce === 'function') announce('Bookmark saved');
  } catch (err) {
    showSnackbar(apiRead.errorMessage(err, 'Could not save bookmark.'), { variant: 'error' });
  }
}

export default createNovelSource;
