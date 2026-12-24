// Vundabar Fixed-Page Reader — Manga / Comic / PDF / DjVu engine.
//
// Drives the OffscreenCanvas worker (`worker.js` + `worker_ring.js`) for
// single-page and dual-page spread modes, and the continuous webtoon scroller
// (`manga_webtoon.js`). Main-thread responsibilities:
//   * fetch page blobs (cache-aware: offline reads `ledger.getPage`; online
//     fetches + stores visited pages in the ledger),
//   * decode to `ImageBitmap` and transfer to the worker for drawing,
//   * prefetch the next/previous spread + neighbour works' manifests and
//     edge pages into the worker ring and the offline ledger,
//   * HUD (indicator, scrubber, prev/next enablement), zoom/pan, mode menu,
//     TOC + bookmarks, progress queueing and edge-pull navigation.

import { el, openMenu, setHidden } from '../../core/components.js';
import { ledger } from '../../core/offline_ledger.js';
import * as apiRead from '../spaces/read/api_read.js';
import * as nav from './manga_nav.js';
import { openMangaToc, addMangaBookmark } from './manga_nav.js';
import { createMangaZoom } from './manga_zoom.js';
import { createWebtoonView } from './manga_webtoon.js';

const PAGE_GAP = 8;

function closeBitmap(bitmap) {
  if (!bitmap) return;
  try {
    if (typeof bitmap.close === 'function') bitmap.close();
  } catch {
    /* already detached */
  }
}

function stageBackground(root) {
  try {
    const styles = getComputedStyle(root);
    const color = styles.getPropertyValue('--md-sys-color-surface-container-lowest').trim();
    if (color) return color;
  } catch {
    /* fall through */
  }
  return '#141218';
}

/**
 * Create the fixed-page reader engine.
 * @param {{ shell: object }} options
 */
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
  let page = 0;
  let lastRenderedPage = -1;
  let zoomCtl = null;
  let token = 0;
  let requestSeq = 0;
  let bookmarkBusy = false;
  let fallbackMain = false;
  let worker = null;
  let canvas = null;
  let canvasWrap = null;
  let webtoon = null;
  let loadController = null;
  let resizeRaf = 0;
  let redrawRaf = 0;
  let resizeObserver = null;
  let lastMainBitmaps = [];
  const prefetched = new Set();
  const prefetching = new Set();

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
      const count = pageCount;
      const pct = Math.round(webtoon.progress() * 100);
      shell.setIndicator(count ? `Page ${idx + 1} / ${count}` : 'Page 0 / 0');
      shell.setPct(pct);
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
        goToPage(value);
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

  async function loadPageBitmap(idx, signal) {
    const offline = isOfflineNow();
    let blob = null;
    if (offline) {
      blob = await ledger.getPage(workId, idx).catch(() => null);
      if (!blob) {
        const error = new Error('offline-missing');
        error.offlineMissing = true;
        throw error;
      }
    } else {
      try {
        blob = await apiRead.fetchPageBlob(workId, idx, { signal });
        ledger.putPage(workId, idx, blob).catch(() => {});
      } catch (err) {
        if (err && err.name === 'AbortError') throw err;
        const cached = await ledger.getPage(workId, idx).catch(() => null);
        if (cached) {
          blob = cached;
        } else {
          throw err;
        }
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

  function buildLayout() {
    let width = 0;
    let height = 0;
    try {
      const rect = canvasWrap ? canvasWrap.getBoundingClientRect() : null;
      if (rect && rect.width > 0 && rect.height > 0) {
        width = Math.round(rect.width);
        height = Math.round(rect.height);
      }
    } catch {
      /* fall through */
    }
    if (!width) width = Math.max(1, body?.clientWidth || root?.clientWidth || 640);
    if (!height) height = Math.max(1, body?.clientHeight || root?.clientHeight || 480);
    return {
      mode: activeMode(),
      fit: 'contain',
      zoom: zoomCtl ? zoomCtl.zoom : 1,
      panX: zoomCtl ? zoomCtl.panX : 0,
      panY: zoomCtl ? zoomCtl.panY : 0,
      gap: PAGE_GAP,
      canvasWidth: width,
      canvasHeight: height,
      dpr: Math.min(2, Math.max(1, (typeof window !== 'undefined' && window.devicePixelRatio) || 1)),
      background: stageBackground(root),
    };
  }

  function drawMainFallback(loaded, layout) {
    if (!canvas) return;
    const cssWidth = layout.canvasWidth;
    const cssHeight = layout.canvasHeight;
    const dpr = layout.dpr || 1;
    canvas.width = Math.max(1, Math.round(cssWidth * dpr));
    canvas.height = Math.max(1, Math.round(cssHeight * dpr));
    const context = canvas.getContext('2d');
    if (!context) return;
    context.setTransform(dpr, 0, 0, dpr, 0, 0);
    context.fillStyle = layout.background || '#141218';
    context.fillRect(0, 0, cssWidth, cssHeight);
    const gap = layout.gap || 0;
    for (const item of loaded) {
      const bitmap = item.bitmap;
      if (!bitmap) continue;
      const slot =
        item.slot === 'left'
          ? { x: 0, y: 0, w: Math.max(1, (cssWidth - gap) / 2), h: cssHeight }
          : item.slot === 'right'
            ? { x: (cssWidth + gap) / 2, y: 0, w: Math.max(1, (cssWidth - gap) / 2), h: cssHeight }
            : { x: 0, y: 0, w: cssWidth, h: cssHeight };
      const bw = Math.max(1, bitmap.width || 1);
      const bh = Math.max(1, bitmap.height || 1);
      const base = Math.min(slot.w / bw, slot.h / bh);
      const scale = base * layout.zoom;
      const dw = bw * scale;
      const dh = bh * scale;
      const dx = slot.x + (slot.w - dw) / 2 + layout.panX;
      const dy = slot.y + (slot.h - dh) / 2 + layout.panY;
      try {
        context.drawImage(bitmap, dx, dy, dw, dh);
      } catch {
        /* skip corrupt frame */
      }
    }
  }

  function updateRingAttrs(stats) {
    if (!stats || !root) return;
    try {
      root.dataset.ringBytes = String(stats.bytes ?? 0);
      root.dataset.ringEntries = String(stats.entries ?? 0);
      root.dataset.ringEvicted = String(stats.evicted ?? 0);
    } catch {
      /* ignore */
    }
  }

  function onWorkerMessage(event) {
    const message = event && event.data;
    if (!message || destroyed) return;
    if (message.type === 'drawn') {
      updateRingAttrs(message.stats);
      if (Array.isArray(message.missing) && message.missing.length) {
        const key = String(message.missing[0] || '');
        const idx = Number(key.split(':').pop());
        shell.showNotice(`Page ${Number.isFinite(idx) ? idx + 1 : ''} isn't cached offline.`, {
          actionLabel: 'Retry',
          onAction: () => renderAt(page, { track: false }),
        });
      }
    } else if (message.type === 'stats') {
      updateRingAttrs(message.stats);
    } else if (message.type === 'error') {
      shell.showNotice('The page could not be drawn.', {
        actionLabel: 'Retry',
        onAction: () => renderAt(page, { track: false }),
      });
    }
  }

  function switchToMainFallback() {
    if (fallbackMain || destroyed) return;
    fallbackMain = true;
    try {
      if (worker) worker.terminate();
    } catch {
      /* ignore */
    }
    worker = null;
    // The old canvas is bound to the OffscreenCanvas; replace it with a fresh
    // element that can be drawn on the main thread.
    if (canvas && canvas.parentNode) {
      const fresh = el('canvas', {
        id: 'manga-canvas',
        class: 'manga-canvas',
        role: 'img',
        'aria-label': `Page image for ${work.title || 'this work'}`,
      });
      canvas.parentNode.replaceChild(fresh, canvas);
      canvas = fresh;
    }
    if (mode !== 'webtoon') renderAt(page, { track: false });
  }

  function initWorker() {
    try {
      if (canvas && typeof canvas.transferControlToOffscreen === 'function' && typeof Worker === 'function') {
        const offscreen = canvas.transferControlToOffscreen();
        worker = new Worker('/js/readers/worker.js', { type: 'module' });
        worker.addEventListener('message', onWorkerMessage);
        worker.addEventListener('error', (event) => {
          if (event && typeof event.preventDefault === 'function') event.preventDefault();
          switchToMainFallback();
        });
        worker.postMessage({ type: 'init', canvas: offscreen }, [offscreen]);
        return;
      }
    } catch {
      /* fall through to the main-thread renderer */
    }
    switchToMainFallback();
  }

  function prefetchBlob(idx) {
    if (destroyed || isOfflineNow()) return;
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

  function prefetchAround(targetPage) {
    if (destroyed || isOfflineNow() || pageCount === 0) return;
    const targets = new Set();
    if (mode === 'webtoon') {
      if (targetPage + 1 < pageCount) targets.add(targetPage + 1);
      if (targetPage - 1 >= 0) targets.add(targetPage - 1);
    } else {
      const nextPage = nav.nextTarget({ mode: activeMode(), page: targetPage, pageCount, rtl });
      const prevPage = nav.prevTarget({ mode: activeMode(), page: targetPage, pageCount, rtl });
      if (nextPage !== null) targets.add(nextPage);
      if (prevPage !== null) targets.add(prevPage);
    }
    const workerItems = [];
    for (const idx of targets) {
      if (idx === targetPage) continue;
      prefetchBlob(idx);
      workerItems.push({ idx, url: pageUrlFor(idx) });
    }
    if (worker && workerItems.length) {
      try {
        worker.postMessage({ type: 'prefetch', workId, items: workerItems });
      } catch {
        /* ignore */
      }
    }
  }

  async function prefetchNeighbors() {
    if (destroyed || isOfflineNow()) return;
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
        if (worker && !destroyed) {
          try {
            worker.postMessage({ type: 'prefetch', workId: id, items: [{ idx, url }] });
          } catch {
            /* ignore */
          }
        }
      } catch {
        /* best effort */
      }
    }
  }

  // --- rendering --------------------------------------------------------------

  function redrawWithRing() {
    if (destroyed || mode === 'webtoon') return;
    clampPan();
    const layout = buildLayout();
    if (fallbackMain || !worker) {
      if (fallbackMain && lastMainBitmaps.length) drawMainFallback(lastMainBitmaps, layout);
      return;
    }
    const visible = nav.visiblePages({ mode: activeMode(), page, pageCount, rtl });
    requestSeq += 1;
    try {
      worker.postMessage({
        type: 'show',
        workId,
        requestId: requestSeq,
        pages: visible.map((item) => ({ key: `${workId}:${item.idx}`, idx: item.idx, slot: item.slot })),
        layout,
      });
    } catch {
      /* worker gone; main fallback will retry on next render */
    }
  }

  function scheduleRedraw() {
    if (destroyed || redrawRaf) return;
    redrawRaf = requestAnimationFrame(() => {
      redrawRaf = 0;
      if (destroyed) return;
      if (mode === 'webtoon') return;
      redrawWithRing();
    });
  }

  async function renderAt(target, { track = true } = {}) {
    if (destroyed) return false;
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
      for (const item of results) closeBitmap(item.bitmap);
      return false;
    }

    const loaded = results.filter((item) => item.bitmap);
    const failed = results.filter((item) => item.error);
    if (!loaded.length) {
      const first = visible[0]?.idx ?? targetPage;
      const offlineMissing = failed.some((item) => item.error && item.error.offlineMissing);
      const message = offlineMissing
        ? `Page ${first + 1} isn't cached offline.`
        : `Page ${first + 1} could not be loaded.`;
      shell.showNotice(message, {
        actionLabel: 'Retry',
        onAction: () => {
          renderAt(page, { track });
        },
      });
      return false;
    }

    if (failed.length) {
      const bad = failed[0];
      const offlineMissing = Boolean(bad.error && bad.error.offlineMissing);
      shell.showNotice(
        offlineMissing ? `Page ${bad.idx + 1} isn't cached offline.` : `Page ${bad.idx + 1} could not be loaded.`,
        {
          actionLabel: 'Retry',
          onAction: () => {
            renderAt(page, { track });
          },
        },
      );
    }

    const layout = buildLayout();
    if (fallbackMain || !worker) {
      for (const item of lastMainBitmaps) closeBitmap(item.bitmap);
      lastMainBitmaps = loaded;
      drawMainFallback(loaded, layout);
    } else {
      requestSeq += 1;
      try {
        worker.postMessage(
          {
            type: 'show',
            workId,
            requestId: requestSeq,
            pages: loaded.map((item) => ({ key: item.key, idx: item.idx, slot: item.slot, bitmap: item.bitmap })),
            layout,
          },
          loaded.map((item) => item.bitmap),
        );
      } catch {
        // Transfer failed (worker terminated); fall back to the main canvas.
        switchToMainFallback();
        return renderAt(targetPage, { track });
      }
    }

    page = targetPage;
    lastRenderedPage = targetPage;
    syncEdge();
    updateHud();
    if (track) queueProgress();
    prefetchAround(targetPage);
    return true;
  }

  // --- zoom / pan (delegated to manga_zoom.js) -------------------------------------
  function clampPan() {
    if (zoomCtl) zoomCtl.clampPan();
  }

  function zoomIn() {
    if (zoomCtl) zoomCtl.zoomIn();
  }

  function zoomOut() {
    if (zoomCtl) zoomCtl.zoomOut();
  }

  // --- webtoon mode -----------------------------------------------------------

  function onWebtoonChange(idx, progress) {
    if (destroyed || mode !== 'webtoon') return;
    page = idx;
    updateHud();
    queueProgress();
    prefetchAround(idx);
    void progress;
  }

  function ensureWebtoon() {
    if (webtoon || destroyed) return;
    webtoon = createWebtoonView({
      workId,
      pages,
      pageUrl: pageUrlFor,
      gap: PAGE_GAP,
      isOffline: isOfflineNow,
      getCachedPage: (idx) => ledger.getPage(workId, idx),
      onPageChange: onWebtoonChange,
      onNeedCache: prefetchBlob,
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
    if (nextMode === 'webtoon') {
      const keep = page;
      mode = 'webtoon';
      ensureWebtoon();
      setHidden(canvasWrap, true);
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
    setHidden(canvasWrap, false);
    if (shell.setControls) shell.setControls({ zoom: true });
    syncScrubber();
    syncEdge();
    updateHud();
    await renderAt(page, { track: true });
  }

  function openModeMenu(anchor) {
    const check = (active) => (active ? '✓ ' : '');
    openMenu(
      anchor,
      [
        { label: `${check(mode === 'single')}Single page`, icon: 'book', onSelect: () => setMode('single') },
        { label: `${check(mode === 'dual')}Dual-page spread`, icon: 'grid', onSelect: () => setMode('dual') },
        { label: `${check(mode === 'webtoon')}Continuous webtoon`, icon: 'list', onSelect: () => setMode('webtoon') },
        {
          label: `${check(rtl)}Right-to-left reading`,
          icon: 'refresh',
          onSelect: () => {
            rtl = !rtl;
            syncEdge();
            if (mode === 'webtoon') {
              updateHud();
            } else {
              updateHud();
              renderAt(page, { track: false });
            }
            shell.announce(rtl ? 'Right-to-left reading' : 'Left-to-right reading');
          },
        },
      ],
      { align: 'end', label: 'Reader mode' },
    );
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
    if (destroyed || mode === 'webtoon') return;
    if (resizeRaf) return;
    resizeRaf = requestAnimationFrame(() => {
      resizeRaf = 0;
      if (destroyed || mode === 'webtoon') return;
      clampPan();
      if (fallbackMain) renderAt(page, { track: false });
      else redrawWithRing();
    });
  }

  function buildDom() {
    canvas = el('canvas', {
      id: 'manga-canvas',
      class: 'manga-canvas',
      role: 'img',
      'aria-label': `Page image for ${work.title || 'this work'}`,
    });
    canvasWrap = el('div', { class: 'manga-stage', id: 'manga-stage' }, canvas);
    body.appendChild(canvasWrap);
    zoomCtl = createMangaZoom({
      getViewport: () => {
        let rect = null;
        try {
          rect = canvasWrap ? canvasWrap.getBoundingClientRect() : null;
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
        if (canvasWrap) canvasWrap.classList.toggle('is-zoomed', Boolean(zoomed));
        syncEdge();
      },
    });
    zoomCtl.bind(canvasWrap);
  }

  async function start() {
    buildDom();
    initWorker();
    if (shell.setControls) {
      shell.setControls({ toc: true, typography: false, mode: true, bookmark: true, annotations: false, zoom: true, translate: false });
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
    if (typeof ResizeObserver === 'function' && canvasWrap) {
      resizeObserver = new ResizeObserver(onResize);
      resizeObserver.observe(canvasWrap);
    }
    window.addEventListener('resize', onResize);
    prefetchNeighbors();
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
    window.removeEventListener('resize', onResize);
    if (zoomCtl) {
      try {
        zoomCtl.destroy();
      } catch {
        /* ignore */
      }
      zoomCtl = null;
    }
    destroyWebtoon();
    for (const item of lastMainBitmaps) closeBitmap(item.bitmap);
    lastMainBitmaps = [];
    try {
      if (worker) worker.terminate();
    } catch {
      /* ignore */
    }
    worker = null;
  }

  return {
    start,
    destroy,
    next,
    prev,
    goToPage,
    zoomIn,
    zoomOut,
    openToc,
    openModeMenu,
    addBookmark,
    isRtl: () => rtl,
    currentPage: () => page,
    getMode: () => mode,
    pageCount,
  };
}

export default createMangaReader;
