// Vundabar Reflowable Novel / Book / AO3 Reader engine.
// Native CSS multi-column pagination (1- or 2-column spread) + continuous
// scroll with exact DOM Range character-level anchor preservation, offline
// chapter cache, `/` search, bookmarks, annotations and edge-pull navigation.

import { el } from '../core/components.js';
import * as apiRead from '../spaces/read/api_read.js';
import { renderChapterHtml, chapterHasTranslation } from './novel_canvas.js';
import {
  loadNovelPrefs,
  saveNovelPrefs,
  normalizeNovelPrefs,
  computeNovelGeometry,
  applyNovelVariables,
  measureNovelPages,
  sampleVisibleAnchor,
  locateAnchorPosition,
} from './novel_measure.js';
import {
  applyPageTransform,
  clearPageTransform,
  measureScroll,
  scrollToProgress,
  scrollToBottom,
  clampPage,
} from './novel_pager.js';
import {
  openTocDialog,
  openTypographyDialog,
  openJumpToPageDialog,
  openNovelModeMenu,
  syncNovelHud,
  syncNovelScrubber,
  chapterLabel,
} from './novel_chrome.js';
import { createAnnotationLayer } from './novel_annotations.js';
import {
  buildNovelEdgeConfig,
  createNovelSource,
  normalizeChapters,
  resolveNovelStart,
  saveNovelBookmark,
} from './novel_flow.js';
import { createNovelSearch } from './novel_search.js';

function finite(value, fallback = 0) {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

function clampInt(value, min, max) {
  const n = Math.round(finite(value, min));
  return Math.max(min, Math.min(max, n));
}

function clamp01(value) {
  return Math.max(0, Math.min(1, finite(value, 0)));
}

export function createNovelReader({ shell }) {
  const { ctx, work, manifest, neighbors, body, root } = shell;
  const workId = work.id;
  const chapterList = normalizeChapters(manifest, work);
  const chapterCount = chapterList.length;
  const prevWork = neighbors?.prev_work || null;
  const nextWork = neighbors?.next_work || null;
  const hasPrevWork = Boolean(prevWork);
  const hasNextWork = Boolean(nextWork);
  const targetLang = shell.targetLang || 'en';
  const reducedMotion = Boolean(shell.reducedMotion);

  let destroyed = false;
  let prefs = loadNovelPrefs();
  let mode = prefs.mode === 'scroll' ? 'scroll' : 'paged';
  let chapterIdx = 0;
  let chapter = null;
  let page = 0;
  let pageCount = 1;
  let showTranslated = false;
  let annotations = [];
  let chapterToken = 0;
  let bookmarkBusy = false;
  let geometry = { contentWidth: 640, contentHeight: 480, colWidth: 640, columnGap: 48, columns: 1, colStride: 688, pageStride: 688 };
  let lastAnchor = null;
  let restoring = false;
  let lastWheelAt = 0;
  let lastBodySize = { width: 0, height: 0 };
  let dom = null;
  let layer = null;
  let search = null;
  let scrollRaf = 0;
  let resizeRaf = 0;
  let imageRaf = 0;
  let resizeObserver = null;
  const source = createNovelSource({ workId, targetLang, isOfflineNow });
  const { startChapter, startSpec } = resolveNovelStart({ query: ctx?.query, work, chapterCount });

  // --- helpers ----------------------------------------------------------------
  function isOfflineNow() {
    try {
      return Boolean(shell.isOfflineNow && shell.isOfflineNow());
    } catch {
      return false;
    }
  }

  function getGeometry() {
    const width = Math.max(240, body?.clientWidth || root?.clientWidth || 800);
    const height = Math.max(240, body?.clientHeight || root?.clientHeight || 600);
    return computeNovelGeometry({ viewportWidth: width, viewportHeight: height, prefs });
  }

  function applyLayout() {
    mode = prefs.mode === 'scroll' ? 'scroll' : 'paged';
    geometry = getGeometry();
    applyNovelVariables(dom.view, geometry, prefs);
    if (mode === 'scroll') {
      pageCount = 1;
    } else {
      pageCount = Math.max(
        1,
        measureNovelPages({
          content: dom.content,
          contentWidth: geometry.contentWidth,
          colWidth: geometry.colWidth,
          columnGap: geometry.columnGap,
          columns: geometry.columns,
        }),
      );
    }
  }

  function applyTransform({ instant = false } = {}) {
    if (mode !== 'paged') {
      clearPageTransform(dom.content);
      return 0;
    }
    return applyPageTransform({
      content: dom.content,
      page,
      pageCount,
      contentWidth: geometry.contentWidth,
      columnGap: geometry.columnGap,
      pageStride: geometry.pageStride,
      rtl: false,
      instant,
    });
  }

  function sampleCurrentAnchor() {
    if (!dom) return { blockIdx: 0, charOffset: 0 };
    return sampleVisibleAnchor({ mode, viewport: dom.viewport, scroller: dom.scroller, content: dom.content });
  }

  function currentAnchorInfo() {
    return lastAnchor || sampleCurrentAnchor();
  }

  function restoreAnchorPosition(anchor, { instant = true } = {}) {
    if (!dom || !anchor) return;
    const located = locateAnchorPosition({
      mode,
      content: dom.content,
      scroller: dom.scroller,
      blockIdx: anchor.blockIdx,
      charOffset: anchor.charOffset,
      pageStride: geometry.pageStride,
      pageCount,
    });
    if (mode === 'scroll') {
      clearPageTransform(dom.content);
      try {
        dom.scroller.scrollTop = located.scrollTop ?? 0;
      } catch {
        /* ignore */
      }
      page = 0;
    } else {
      page = clampPage(located.page ?? 0, pageCount);
      applyTransform({ instant });
    }
  }

  function chapterProgress() {
    if (mode === 'scroll') return clamp01(measureScroll({ scroller: dom.scroller }).progress);
    return pageCount > 0 ? clamp01((page + 1) / pageCount) : 1;
  }

  function overallPct() {
    return clamp01((chapterIdx + chapterProgress()) / Math.max(1, chapterCount));
  }

  function currentPayload() {
    const anchor = currentAnchorInfo();
    return {
      chapter_idx: chapterIdx,
      block_idx: anchor.blockIdx,
      char_offset: anchor.charOffset,
      pct: overallPct(),
      page_idx: mode === 'scroll' ? 0 : page,
    };
  }

  function queueProgress() {
    if (shell.queueProgress) shell.queueProgress(currentPayload());
  }

  // --- HUD --------------------------------------------------------------------

  function updateHud() {
    if (destroyed || !dom) return;
    syncNovelHud({ shell, mode, scroller: dom.scroller, chapterIdx, chapterCount, page, pageCount, pct: overallPct(), hasPrevWork, hasNextWork });
  }

  function syncScrubber() {
    syncNovelScrubber({
      shell,
      mode,
      scroller: dom && dom.scroller,
      page,
      pageCount,
      onScrollRatio: (ratio) => scrollToProgress(dom.scroller, ratio),
      onPage: (target) => goToPage(target),
    });
  }

  function syncEdge() {
    if (destroyed || !dom) return;
    shell.setEdge(
      buildNovelEdgeConfig({
        mode,
        chapterIdx,
        chapterCount,
        chapterList,
        prevWork,
        nextWork,
        getPage: () => page,
        getPageCount: () => pageCount,
        getScroller: () => dom && dom.scroller,
        onBackward: goBackwardChapter,
        onForward: goForwardChapter,
      }),
    );
  }

  function updateTranslateState() {
    const visible = Boolean(chapter && chapterHasTranslation(chapter));
    if (!visible) showTranslated = false;
    if (shell.setTranslateState) {
      shell.setTranslateState({ visible, translated: visible && showTranslated });
    }
  }

  // --- chapter cache helpers (network + ledger live in novel_flow.js) ------------
  async function loadAnnotations() {
    annotations = await source.loadAnnotations();
    if (!destroyed && layer && chapter) layer.refresh(annotations, chapterIdx);
  }

  // --- rendering ----------------------------------------------------------------

  function attachImageListeners() {
    if (!dom) return;
    for (const image of Array.from(dom.content.querySelectorAll('img'))) {
      if (!image.complete) {
        image.addEventListener('load', onImageLoad, { once: true });
        image.addEventListener('error', onImageLoad, { once: true });
      }
    }
  }

  function onImageLoad() {
    if (destroyed || mode !== 'paged' || !chapter) return;
    if (imageRaf) return;
    imageRaf = requestAnimationFrame(() => {
      imageRaf = 0;
      if (destroyed || mode !== 'paged' || !chapter || !dom) return;
      const anchor = lastAnchor || sampleCurrentAnchor();
      restoring = true;
      applyLayout();
      restoreAnchorPosition(anchor, { instant: true });
      restoring = false;
      syncScrubber();
      updateHud();
    });
  }

  function renderCurrent({ page: targetPage = null, blockIdx = null, charOffset = 0, pos = null } = {}) {
    restoring = true;
    renderChapterHtml(dom.content, chapter, { workId, showTranslated });
    applyLayout();
    attachImageListeners();
    if (layer) layer.refresh(annotations, chapterIdx);

    if (mode === 'scroll') {
      clearPageTransform(dom.content);
      if (pos === 'end') scrollToBottom(dom.scroller);
      else if (blockIdx !== null && blockIdx !== undefined) restoreAnchorPosition({ blockIdx, charOffset });
      else scrollToProgress(dom.scroller, 0);
      page = 0;
    } else if (pos === 'end') {
      page = clampPage(pageCount - 1, pageCount);
      applyTransform({ instant: true });
    } else if (blockIdx !== null && blockIdx !== undefined && (blockIdx > 0 || charOffset > 0)) {
      restoreAnchorPosition({ blockIdx, charOffset }, { instant: true });
    } else if (targetPage !== null && targetPage !== undefined) {
      page = clampPage(targetPage, pageCount);
      applyTransform({ instant: true });
    } else {
      page = 0;
      applyTransform({ instant: true });
    }

    lastAnchor = blockIdx !== null && blockIdx !== undefined ? { blockIdx, charOffset } : sampleCurrentAnchor();
    restoring = false;
    if (search) search.refresh();
    updateTranslateState();
    syncScrubber();
    syncEdge();
    updateHud();
    queueProgress();
  }

  async function loadChapter(targetIdx, { page: targetPage = null, blockIdx = null, charOffset = 0, pos = null, announceChapter = true } = {}) {
    if (destroyed || !dom) return false;
    const nextIdx = clampInt(targetIdx, 0, chapterCount - 1);
    const myToken = ++chapterToken;
    shell.hideNotice();
    let result;
    try {
      result = await source.fetchChapter(nextIdx);
    } catch (err) {
      if (myToken !== chapterToken || destroyed) return false;
      const offlineErr = isOfflineNow() || Boolean(err && err.offline) || (typeof navigator !== 'undefined' && navigator.onLine === false);
      const message = offlineErr
        ? `Chapter ${nextIdx + 1} isn't cached offline.`
        : `Chapter ${nextIdx + 1} could not be loaded.`;
      shell.showNotice(message, {
        actionLabel: 'Retry',
        onAction: () => {
          loadChapter(nextIdx, { page: targetPage, blockIdx, charOffset, pos, announceChapter });
        },
      });
      if (shell.setOfflineCopy) shell.setOfflineCopy(offlineErr);
      return false;
    }
    if (myToken !== chapterToken || destroyed) return false;
    chapterIdx = nextIdx;
    chapter = result.chapter || {};
    if (!chapterHasTranslation(chapter)) showTranslated = false;
    if (shell.setOfflineCopy) shell.setOfflineCopy(Boolean(result.fromCache) && (isOfflineNow() || (typeof navigator !== 'undefined' && navigator.onLine === false)));
    renderCurrent({ page: targetPage, blockIdx, charOffset, pos });
    source.prefetchChapters(chapterIdx, chapterCount);
    if (announceChapter) {
      shell.announce(`Chapter ${chapterIdx + 1} of ${chapterCount}. ${chapterLabel(chapterList, chapterIdx)}`);
    }
    return true;
  }

  async function toggleTranslation() {
    if (destroyed || !chapter || !chapterHasTranslation(chapter)) return;
    const anchor = lastAnchor || sampleCurrentAnchor();
    const keepPage = page;
    showTranslated = !showTranslated;
    renderCurrent({ page: keepPage, blockIdx: anchor.blockIdx, charOffset: anchor.charOffset });
    updateTranslateState();
    shell.announce(showTranslated ? 'Showing translated text' : 'Showing original text');
  }

  // --- navigation ---------------------------------------------------------------

  async function goToPage(target, { instant = false } = {}) {
    if (destroyed || !dom || !chapter) return;
    if (mode === 'scroll') {
      scrollToProgress(dom.scroller, clamp01(finite(target, 0) / Math.max(1, pageCount - 1)));
      lastAnchor = sampleCurrentAnchor();
      return;
    }
    const next = clampPage(target, pageCount);
    if (next === page) return;
    page = next;
    applyTransform({ instant });
    lastAnchor = sampleCurrentAnchor();
    updateHud();
    queueProgress();
  }

  function scrollLines(direction) {
    if (destroyed || !dom || !chapter) return;
    if (mode !== 'scroll') {
      if (direction > 0) void next();
      else void prev();
      return;
    }
    try {
      dom.scroller.scrollBy({ top: 64 * direction, behavior: 'auto' });
    } catch {
      dom.scroller.scrollTop = Math.max(0, (dom.scroller.scrollTop || 0) + 64 * direction);
    }
  }

  function goBoundary(where) {
    if (destroyed || !dom || !chapter) return;
    if (mode === 'scroll') {
      if (where === 'start') scrollToProgress(dom.scroller, 0);
      else scrollToBottom(dom.scroller);
      lastAnchor = sampleCurrentAnchor();
      updateHud();
      queueProgress();
      return;
    }
    void goToPage(where === 'start' ? 0 : pageCount - 1, { instant: true });
  }

  function scrollStep(direction) {
    if (!dom) return;
    const info = measureScroll({ scroller: dom.scroller });
    const delta = Math.max(120, info.viewportHeight * 0.82) * direction;
    try {
      dom.scroller.scrollBy({ top: delta, behavior: reducedMotion ? 'auto' : 'smooth' });
    } catch {
      dom.scroller.scrollTop = Math.max(0, Math.min(info.maxScroll, info.scrollTop + delta));
    }
  }

  function flushAndNavigate(work, params) {
    if (shell.flushProgress) shell.flushProgress();
    ctx.navigate(apiRead.openRoute(work.id, params));
  }

  async function goForwardChapter() {
    if (destroyed) return;
    if (chapterIdx < chapterCount - 1) {
      await loadChapter(chapterIdx + 1, { page: 0 });
      return;
    }
    if (hasNextWork) flushAndNavigate(nextWork, { pos: 'start' });
  }

  async function goBackwardChapter() {
    if (destroyed) return;
    if (chapterIdx > 0) {
      await loadChapter(chapterIdx - 1, { pos: 'end' });
      return;
    }
    if (hasPrevWork) flushAndNavigate(prevWork, { pos: 'end' });
  }

  async function next() {
    if (destroyed || !chapter) return;
    if (mode === 'scroll') {
      const info = measureScroll({ scroller: dom.scroller });
      if (!info.atBottom) {
        scrollStep(1);
        return;
      }
      await goForwardChapter();
      return;
    }
    if (page < pageCount - 1) {
      await goToPage(page + 1);
      return;
    }
    await goForwardChapter();
  }

  async function prev() {
    if (destroyed || !chapter) return;
    if (mode === 'scroll') {
      const info = measureScroll({ scroller: dom.scroller });
      if (!info.atTop) {
        scrollStep(-1);
        return;
      }
      await goBackwardChapter();
      return;
    }
    if (page > 0) {
      await goToPage(page - 1);
      return;
    }
    await goBackwardChapter();
  }

  // --- typography / mode ----------------------------------------------------------

  function applyPrefs(nextPrefs) {
    if (destroyed || !dom || !chapter) return;
    // Pin the exact character anchor across width/font/line-height/spread
    // adjustments so repeated slider drags or resizes never drift forward/back.
    const anchor = lastAnchor || sampleCurrentAnchor();
    lastAnchor = anchor;
    prefs = saveNovelPrefs(normalizeNovelPrefs({ ...prefs, ...(nextPrefs || {}) }));
    mode = prefs.mode === 'scroll' ? 'scroll' : 'paged';
    restoring = true;
    applyLayout();
    restoreAnchorPosition(anchor, { instant: true });
    restoring = false;
    syncScrubber();
    syncEdge();
    updateHud();
    queueProgress();
  }

  async function setMode(nextMode) {
    if (destroyed || (nextMode !== 'scroll' && nextMode !== 'paged') || nextMode === mode) return;
    applyPrefs({ mode: nextMode });
    shell.announce(nextMode === 'scroll' ? 'Continuous scroll mode' : 'Paged mode');
  }

  function toggleMode() {
    void setMode(mode === 'paged' ? 'scroll' : 'paged');
  }

  function openModeMenu(anchor) {
    openNovelModeMenu(anchor, { mode, onMode: setMode, onTypography: openTypography });
  }

  function openTypography() {
    openTypographyDialog({
      prefs,
      onChange: (nextPrefs) => applyPrefs(nextPrefs),
    });
  }

  function openJumpPage() {
    if (destroyed || mode !== 'paged' || pageCount <= 1) return;
    openJumpToPageDialog({
      currentPage: page + 1,
      pageCount,
      onJump: (targetIdx) => {
        void goToPage(targetIdx, { instant: true });
      },
    });
  }

  // --- TOC / bookmarks / annotations -----------------------------------------------

  function jumpToAnchor({ chapterIdx: targetChapter, blockIdx = 0, charOffset = 0 }) {
    if (destroyed || !dom || !chapter) return;
    const ch = clampInt(targetChapter, 0, chapterCount - 1);
    if (ch === chapterIdx) {
      const anchor = { blockIdx, charOffset };
      lastAnchor = anchor;
      restoring = true;
      restoreAnchorPosition(anchor, { instant: true });
      restoring = false;
      updateHud();
      queueProgress();
      return;
    }
    void loadChapter(ch, { blockIdx, charOffset });
  }

  function openToc() {
    openTocDialog({
      chapters: chapterList,
      currentChapter: chapterIdx,
      getBookmarks: () => source.fetchBookmarks(),
      onSelectChapter: (idx) => {
        if (idx === chapterIdx) return;
        void loadChapter(idx, { page: 0 });
      },
      onSelectBookmark: (bookmark) => {
        jumpToAnchor({
          chapterIdx: Number(bookmark.chapter_idx) || 0,
          blockIdx: Number(bookmark.block_idx) || 0,
          charOffset: Number(bookmark.char_offset) || 0,
        });
      },
    });
  }

  function openAnnotations() {
    if (layer) layer.openList();
  }

  async function addBookmark() {
    if (bookmarkBusy || destroyed || !chapter || !dom) return;
    bookmarkBusy = true;
    try {
      await saveNovelBookmark({
        workId,
        content: dom.content,
        chapterIdx,
        page,
        anchor: currentAnchorInfo(),
        pct: overallPct(),
        announce: shell.announce,
      });
    } finally {
      bookmarkBusy = false;
    }
  }

  // --- scroll / resize --------------------------------------------------------------

  function onScroll() {
    if (destroyed || mode !== 'scroll' || !dom || restoring) return;
    if (scrollRaf) return;
    scrollRaf = requestAnimationFrame(() => {
      scrollRaf = 0;
      if (destroyed || mode !== 'scroll' || !dom || restoring) return;
      lastAnchor = sampleCurrentAnchor();
      updateHud();
      queueProgress();
    });
  }

  function onWheel(event) {
    if (destroyed || mode !== 'paged' || !dom || !chapter) return;
    if (event.defaultPrevented || event.ctrlKey || event.metaKey) return;
    const delta = Math.abs(event.deltaY) >= Math.abs(event.deltaX) ? event.deltaY : event.deltaX;
    if (Math.abs(delta) < 8) return;
    if ((delta < 0 && page <= 0) || (delta > 0 && page >= pageCount - 1)) return;
    event.preventDefault();
    const now = Date.now();
    if (now - lastWheelAt < 140) return;
    lastWheelAt = now;
    if (delta > 0) void next();
    else void prev();
  }

  function onResize() {
    if (destroyed || !dom || !chapter) return;
    const w = Math.round(body?.clientWidth || root?.clientWidth || 0);
    const h = Math.round(body?.clientHeight || root?.clientHeight || 0);
    if (w === lastBodySize.width && h === lastBodySize.height) return;
    lastBodySize = { width: w, height: h };
    if (resizeRaf) return;
    resizeRaf = requestAnimationFrame(() => {
      resizeRaf = 0;
      if (destroyed || !dom || !chapter) return;
      // Use the pinned pre-reflow anchor — the DOM has already resized!
      const anchor = lastAnchor || sampleCurrentAnchor();
      lastAnchor = anchor;
      restoring = true;
      applyLayout();
      restoreAnchorPosition(anchor, { instant: true });
      restoring = false;
      syncScrubber();
      syncEdge();
      updateHud();
    });
  }

  // --- lifecycle ----------------------------------------------------------------------

  function buildDom() {
    dom = {
      view: el('div', { class: 'novel-view', id: 'novel-view' }),
      scroller: el('div', { class: 'novel-scroller', id: 'novel-scroller' }),
      viewport: el('div', { class: 'novel-viewport', id: 'novel-viewport' }),
      content: el('div', { class: 'novel-content', id: 'novel-content' }),
    };
    dom.viewport.appendChild(dom.content);
    dom.scroller.appendChild(dom.viewport);
    dom.view.appendChild(dom.scroller);
    body.appendChild(dom.view);
  }

  async function start() {
    buildDom();
    if (shell.setControls) {
      shell.setControls({ search: true, toc: true, typography: true, mode: true, bookmark: true, annotations: true, zoom: false, translate: false });
    }
    search = createNovelSearch({
      host: root,
      getContent: () => dom && dom.content,
      onJumpHit: ({ blockIdx, charOffset }) => jumpToAnchor({ chapterIdx, blockIdx, charOffset }),
      announce: (msg) => shell.announce(msg),
    });
    layer = createAnnotationLayer({
      content: dom.content,
      stage: root,
      workId,
      getChapterIdx: () => chapterIdx,
      getAnnotations: () => annotations,
      onAnnotationsChange: (next) => {
        annotations = Array.isArray(next) ? next : [];
      },
      onJump: (target) => jumpToAnchor(target),
      announce: (message) => shell.announce(message),
    });
    if (shell.onTranslateToggle) {
      shell.onTranslateToggle(() => {
        void toggleTranslation();
      });
    }
    dom.scroller.addEventListener('scroll', onScroll, { passive: true });
    dom.scroller.addEventListener('wheel', onWheel, { passive: false });
    dom.content.addEventListener('load', onImageLoad, true);
    dom.content.addEventListener('error', onImageLoad, true);
    lastBodySize = { width: Math.round(body?.clientWidth || 0), height: Math.round(body?.clientHeight || 0) };
    window.addEventListener('resize', onResize);
    if (typeof ResizeObserver === 'function' && body) {
      resizeObserver = new ResizeObserver(onResize);
      resizeObserver.observe(body);
    }
    mode = prefs.mode === 'scroll' ? 'scroll' : 'paged';
    applyLayout();
    syncScrubber();
    syncEdge();
    updateHud();
    void loadAnnotations();
    await loadChapter(startChapter, {
      page: startSpec.page,
      blockIdx: startSpec.blockIdx,
      charOffset: startSpec.charOffset,
      pos: startSpec.pos,
      announceChapter: false,
    });
    if (!destroyed && chapter) {
      if (startSpec.pageLast && mode === 'paged') {
        page = pageCount - 1;
        applyTransform({ instant: true });
        lastAnchor = sampleCurrentAnchor();
        updateHud();
        queueProgress();
      }
      shell.announce(`Chapter ${chapterIdx + 1} of ${chapterCount}. ${chapterLabel(chapterList, chapterIdx)}`);
    }
  }

  function destroy() {
    if (destroyed) return;
    destroyed = true;
    chapterToken += 1;
    source.destroy();
    if (scrollRaf) cancelAnimationFrame(scrollRaf);
    if (resizeRaf) cancelAnimationFrame(resizeRaf);
    if (imageRaf) cancelAnimationFrame(imageRaf);
    if (resizeObserver) {
      try {
        resizeObserver.disconnect();
      } catch {
        /* ignore */
      }
      resizeObserver = null;
    }
    window.removeEventListener('resize', onResize);
    if (dom) {
      dom.scroller.removeEventListener('scroll', onScroll);
      dom.scroller.removeEventListener('wheel', onWheel);
      dom.content.removeEventListener('load', onImageLoad, true);
      dom.content.removeEventListener('error', onImageLoad, true);
      if (dom.view.parentNode) dom.view.parentNode.removeChild(dom.view);
    }
    if (search) {
      search.destroy();
      search = null;
    }
    if (layer) {
      try {
        layer.destroy();
      } catch {
        /* ignore */
      }
      layer = null;
    }
    dom = null;
  }

  return {
    start,
    destroy,
    next,
    prev,
    nextChapter: goForwardChapter,
    prevChapter: goBackwardChapter,
    scrollLines,
    goBoundary,
    goToPage,
    openToc,
    openModeMenu,
    openTypography,
    openAnnotations,
    openJumpPage,
    openSearch: () => search && search.open(),
    closeSearch: () => search && search.close(),
    isSearchOpen: () => Boolean(search && search.isOpen()),
    addBookmark,
    toggleTranslation,
    toggleMode,
    setMode,
    isRtl: () => false,
    currentPage: () => page,
    getMode: () => mode,
    chapterCount,
  };
}

export default createNovelReader;
