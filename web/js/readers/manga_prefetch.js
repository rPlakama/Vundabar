// Vundabar Fixed-Page Reader — background page/neighbour prefetch.
//
// Best-effort work only: nothing here throws or surfaces errors. Visited and
// nearby pages are fetched into the offline ledger (`ledger.putPage`) so page
// turns keep working offline, and the worker ring is primed with the next /
// previous page URLs; neighbour works get their detail + manifest cached and
// their landing edge page (first for the next work, last for the previous)
// fetched + put into the ring so multi-volume edge pulls feel instant.

import { ledger } from '../core/offline_ledger.js';
import * as apiRead from '../spaces/read/api_read.js';
import * as nav from './manga_nav.js';

/**
 * @param {{
 *   workId: number|string,
 *   pageCount: number,
 *   neighbors: {prev_work?: object|null, next_work?: object|null},
 *   isOfflineNow: () => boolean,
 *   pageUrlFor: (idx: number) => string,
 *   onWorker?: (worker: Worker|null) => void,
 * }} options
 */
export function createMangaPrefetch({ workId, pageCount, neighbors, isOfflineNow, pageUrlFor } = {}) {
  const prefetched = new Set();
  const prefetching = new Set();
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

  function postWorker(workIdForPages, items) {
    if (destroyed || !worker || !items || !items.length) return;
    try {
      worker.postMessage({ type: 'prefetch', workId: workIdForPages, items });
    } catch {
      /* best effort */
    }
  }

  /** Fetch one page blob and store it in the ledger (deduped, online only). */
  function prefetchBlob(idx) {
    if (destroyed || offline()) return;
    if (idx < 0 || idx >= pageCount) return;
    const key = `${workId}:${idx}`;
    if (prefetched.has(key) || prefetching.has(key)) return;
    prefetching.add(key);
    apiRead
      .fetchPageBlob(workId, idx)
      .then((blob) => ledger.putPage(workId, idx, blob))
      .then(() => {
        prefetched.add(key);
      })
      .catch(() => {
        /* best effort */
      })
      .finally(() => {
        prefetching.delete(key);
      });
  }

  /** Cache + ring-prefetch the pages adjacent to `targetPage` for the current mode. */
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
    const items = [];
    for (const idx of targets) {
      if (idx === targetPage) continue;
      prefetchBlob(idx);
      items.push({ idx, url: pageUrlFor(idx) });
    }
    postWorker(workId, items);
  }

  /**
   * Warm neighbour works: detail JSON + manifest in the ledger, landing edge
   * page blob in the ledger, and the edge page URL in the worker ring.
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
        const entry = Array.isArray(otherManifest.pages) ? otherManifest.pages[idx] : null;
        const url = entry && entry.url ? entry.url : apiRead.pageUrl(id, idx);
        try {
          const blob = await apiRead.fetchPageBlob(id, idx);
          await ledger.putPage(id, idx, blob).catch(() => {});
        } catch {
          /* best effort */
        }
        postWorker(id, [{ idx, url }]);
      } catch {
        /* best effort */
      }
    }
  }

  function destroy() {
    destroyed = true;
    worker = null;
    prefetched.clear();
    prefetching.clear();
  }

  return { setWorker, prefetchBlob, prefetchAround, prefetchNeighbors, destroy };
}

export default createMangaPrefetch;
