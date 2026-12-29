// Vundabar Fixed-Page Reader — Manga / Comic / PDF / DjVu engine.
//
// Coordinates the fixed-page reading modes:
//   * single page (LTR/RTL), dual-page spread (`readerSpread`), continuous
//     webtoon (`manga_webtoon.js`),
//   * page loading with offline-ledger fallback (`ledger.getPage` /
//     `ledger.putPage`), decode to `ImageBitmap`, and hand-off to the
//     OffscreenCanvas worker (`manga_worker.js` + `worker.js` + worker_ring),
//   * zoom/pan (`manga_zoom.js`), HUD indicator/scrubber, TOC + bookmarks
//     (`manga_nav.js`), ambient prefetch (`manga_prefetch.js`),
//   * progress queueing (content anchor `{page_idx, pct}`) and multi-volume
//     edge-pull navigation (`prev_work` → `?page=last`, `next_work` → `?page=0`).

import { el, setHidden } from '../core/components.js';
import { ledger } from '../core/offline_ledger.js';
import * as apiRead from '../spaces/read/api_read.js';
import * as nav from './manga_nav.js';
import { openMangaToc, addMangaBookmark, openMangaModeMenu } from './manga_nav.js';
import { openJumpToPageDialog } from './novel_chrome.js';
import { createMangaZoom } from './manga_zoom.js';
import { createMangaRenderer } from './manga_worker.js';
import { createMangaPrefetch } from './manga_prefetch.js';
import { createWebtoonView } from './manga_webtoon.js';

export function createMangaReader({ shell }) {
  const { ctx, work, manifest, neighbors, body, root } = shell;
  const workId = work.id;
  const pages = Array.isArray(manifest?.pages) ? manifest.pages : [];
  const pageCount = nav.resolvePageCount(manifest);
  const pageUrlFor = (idx) => {
    const entry = pages[idx];
    return entry && entry.url ? entry.url : apiRead.pageUrl(workId, idx);
  };
  const prevWork = neighbors?.prev_work || null;
  const nextWork = neighbors?.next_work || null;
  const hasPrevWork = Boolean(prevWork);
  const hasNextWork = Boolean(nextWork);

  // --- state -----------------------------------------------------------------
  let destroyed = false;
  let mode = 'single';
  let rtl = false;
  let night = false;
  let page = 0;
  let lastRenderedPage = -1;
  let lastWheelAt = 0;
  let zoomCtl = null;
  let renderer = null;
  let token = 0;
  let bookmarkBusy = false;
  let webtoon = null;
  let loadController = null;
  let resizeRaf = 0;
  let redrawRaf = 0;
  let resizeObserver = null;

  const prefetch = createMangaPrefetch({ workId, pageCount, neighbors, isOfflineNow, pageUrlFor });

  // Initial page / direction from the route query, then saved progress.
  const qp = ctx?.query?.get ? ctx.query.get('page') : null;
  const pos = ctx?.query?.get ? ctx.query.get('pos') : null;
  const rtlQuery = ctx?.query?.get ? ctx.query.get('rtl') : null;
  const parsed = nav.parseInitialPage(qp, pageCount);
  if (parsed !== null) {
    page = parsed;
  } else if (pos === 'end' || pos === 'last') {
    page = pageCount ? pageCount - 1 : 0;
  } else if (pos === 'start' || pos === 'first') {
    page = 0;
  } else {
    page = nav.clampPage(work?.progress?.page_idx ?? 0, pageCount);
  }
  if (rtlQuery === '1' || rtlQuery === 'true') rtl = true;
  else if (rtlQuery === '0' || rtlQuery === 'false') rtl = false;
  else rtl = nav.isRtlLanguage(work?.language);

  function isOfflineNow() {
    try {
      return Boolean(shell.isOfflineNow && shell.isOfflineNow());
    } catch {
      return false;
    }
  }

  function activeMode() {
    return mode === 'dual' ? 'dual' : 'single';
  }

  function canvasWrap() {
    return renderer ? renderer.canvasWrap : null;
  }

  // --- progress --------------------------------------------------------------
  function currentPayload() {
    if (mode === 'webtoon' && webtoon) {
      return {
        chapter_idx: 0,
        block_idx: 0,
        char_offset: 0,
        page_idx: webtoon.currentPage(),
        pct: Math.max(0, Math.min(1, webtoon.progress())),
      };
    }
    const info = nav.indicatorText({ mode: activeMode(), page, pageCount, rtl });
    return {
      chapter_idx: 0,
      block_idx: 0,
      char_offset: 0,
      page_idx: page,
      pct: Math.max(0, Math.min(1, info.pct / 100)),
    };
  }

  function queueProgress() {
    if (shell.queueProgress) shell.queueProgress(currentPayload());
  }

  // --- HUD -------------------------------------------------------------------
  function updateHud() {
    if (destroyed) return;
    if (mode === 'webtoon' && webtoon) {
      const idx = webtoon.currentPage();
      shell.setIndicator(pageCount ? `Page ${idx + 1} / ${pageCount}` : 'Page 0 / 0');
      shell.setPct(Math.round(webtoon.progress() * 100));
      shell.setScrubberValue(Math.round(webtoon.progress() * 1000));
      shell.setPrevEnabled(!webtoon.isAtTop() || hasPrevWork);
      shell.setNextEnabled(!webtoon.isAtBottom() || hasNextWork);
      return;
    }
    const info = nav.indicatorText({ mode: activeMode(), page, pageCount, rtl });
    shell.setIndicator(info.text);
    shell.setPct(info.pct);
    shell.setScrubberValue(page);
    const canPrev = nav.prevTarget({ mode: activeMode(), page, pageCount, rtl }) !== null;
    const canNext = nav.nextTarget({ mode: activeMode(), page, pageCount, rtl }) !== null;
    shell.setPrevEnabled(canPrev || hasPrevWork);
    shell.setNextEnabled(canNext || hasNextWork);
  }

  function syncScrubber() {
    if (mode === 'webtoon' && webtoon) {
      shell.setScrubber({
        max: 1000,
        value: Math.round(webtoon.progress() * 1000),
        step: 1,
        label: 'Scroll position',
        onInput: (value) => {
          if (webtoon) webtoon.scrollToProgress(value / 1000);
        },
      });
      return;
    }
    shell.setScrubber({
      max: Math.max(0, pageCount - 1),
      value: page,
      step: 1,
      label: 'Page',
      onInput: (value) => {
        void goToPage(value);
      },
    });
  }

  function syncEdge() {
    if (destroyed) return;
    const labelFor = (dir) => {
      if (dir === 'backward') return prevWork ? `Previous: ${prevWork.title || 'work'}` : 'Previous';
      return nextWork ? `Next: ${nextWork.title || 'work'}` : 'Next';
    };
    const canGo = (dir) => (dir === 'backward' ? hasPrevWork : hasNextWork);
    const onCommit = (dir) => {
      if (dir === 'backward') goPrevWork();
      else goNextWork();
    };
    if (mode === 'webtoon') {
      shell.setEdge({
        axis: 'y',
        rtl: false,
        isBoundary: (dir) => (webtoon ? (dir === 'backward' ? webtoon.isAtTop() : webtoon.isAtBottom()) : false),
        canGo,
        labelFor,
        onCommit,
      });
      return;
    }
    shell.setEdge({
      axis: 'x',
      rtl,
      isBoundary: (dir) => {
        if (zoomCtl && zoomCtl.zoom > 1) return false;
        return dir === 'backward'
          ? nav.atStart({ mode: activeMode(), page, pageCount, rtl })
          : nav.atEnd({ mode: activeMode(), page, pageCount, rtl });
      },
      canGo,
      labelFor,
      onCommit,
    });
  }

  // --- navigation ------------------------------------------------------------
  function goNextWork() {
    if (!nextWork) return;
    if (shell.flushProgress) shell.flushProgress();
    ctx.navigate(apiRead.openRoute(nextWork.id, { page: 0 }));
  }

  function goPrevWork() {
    if (!prevWork) return;
    if (shell.flushProgress) shell.flushProgress();
    ctx.navigate(apiRead.openRoute(prevWork.id, mode === 'webtoon' ? { pos: 'end' } : { page: 'last' }));
  }

  async function next() {
    if (destroyed || pageCount === 0) return;
    if (mode === 'webtoon' && webtoon) {
      if (webtoon.isAtBottom()) {
        if (hasNextWork) goNextWork();
        return;
      }
      const cur = webtoon.currentPage();
      if (cur >= pageCount - 1) {
        webtoon.scrollToEnd();
        return;
      }
      webtoon.setPage(cur + 1, { smooth: true });
      return;
    }
    const target = nav.nextTarget({ mode: activeMode(), page, pageCount, rtl });
    if (target !== null) {
      await goToPage(target);
      return;
    }
    if (hasNextWork) goNextWork();
  }

  async function prev() {
    if (destroyed || pageCount === 0) return;
    if (mode === 'webtoon' && webtoon) {
      if (webtoon.isAtTop()) {
        if (hasPrevWork) goPrevWork();
        return;
      }
      const cur = webtoon.currentPage();
      if (cur <= 0) {
        webtoon.scrollToProgress(0);
        return;
      }
      webtoon.setPage(cur - 1, { smooth: true });
      return;
    }
    const target = nav.prevTarget({ mode: activeMode(), page, pageCount, rtl });
    if (target !== null) {
      await goToPage(target);
      return;
    }
    if (hasPrevWork) goPrevWork();
  }

  async function goToPage(target) {
    if (destroyed || pageCount === 0) return;
    const desired = nav.clampPage(target, pageCount);
    if (mode === 'webtoon' && webtoon) {
      webtoon.setPage(desired, { smooth: false });
      return;
    }
    if (desired === page && lastRenderedPage === desired) return;
    await renderAt(desired, { track: true });
  }

  // --- bitmap loading ---------------------------------------------------------
  function raceWithSignal(promise, signal) {
    if (!signal) return promise;
    if (signal.aborted) {
      const err = new Error('aborted');
      err.name = 'AbortError';
      return Promise.reject(err);
    }
    return new Promise((resolve, reject) => {
      const onAbort = () => {
        const err = new Error('aborted');
        err.name = 'AbortError';
        reject(err);
      };
      signal.addEventListener('abort', onAbort, { once: true });
      promise.then(
        (value) => {
          signal.removeEventListener('abort', onAbort);
          resolve(value);
        },
        (error) => {
          signal.removeEventListener('abort', onAbort);
          reject(error);
        },
      );
    });
  }

  async function loadPageBitmap(idx, signal) {
    const offline = isOfflineNow();
    // Always check the offline ledger first so prefetched pages are reused
    // without issuing a duplicate HTTP request when turning pages online.
    let blob = await ledger.getPage(workId, idx).catch(() => null);
    if (blob) {
      prefetch.markPrefetched(idx);
    } else if (offline) {
      const error = new Error('offline-missing');
      error.offlineMissing = true;
      throw error;
    } else {
      const pending = prefetch.getInFlight(idx);
      if (pending) {
        try {
          blob = await raceWithSignal(pending, signal);
        } catch (err) {
          if (err && err.name === 'AbortError') throw err;
          blob = null;
        }
      }
      if (!blob) {
        blob = await apiRead.fetchPageBlob(workId, idx, { signal });
        ledger.putPage(workId, idx, blob).catch(() => {});
        prefetch.markPrefetched(idx);
      }
    }
    try {
      return await createImageBitmap(blob);
    } catch (err) {
      if (err && err.name === 'AbortError') throw err;
      const error = new Error('decode-failed');
      error.offlineMissing = offline;
      throw error;
    }
  }

  function handleMissing(key) {
    if (destroyed) return;
    let idx = null;
    if (key) {
      const parsedIndex = Number(String(key).split(':').pop());
      if (Number.isFinite(parsedIndex)) idx = parsedIndex;
    }
    shell.showNotice(idx !== null ? `Page ${idx + 1} isn't cached offline.` : 'The page could not be drawn.', {
      actionLabel: 'Retry',
      onAction: () => {
        void renderAt(page, { track: false });
      },
    });
  }

  // --- rendering ----------------------------------------------------------------
  function redrawWithRing() {
    if (destroyed || mode === 'webtoon' || !renderer) return;
    clampPan();
    const layout = renderer.buildLayout();
    const visible = nav.visiblePages({ mode: activeMode(), page, pageCount, rtl });
    renderer.redraw(visible, layout);
  }

  function scheduleRedraw() {
    if (destroyed || redrawRaf) return;
    redrawRaf = requestAnimationFrame(() => {
      redrawRaf = 0;
      if (destroyed || mode === 'webtoon') return;
      redrawWithRing();
    });
  }

  async function renderAt(target, { track = true } = {}) {
    if (destroyed || !renderer) return false;
    const targetPage = nav.clampPage(target, pageCount);
    const visible = nav.visiblePages({ mode: activeMode(), page: targetPage, pageCount, rtl });
    const myToken = ++token;
    if (loadController) {
      try {
        loadController.abort();
      } catch {
        /* ignore */
      }
    }
    const controller = new AbortController();
    loadController = controller;
    shell.hideNotice();

    const results = await Promise.all(
      visible.map(async (item) => {
        try {
          const bitmap = await loadPageBitmap(item.idx, controller.signal);
          return { ...item, key: `${workId}:${item.idx}`, bitmap };
        } catch (err) {
          if (err && err.name === 'AbortError') return { ...item, key: `${workId}:${item.idx}`, aborted: true };
          return { ...item, key: `${workId}:${item.idx}`, error: err };
        }
      }),
    );

    if (myToken !== token || destroyed) {
      for (const item of results) {
        try {
          if (item.bitmap && typeof item.bitmap.close === 'function') item.bitmap.close();
        } catch {
          /* ignore */
        }
      }
      return false;
    }

    const loaded = results.filter((item) => item.bitmap);
    const failed = results.filter((item) => item.error);
    if (!loaded.length) {
      const first = visible[0]?.idx ?? targetPage;
      const offlineMissing = failed.some((item) => item.error && item.error.offlineMissing);
      shell.showNotice(offlineMissing ? `Page ${first + 1} isn't cached offline.` : `Page ${first + 1} could not be loaded.`, {
        actionLabel: 'Retry',
        onAction: () => {
          void renderAt(page, { track });
        },
      });
      return false;
    }

    if (failed.length) {
      const bad = failed[0];
      const offlineMissing = Boolean(bad.error && bad.error.offlineMissing);
      shell.showNotice(offlineMissing ? `Page ${bad.idx + 1} isn't cached offline.` : `Page ${bad.idx + 1} could not be loaded.`, {
        actionLabel: 'Retry',
        onAction: () => {
          void renderAt(page, { track });
        },
      });
    }

    const layout = renderer.buildLayout();
    const outcome = renderer.show(loaded, layout);
    if (outcome === 'retry') {
      return renderAt(targetPage, { track });
    }

    page = targetPage;
    lastRenderedPage = targetPage;
    syncEdge();
    updateHud();
    if (track) queueProgress();
    prefetch.prefetchAround({ targetPage, mode: mode === 'webtoon' ? 'webtoon' : activeMode(), rtl });
    return true;
  }

  // --- zoom / pan (delegated to manga_zoom.js) -----------------------------------
  function clampPan() {
    if (zoomCtl) zoomCtl.clampPan();
  }

  function zoomIn() {
    if (zoomCtl) zoomCtl.zoomIn();
  }

  function zoomOut() {
    if (zoomCtl) zoomCtl.zoomOut();
  }

  function resetZoom() {
    if (!zoomCtl) return;
    zoomCtl.reset();
    if (mode !== 'webtoon') redrawWithRing();
  }

  function toggleSpread() {
    void setMode(mode === 'dual' ? 'single' : 'dual');
  }

  function toggleWebtoon() {
    void setMode(mode === 'webtoon' ? 'single' : 'webtoon');
  }

  function toggleRtl() {
    rtl = !rtl;
    syncEdge();
    updateHud();
    if (mode !== 'webtoon') void renderAt(page, { track: false });
    shell.announce(rtl ? 'Right-to-left reading' : 'Left-to-right reading');
  }

  function toggleNight() {
    night = !night;
    const wrap = canvasWrap();
    if (wrap) wrap.dataset.night = night ? 'true' : 'false';
    shell.announce(night ? 'Night filter on' : 'Night filter off');
  }

  function goBoundary(where) {
    if (destroyed || pageCount === 0) return;
    void goToPage(where === 'start' ? 0 : pageCount - 1);
  }

  function openJumpPage() {
    if (destroyed || pageCount <= 1) return;
    const cur = mode === 'webtoon' && webtoon ? webtoon.currentPage() : page;
    openJumpToPageDialog({
      currentPage: cur + 1,
      pageCount,
      onJump: (targetIdx) => {
        void goToPage(targetIdx);
      },
    });
  }

  function onWheel(event) {
    if (destroyed || mode === 'webtoon' || (zoomCtl && zoomCtl.zoom > 1)) return;
    if (event.defaultPrevented || event.ctrlKey || event.metaKey) return;
    const delta = Math.abs(event.deltaY) >= Math.abs(event.deltaX) ? event.deltaY : event.deltaX;
    if (Math.abs(delta) < 8) return;
    const atStart = delta < 0 && nav.atStart({ mode: activeMode(), page, pageCount, rtl });
    const atEnd = delta > 0 && nav.atEnd({ mode: activeMode(), page, pageCount, rtl });
    if (atStart || atEnd) return;
    event.preventDefault();
    const now = Date.now();
    if (now - lastWheelAt < 140) return;
    lastWheelAt = now;
    if (delta > 0) void next();
    else void prev();
  }

  // --- webtoon mode ---------------------------------------------------------------
  function onWebtoonChange(idx) {
    if (destroyed || mode !== 'webtoon') return;
    page = idx;
    updateHud();
    queueProgress();
    prefetch.prefetchAround({ targetPage: idx, mode: 'webtoon', rtl: false });
  }

  function ensureWebtoon() {
    if (webtoon || destroyed) return;
    webtoon = createWebtoonView({
      workId,
      pages,
      pageUrl: pageUrlFor,
      gap: 8,
      isOffline: isOfflineNow,
      getCachedPage: (idx) => ledger.getPage(workId, idx),
      fetchPage: (idx) => prefetch.fetchPageBlob(idx),
      onPageChange: onWebtoonChange,
      onNeedCache: (idx) => prefetch.prefetchBlob(idx),
      reducedMotion: Boolean(shell.reducedMotion),
    });
    webtoon.attach(body);
    webtoon.start();
  }

  function destroyWebtoon() {
    if (!webtoon) return;
    try {
      webtoon.destroy();
    } catch {
      /* ignore */
    }
    webtoon = null;
  }

  async function setMode(nextMode) {
    if (destroyed || !nav.MANGA_MODES.includes(nextMode) || nextMode === mode) return;
    const wrap = canvasWrap();
    if (nextMode === 'webtoon') {
      const keep = page;
      mode = 'webtoon';
      ensureWebtoon();
      if (wrap) setHidden(wrap, true);
      syncScrubber();
      syncEdge();
      if (shell.setControls) shell.setControls({ zoom: false });
      updateHud();
      if (webtoon) webtoon.setPage(keep, { smooth: false });
      return;
    }
    let keep = page;
    if (mode === 'webtoon') {
      if (webtoon) keep = webtoon.currentPage();
      destroyWebtoon();
    }
    mode = nextMode;
    page = nav.clampPage(keep, pageCount);
    if (wrap) setHidden(wrap, false);
    if (shell.setControls) shell.setControls({ zoom: true });
    syncScrubber();
    syncEdge();
    updateHud();
    await renderAt(page, { track: true });
  }

  function openModeMenu(anchor) {
    openMangaModeMenu(anchor, {
      mode,
      rtl,
      onMode: (nextMode) => {
        void setMode(nextMode);
      },
      onRtl: (nextRtl) => {
        rtl = Boolean(nextRtl);
        syncEdge();
        updateHud();
        if (mode !== 'webtoon') void renderAt(page, { track: false });
        shell.announce(rtl ? 'Right-to-left reading' : 'Left-to-right reading');
      },
    });
  }

  // --- TOC / bookmarks (dialogs live in manga_nav.js) -------------------------------
  function openToc() {
    openMangaToc({
      workId,
      pageCount,
      currentPage: page,
      onSelectPage: (idx) => {
        void goToPage(idx);
      },
    });
  }

  async function addBookmark() {
    if (bookmarkBusy || destroyed || pageCount === 0) return;
    bookmarkBusy = true;
    try {
      const current = mode === 'webtoon' && webtoon ? webtoon.currentPage() : page;
      const label = await addMangaBookmark({ workId, page: current, pageCount });
      if (label) shell.announce(`Bookmark saved at ${label}`);
    } finally {
      bookmarkBusy = false;
    }
  }

  // --- lifecycle --------------------------------------------------------------
  function onResize() {
    if (destroyed || mode === 'webtoon' || !renderer) return;
    if (resizeRaf) return;
    resizeRaf = requestAnimationFrame(() => {
      resizeRaf = 0;
      if (destroyed || mode === 'webtoon' || !renderer) return;
      clampPan();
      if (renderer.isFallback()) void renderAt(page, { track: false });
      else redrawWithRing();
    });
  }

  async function start() {
    renderer = createMangaRenderer({
      workId,
      title: work.title || 'Work',
      body,
      root,
      getZoom: () => (zoomCtl ? zoomCtl.zoom : 1),
      getPan: () => ({ x: zoomCtl ? zoomCtl.panX : 0, y: zoomCtl ? zoomCtl.panY : 0 }),
      getLayoutMode: () => activeMode(),
      onMissing: (key) => handleMissing(key),
      onFallback: () => {
        Promise.resolve().then(() => {
          if (!destroyed && mode !== 'webtoon') void renderAt(page, { track: false });
        });
      },
    });
    const wrap = renderer.init();
    prefetch.setWorker(renderer.worker);
    zoomCtl = createMangaZoom({
      getViewport: () => {
        let rect = null;
        try {
          rect = wrap ? wrap.getBoundingClientRect() : null;
        } catch {
          rect = null;
        }
        return {
          width: (rect && rect.width) || body?.clientWidth || 640,
          height: (rect && rect.height) || body?.clientHeight || 480,
        };
      },
      getMode: () => mode,
      onRedraw: () => {
        if (mode !== 'webtoon' && !destroyed) redrawWithRing();
      },
      onZoomChange: ({ zoomed }) => {
        if (wrap) wrap.classList.toggle('is-zoomed', Boolean(zoomed));
        syncEdge();
      },
    });
    zoomCtl.bind(wrap);
    if (wrap) wrap.addEventListener('wheel', onWheel, { passive: false });
    if (shell.setControls) {
      shell.setControls({ search: false, toc: true, typography: false, mode: true, bookmark: true, annotations: false, zoom: true, translate: false });
    }
    syncScrubber();
    syncEdge();
    updateHud();
    if (pageCount === 0) {
      shell.showNotice('No pages are available for this work.', {
        actionLabel: 'Back to work',
        onAction: () => ctx.navigate(apiRead.workRoute(workId)),
      });
      return;
    }
    await renderAt(page, { track: true });
    if (destroyed) return;
    if (typeof ResizeObserver === 'function' && wrap) {
      resizeObserver = new ResizeObserver(onResize);
      resizeObserver.observe(wrap);
    }
    window.addEventListener('resize', onResize);
    void prefetch.prefetchNeighbors();
  }

  function destroy() {
    if (destroyed) return;
    destroyed = true;
    token += 1;
    if (loadController) {
      try {
        loadController.abort();
      } catch {
        /* ignore */
      }
      loadController = null;
    }
    if (resizeRaf) cancelAnimationFrame(resizeRaf);
    if (redrawRaf) cancelAnimationFrame(redrawRaf);
    if (resizeObserver) {
      try {
        resizeObserver.disconnect();
      } catch {
        /* ignore */
      }
      resizeObserver = null;
    }
    const wrap = canvasWrap();
    if (wrap) wrap.removeEventListener('wheel', onWheel);
    window.removeEventListener('resize', onResize);
    if (zoomCtl) {
      try {
        zoomCtl.destroy();
      } catch {
        /* ignore */
      }
      zoomCtl = null;
    }
    prefetch.destroy();
    destroyWebtoon();
    if (renderer) {
      try {
        renderer.destroy();
      } catch {
        /* ignore */
      }
      renderer = null;
    }
  }

  return {
    start,
    destroy,
    next,
    prev,
    nextChapter: () => (hasNextWork ? goNextWork() : void next()),
    prevChapter: () => (hasPrevWork ? goPrevWork() : void prev()),
    goBoundary,
    goToPage,
    zoomIn,
    zoomOut,
    resetZoom,
    toggleSpread,
    toggleWebtoon,
    toggleRtl,
    toggleNight,
    openToc,
    openModeMenu,
    openJumpPage,
    addBookmark,
    isRtl: () => rtl,
    isZoomed: () => Boolean(zoomCtl && zoomCtl.zoom > 1),
    currentPage: () => page,
    getMode: () => mode,
    pageCount,
  };
}

export default createMangaReader;
