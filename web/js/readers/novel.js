// Vundabar Reflowable Novel / Book / AO3 Reader engine.
//
// Native CSS multi-column pagination: the chapter HTML is laid out once per
// resize / typography change into a column track (one column per page) and page
// turns translate the track with `vundabar-wasm` geometry; continuous scroll
// mode lays the same HTML out as a single column. Content-anchored progress
// (`chapter_idx`, `block_idx`, `char_offset`, `pct`, `page_idx`) restores the
// reading position across resizes and font-size changes.
//
// Also owns: chapter loading/caching (`ledger`), next/prev chapter prefetch,
// Original/Translated toggle (no refetch), bookmarks, highlights/notes
// (via `novel_annotations.js`), TOC & typography dialogs, and edge-pull
// chapter/work transitions.

import { el, openMenu, showSnackbar } from '../../core/components.js';
import { ledger } from '../../core/offline_ledger.js';
import * as apiRead from '../spaces/read/api_read.js';
import { renderChapterHtml, chapterHasTranslation } from './novel_canvas.js';
import {
  loadNovelPrefs,
  saveNovelPrefs,
  normalizeNovelPrefs,
  computeNovelGeometry,
  applyNovelVariables,
  measureNovelPages,
  pageForBlock,
  firstBlockOnPage,
  firstBlockAtScroll,
  scrollToBlock,
  blockExcerpt,
} from './novel_measure.js';
import {
  applyPageTransform,
  clearPageTransform,
  measureScroll,
  scrollToProgress,
  scrollToBottom,
  clampPage,
  scrubberState,
  scrubberTarget,
} from './novel_pager.js';
import { openTocDialog, openTypographyDialog, chapterLabel } from './novel_chrome.js';
import { createAnnotationLayer } from './novel_annotations.js';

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

function normalizeChapters(manifest, work) {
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

/**
 * Create the reflowable reader engine.
 * @param {{ shell: object }} options
 */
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
  let geometry = { contentWidth: 640, contentHeight: 480, columnGap: 48 };
  let dom = null;
  let layer = null;
  let scrollRaf = 0;
  let resizeRaf = 0;
  let imageRaf = 0;
  let resizeObserver = null;
  const prefetched = new Set();
  const prefetching = new Set();

  // --- initial position from the route + saved progress ----------------------
  const getQuery = (name) => (ctx?.query?.get ? ctx.query.get(name) : null);
  const qChapter = getQuery('chapter');
  const qPage = getQuery('page');
  const qPos = getQuery('pos');
  const hasExplicitChapter = qChapter !== null && qChapter !== '';
  const progress = work?.progress || null;

  let startChapter = 0;
  let startSpec = { page: null, pos: null, blockIdx: null, pageLast: false };
  if (hasExplicitChapter) startChapter = clampInt(qChapter, 0, chapterCount - 1);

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
    if (blockIdx > 0) startSpec.blockIdx = blockIdx;
    else startSpec.page = Math.max(0, Math.round(finite(progress.page_idx, 0)));
  } else {
    startSpec.page = 0;
  }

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
      pageCount = Math.max(1, measureNovelPages({ content: dom.content, contentWidth: geometry.contentWidth, columnGap: geometry.columnGap }));
    }
  }

  function applyTransform() {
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
      rtl: false,
    });
  }

  function currentAnchorInfo() {
    if (mode === 'scroll') {
      return { blockIdx: firstBlockAtScroll({ content: dom.content, scroller: dom.scroller }), charOffset: 0 };
    }
    return {
      blockIdx: firstBlockOnPage({ content: dom.content, page, contentWidth: geometry.contentWidth, columnGap: geometry.columnGap, pageCount }),
      charOffset: 0,
    };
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
    shell.setPct(Math.round(overallPct() * 100));
    const chapterPos = `Ch. ${chapterIdx + 1} / ${chapterCount}`;
    if (mode === 'scroll') {
      const info = measureScroll({ scroller: dom.scroller });
      shell.setIndicator(`${chapterPos} · ${Math.round(info.progress * 100)}%`);
      shell.setScrubberValue(Math.round(info.progress * 1000));
      shell.setPrevEnabled(!info.atTop || chapterIdx > 0 || hasPrevWork);
      shell.setNextEnabled(!info.atBottom || chapterIdx < chapterCount - 1 || hasNextWork);
    } else {
      shell.setIndicator(`${chapterPos} · Page ${page + 1} / ${pageCount}`);
      shell.setScrubberValue(page);
      shell.setPrevEnabled(page > 0 || chapterIdx > 0 || hasPrevWork);
      shell.setNextEnabled(page < pageCount - 1 || chapterIdx < chapterCount - 1 || hasNextWork);
    }
  }

  function syncScrubber() {
    if (mode === 'scroll') {
      const state = scrubberState({ mode: 'scroll', scrollProgress: measureScroll({ scroller: dom.scroller }).progress });
      shell.setScrubber({
        max: state.max,
        value: state.value,
        step: 1,
        label: 'Scroll position',
        onInput: (value) => {
          scrollToProgress(dom.scroller, scrubberTarget({ mode: 'scroll', value }));
        },
      });
      return;
    }
    const state = scrubberState({ mode: 'paged', page, pageCount });
    shell.setScrubber({
      max: state.max,
      value: state.value,
      step: 1,
      label: 'Page',
      onInput: (value) => {
        goToPage(scrubberTarget({ mode: 'paged', value, pageCount }));
      },
    });
  }

  function syncEdge() {
    if (destroyed || !dom) return;
    const labelFor = (dir) => {
      if (dir === 'backward') {
        if (chapterIdx > 0) return `Previous chapter: ${chapterLabel(chapterList, chapterIdx - 1)}`;
        return prevWork ? `Previous: ${prevWork.title || 'book'}` : 'Previous';
      }
      if (chapterIdx < chapterCount - 1) return `Next chapter: ${chapterLabel(chapterList, chapterIdx + 1)}`;
      return nextWork ? `Next: ${nextWork.title || 'book'}` : 'Next';
    };
    const canGo = (dir) => (dir === 'backward' ? chapterIdx > 0 || hasPrevWork : chapterIdx < chapterCount - 1 || hasNextWork);
    shell.setEdge({
      axis: mode === 'scroll' ? 'y' : 'x',
      rtl: false,
      isBoundary: (dir) => {
        if (dir === 'backward') {
          if (mode === 'scroll') return measureScroll({ scroller: dom.scroller }).atTop;
          return page <= 0;
        }
        if (mode === 'scroll') return measureScroll({ scroller: dom.scroller }).atBottom;
        return page >= pageCount - 1;
      },
      canGo,
      labelFor,
      onCommit: (dir) => {
        if (dir === 'backward') void goBackwardChapter();
        else void goForwardChapter();
      },
    });
  }

  function updateTranslateState() {
    const visible = Boolean(chapter && chapterHasTranslation(chapter));
    if (!visible) showTranslated = false;
    if (shell.setTranslateState) {
      shell.setTranslateState({ visible, translated: visible && showTranslated });
    }
  }

  // --- chapter fetch / cache ---------------------------------------------------

  async function fetchChapter(idx) {
    const offline = isOfflineNow() || (typeof navigator !== 'undefined' && navigator.onLine === false);
    const cacheKey = `${workId}:${idx}`;
    if (offline) {
      const cached = await ledger.getChapter(workId, idx).catch(() => null);
      if (cached) return { chapter: cached, fromCache: true };
      const error = new Error('offline');
      error.offline = true;
      throw error;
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
      if (isOfflineNow() || (typeof navigator !== 'undefined' && navigator.onLine === false)) {
        const error = new Error('offline');
        error.offline = true;
        throw error;
      }
      throw err;
    }
  }

  function prefetchChapters(centerIdx) {
    if (destroyed || isOfflineNow()) return;
    for (const idx of [centerIdx, centerIdx + 1, centerIdx - 1]) {
      if (idx < 0 || idx >= chapterCount) continue;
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

  async function loadAnnotations() {
    try {
      const list = await apiRead.getAnnotations(workId);
      annotations = Array.isArray(list) ? list : [];
      ledger.cacheJson(`annotations:${workId}`, annotations).catch(() => {});
    } catch {
      const cached = await ledger.getJson(`annotations:${workId}`).catch(() => null);
      annotations = Array.isArray(cached) ? cached : [];
    }
    if (!destroyed && layer && chapter) layer.refresh(annotations, chapterIdx);
  }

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
      const anchor = currentAnchorInfo();
      applyLayout();
      page = clampPage(
        pageForBlock({ content: dom.content, blockIdx: anchor.blockIdx, contentWidth: geometry.contentWidth, columnGap: geometry.columnGap, pageCount }),
        pageCount,
      );
      applyTransform();
      syncScrubber();
      updateHud();
    });
  }

  /**
   * Render the current `chapter` into `#novel-content` and position the page /
   * scroll. `page` / `blockIdx` / `pos` override the target.
   */
  function renderCurrent({ page: targetPage = null, blockIdx = null, pos = null } = {}) {
    renderChapterHtml(dom.content, chapter, { workId, showTranslated });
    applyLayout();
    attachImageListeners();
    if (layer) layer.refresh(annotations, chapterIdx);

    if (mode === 'scroll') {
      clearPageTransform(dom.content);
      if (pos === 'end') {
        scrollToBottom(dom.scroller);
      } else if (blockIdx !== null && blockIdx !== undefined) {
        scrollToBlock({ content: dom.content, scroller: dom.scroller, blockIdx });
      } else {
        scrollToProgress(dom.scroller, 0);
      }
      page = 0;
    } else {
      let target = 0;
      if (pos === 'end') target = pageCount - 1;
      else if (blockIdx !== null && blockIdx !== undefined && blockIdx > 0) {
        target = pageForBlock({ content: dom.content, blockIdx, contentWidth: geometry.contentWidth, columnGap: geometry.columnGap, pageCount });
      } else if (targetPage !== null && targetPage !== undefined) {
        target = targetPage;
      } else if (blockIdx !== null && blockIdx !== undefined) {
        target = pageForBlock({ content: dom.content, blockIdx, contentWidth: geometry.contentWidth, columnGap: geometry.columnGap, pageCount });
      }
      page = clampPage(target, pageCount);
      applyTransform();
    }

    updateTranslateState();
    syncScrubber();
    syncEdge();
    updateHud();
    queueProgress();
  }

  async function loadChapter(targetIdx, { page: targetPage = null, blockIdx = null, pos = null, announceChapter = true } = {}) {
    if (destroyed || !dom) return false;
    const nextIdx = clampInt(targetIdx, 0, chapterCount - 1);
    const myToken = ++chapterToken;
    shell.hideNotice();
    let result;
    try {
      result = await fetchChapter(nextIdx);
    } catch (err) {
      if (myToken !== chapterToken || destroyed) return false;
      const offlineErr = isOfflineNow() || Boolean(err && err.offline) || (typeof navigator !== 'undefined' && navigator.onLine === false);
      const message = offlineErr
        ? `Chapter ${nextIdx + 1} isn't cached offline.`
        : `Chapter ${nextIdx + 1} could not be loaded.`;
      shell.showNotice(message, {
        actionLabel: 'Retry',
        onAction: () => {
          loadChapter(nextIdx, { page: targetPage, blockIdx, pos, announceChapter });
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
    renderCurrent({ page: targetPage, blockIdx, pos });
    prefetchChapters(chapterIdx);
    if (announceChapter) {
      shell.announce(`Chapter ${chapterIdx + 1} of ${chapterCount}. ${chapterLabel(chapterList, chapterIdx)}`);
    }
    return true;
  }

  async function toggleTranslation() {
    if (destroyed || !chapter || !chapterHasTranslation(chapter)) return;
    const anchor = currentAnchorInfo();
    const keepPage = page;
    showTranslated = !showTranslated;
    renderCurrent({ page: keepPage, blockIdx: anchor.blockIdx });
    updateTranslateState();
    shell.announce(showTranslated ? 'Showing translated text' : 'Showing original text');
  }

  // --- navigation ---------------------------------------------------------------

  async function goToPage(target) {
    if (destroyed || !dom || !chapter) return;
    if (mode === 'scroll') {
      scrollToProgress(dom.scroller, clamp01(finite(target, 0) / Math.max(1, pageCount - 1)));
      return;
    }
    const next = clampPage(target, pageCount);
    if (next === page) return;
    page = next;
    applyTransform();
    updateHud();
    queueProgress();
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
    const anchor = currentAnchorInfo();
    const wasMode = mode;
    prefs = saveNovelPrefs(normalizeNovelPrefs({ ...prefs, ...(nextPrefs || {}) }));
    mode = prefs.mode === 'scroll' ? 'scroll' : 'paged';
    applyLayout();
    if (mode === 'scroll') {
      clearPageTransform(dom.content);
      if (wasMode !== 'scroll') {
        // Entering scroll mode: land on the block that was at the top of the page.
        scrollToBlock({ content: dom.content, scroller: dom.scroller, blockIdx: anchor.blockIdx });
      }
    } else {
      const targetBlock = anchor.blockIdx;
      page = clampPage(
        pageForBlock({ content: dom.content, blockIdx: targetBlock, contentWidth: geometry.contentWidth, columnGap: geometry.columnGap, pageCount }),
        pageCount,
      );
      applyTransform();
    }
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

  function openModeMenu(anchor) {
    const check = (active) => (active ? '✓ ' : '');
    openMenu(
      anchor,
      [
        { label: `${check(mode === 'paged')}Paged`, icon: 'book', onSelect: () => setMode('paged') },
        { label: `${check(mode === 'scroll')}Continuous scroll`, icon: 'list', onSelect: () => setMode('scroll') },
        { label: 'Typography…', icon: 'settings', onSelect: () => openTypography() },
      ],
      { align: 'end', label: 'Reader mode' },
    );
  }

  function openTypography() {
    openTypographyDialog({
      prefs,
      onChange: (nextPrefs) => applyPrefs(nextPrefs),
    });
  }

  // --- TOC / bookmarks / annotations -----------------------------------------------

  function jumpToAnchor({ chapterIdx: targetChapter, blockIdx = 0 }) {
    if (destroyed || !dom || !chapter) return;
    const ch = clampInt(targetChapter, 0, chapterCount - 1);
    if (ch === chapterIdx) {
      if (mode === 'scroll') {
        scrollToBlock({ content: dom.content, scroller: dom.scroller, blockIdx });
      } else {
        page = clampPage(
          pageForBlock({ content: dom.content, blockIdx, contentWidth: geometry.contentWidth, columnGap: geometry.columnGap, pageCount }),
          pageCount,
        );
        applyTransform();
        updateHud();
        queueProgress();
      }
      return;
    }
    void loadChapter(ch, { blockIdx });
  }

  function openToc() {
    openTocDialog({
      chapters: chapterList,
      currentChapter: chapterIdx,
      getBookmarks: fetchBookmarks,
      onSelectChapter: (idx) => {
        if (idx === chapterIdx) return;
        void loadChapter(idx, { page: 0 });
      },
      onSelectBookmark: (bookmark) => {
        jumpToAnchor({ chapterIdx: Number(bookmark.chapter_idx) || 0, blockIdx: Number(bookmark.block_idx) || 0 });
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
      const anchor = currentAnchorInfo();
      const excerpt = blockExcerpt({ content: dom.content, blockIdx: anchor.blockIdx, maxChars: 42 });
      const base = `Ch. ${chapterIdx + 1}`;
      const label = (excerpt ? `${base} · ${excerpt}` : `${base} · Page ${page + 1}`).slice(0, 120);
      await apiRead.addBookmark(workId, {
        chapter_idx: chapterIdx,
        block_idx: anchor.blockIdx,
        char_offset: anchor.charOffset,
        pct: overallPct(),
        label,
      });
      showSnackbar('Bookmark saved', { variant: 'success' });
      shell.announce('Bookmark saved');
    } catch (err) {
      showSnackbar(apiRead.errorMessage(err, 'Could not save bookmark.'), { variant: 'error' });
    } finally {
      bookmarkBusy = false;
    }
  }

  // --- scroll / resize --------------------------------------------------------------

  function onScroll() {
    if (destroyed || mode !== 'scroll' || !dom) return;
    if (scrollRaf) return;
    scrollRaf = requestAnimationFrame(() => {
      scrollRaf = 0;
      if (destroyed || mode !== 'scroll' || !dom) return;
      updateHud();
      queueProgress();
    });
  }

  function onResize() {
    if (destroyed || !dom || !chapter) return;
    if (resizeRaf) return;
    resizeRaf = requestAnimationFrame(() => {
      resizeRaf = 0;
      if (destroyed || !dom || !chapter) return;
      const anchor = currentAnchorInfo();
      applyLayout();
      if (mode === 'scroll') {
        scrollToBlock({ content: dom.content, scroller: dom.scroller, blockIdx: anchor.blockIdx });
      } else {
        page = clampPage(
          pageForBlock({ content: dom.content, blockIdx: anchor.blockIdx, contentWidth: geometry.contentWidth, columnGap: geometry.columnGap, pageCount }),
          pageCount,
        );
        applyTransform();
      }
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
      shell.setControls({ toc: true, typography: true, mode: true, bookmark: true, annotations: true, zoom: false, translate: false });
    }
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
    dom.content.addEventListener('load', onImageLoad, true);
    dom.content.addEventListener('error', onImageLoad, true);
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
      pos: startSpec.pos,
      announceChapter: false,
    });
    if (!destroyed && chapter) {
      if (startSpec.pageLast && mode === 'paged') {
        page = pageCount - 1;
        applyTransform();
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
      dom.content.removeEventListener('load', onImageLoad, true);
      dom.content.removeEventListener('error', onImageLoad, true);
      if (dom.view.parentNode) dom.view.parentNode.removeChild(dom.view);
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
    goToPage,
    openToc,
    openModeMenu,
    openTypography,
    openAnnotations,
    addBookmark,
    toggleTranslation,
    setMode,
    isRtl: () => false,
    currentPage: () => page,
    getMode: () => mode,
    chapterCount,
  };
}

export default createNovelReader;
