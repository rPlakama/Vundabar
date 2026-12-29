// Vundabar Fixed-Page Reader — background page/neighbour prefetch.
//
// Best-effort work only: nothing here throws or surfaces errors. Visited and
// nearby pages are fetched once into the offline ledger (`ledger.putPage`) with
// in-flight promise deduplication so page turns, webtoon `<img>` loads and
// background prefetch share a single HTTP request per page. Neighbour works
// get their detail + manifest + landing edge page cached in the ledger.

import { ledger } from '../core/offline_ledger.js';
import * as apiRead from '../spaces/read/api_read.js';
import * as nav from './manga_nav.js';

/**
 * @param {{
 *   workId: number|string,
 *   pageCount: number,
 *   neighbors: {prev_work?: object|null, next_work?: object|null},
 *   isOfflineNow: () => boolean,
 *   pageUrlFor?: (idx: number) => string,
 * }} options
 */
export function createMangaPrefetch({ workId, pageCount, neighbors, isOfflineNow } = {}) {
  const prefetched = new Set();
  const inFlight = new Map();
  let worker = null;
  let destroyed = false;
  const prevWork = neighbors?.prev_work || null;
  const nextWork = neighbors?.next_work || null;

  function offline() {
    try {
      return Boolean(isOfflineNow && isOfflineNow());
    } catch {
      return false;
    }
  }

  function setWorker(next) {
    worker = next || null;
  }

  function keyFor(targetWorkId, idx) {
    return `${targetWorkId}:${idx}`;
  }

  function markPrefetched(idx, targetWorkId = workId) {
    prefetched.add(keyFor(targetWorkId, idx));
  }

  function getInFlight(idx, targetWorkId = workId) {
    return inFlight.get(keyFor(targetWorkId, idx)) || null;
  }

  /**
   * Fetch a page blob with ledger check + in-flight deduplication so active
   * renders, webtoon loads and prefetch never issue duplicate HTTP requests.
   */
  function fetchAndCache(targetWorkId, idx) {
    const key = keyFor(targetWorkId, idx);
    const existing = inFlight.get(key);
    if (existing) return existing;
    const promise = (async () => {
      const cached = await ledger.getPage(targetWorkId, idx).catch(() => null);
      if (cached) {
        prefetched.add(key);
        return cached;
      }
      if (destroyed || offline()) return null;
      const blob = await apiRead.fetchPageBlob(targetWorkId, idx);
      await ledger.putPage(targetWorkId, idx, blob).catch(() => {});
      prefetched.add(key);
      return blob;
    })();
    inFlight.set(key, promise);
    promise.then(
      () => inFlight.delete(key),
      () => inFlight.delete(key),
    );
    return promise;
  }

  /** Fetch one page blob for the current work (deduped against in-flight & IDB). */
  function fetchPageBlob(idx) {
    if (idx < 0 || idx >= pageCount) return Promise.resolve(null);
    return fetchAndCache(workId, idx);
  }

  /** Best-effort background fetch of one page blob into the ledger. */
  function prefetchBlob(idx) {
    if (destroyed || offline()) return;
    if (idx < 0 || idx >= pageCount) return;
    const key = keyFor(workId, idx);
    if (prefetched.has(key) || inFlight.has(key)) return;
    fetchAndCache(workId, idx).catch(() => {
      /* best effort */
    });
  }

  /** Cache the pages adjacent to `targetPage` for the current reading mode. */
  function prefetchAround({ targetPage = 0, mode = 'single', rtl = false } = {}) {
    if (destroyed || offline() || pageCount === 0) return;
    const targets = new Set();
    if (mode === 'webtoon') {
      if (targetPage + 1 < pageCount) targets.add(targetPage + 1);
      if (targetPage - 1 >= 0) targets.add(targetPage - 1);
    } else {
      const active = mode === 'dual' ? 'dual' : 'single';
      const nextPage = nav.nextTarget({ mode: active, page: targetPage, pageCount, rtl });
      const prevPage = nav.prevTarget({ mode: active, page: targetPage, pageCount, rtl });
      if (nextPage !== null) targets.add(nextPage);
      if (prevPage !== null) targets.add(prevPage);
    }
    for (const idx of targets) {
      if (idx === targetPage) continue;
      prefetchBlob(idx);
    }
  }

  /**
   * Warm neighbour works: detail JSON + manifest + landing edge page blob
   * in the ledger (single fetch per edge page, reused when navigating).
   */
  async function prefetchNeighbors() {
    if (destroyed || offline()) return;
    const jobs = [];
    if (nextWork) jobs.push({ work: nextWork, edge: 'first' });
    if (prevWork) jobs.push({ work: prevWork, edge: 'last' });
    for (const job of jobs) {
      const id = job.work.id;
      try {
        const [detail, otherManifest] = await Promise.all([apiRead.getWork(id), apiRead.getPages(id)]);
        if (destroyed) return;
        await ledger.cacheJson(`work:${id}`, detail).catch(() => {});
        await ledger.cacheManifest(id, otherManifest).catch(() => {});
        const count = nav.resolvePageCount(otherManifest);
        if (count <= 0) continue;
        const idx = job.edge === 'first' ? 0 : count - 1;
        await fetchAndCache(id, idx).catch(() => {
          /* best effort */
        });
      } catch {
        /* best effort */
      }
    }
  }

  function destroy() {
    destroyed = true;
    worker = null;
    prefetched.clear();
    inFlight.clear();
  }

  return {
    setWorker,
    markPrefetched,
    getInFlight,
    fetchPageBlob,
    prefetchBlob,
    prefetchAround,
    prefetchNeighbors,
    destroy,
  };
}

export default createMangaPrefetch;
