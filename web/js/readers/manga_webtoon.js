// Vundabar Fixed-Page Reader — continuous Webtoon mode.
//
// Renders every page of the manifest as a stacked, lazily loaded image inside
// a vertical scroller. Geometry (total strip height, the page at the viewport
// centre, scroll progress) comes from `vundabar-wasm`'s webtoon helpers with
// pure-JS fallbacks; images are lazy (`loading="lazy"`), cached blobs from the
// offline ledger are used when the server is unreachable, and a page that has
// never been cached shows a calm inline placeholder instead of a broken image.

import { el } from '../core/components.js';
import * as wasm from '../core/wasm.js';
import { finite } from './reader_math.js';

const DEFAULT_GAP = 8;
const PLACEHOLDER_ASPECT = 2 / 3; // height / width for an unloaded page
const BUFFER_PX = 320;
const KEEP_RADIUS = 5;

/** Pure JS fallback for `readerWebtoonTotalHeight`. */
export function fallbackTotalHeight(pageHeights, gap = DEFAULT_GAP) {
  const heights = pageHeights && typeof pageHeights.length === 'number' ? pageHeights : [];
  const g = Math.max(0, finite(gap, DEFAULT_GAP));
  let total = 0;
  for (let i = 0; i < heights.length; i += 1) {
    if (i > 0) total += g;
    total += Math.max(0, finite(heights[i], 0));
  }
  return total;
}

/** Pure JS fallback for `readerWebtoonPageAtScroll`. */
export function fallbackPageAtScroll({ scrollTop, viewportHeight, pageHeights, gap = DEFAULT_GAP }) {
  const heights = pageHeights && typeof pageHeights.length === 'number' ? pageHeights : [];
  if (!heights.length) return 0;
  const g = Math.max(0, finite(gap, DEFAULT_GAP));
  const focus = Math.max(0, finite(scrollTop, 0)) + Math.max(0, finite(viewportHeight, 0)) * 0.5;
  let offset = 0;
  for (let i = 0; i < heights.length; i += 1) {
    const end = offset + Math.max(0, finite(heights[i], 0));
    if (focus < end) return i;
    offset = end + g;
  }
  return heights.length - 1;
}

/** Pure JS fallback for `readerWebtoonScrollForPage`. */
export function fallbackScrollForPage({ page, pageHeights, gap = DEFAULT_GAP }) {
  const heights = pageHeights && typeof pageHeights.length === 'number' ? pageHeights : [];
  if (!heights.length) return 0;
  const g = Math.max(0, finite(gap, DEFAULT_GAP));
  const index = Math.max(0, Math.min(heights.length - 1, Math.floor(finite(page, 0))));
  let offset = 0;
  for (let i = 0; i < index; i += 1) offset += Math.max(0, finite(heights[i], 0)) + g;
  return Math.max(0, offset);
}

/** Pure JS fallback for `readerWebtoonProgress`. */
export function fallbackProgress({ scrollTop, viewportHeight, totalHeight }) {
  const total = Math.max(0, finite(totalHeight, 0));
  const viewport = Math.max(0, finite(viewportHeight, 0));
  const maxScroll = total - viewport;
  if (maxScroll <= 0) return 0;
  return Math.max(0, Math.min(1, Math.max(0, finite(scrollTop, 0)) / maxScroll));
}

// WASM helpers from `core/wasm.js`: `readerWebtoonTotalHeight(pageHeights, gap)`
// is positional; the scroll helpers take an options object. Every wrapper
// falls back to the pure-JS mirror on any error.

export function webtoonTotalHeight(pageHeights, gap = DEFAULT_GAP) {
  try {
    const fn = wasm.readerWebtoonTotalHeight;
    if (typeof fn === 'function') {
      const value = fn(pageHeights, gap);
      if (Number.isFinite(value)) return value;
    }
  } catch {
    /* fall back */
  }
  return fallbackTotalHeight(pageHeights, gap);
}

export function webtoonPageAtScroll({ scrollTop, viewportHeight, pageHeights, gap = DEFAULT_GAP }) {
  try {
    const fn = wasm.readerWebtoonPageAtScroll;
    if (typeof fn === 'function') {
      const value = fn({ scrollTop, viewportHeight, pageHeights, gap });
      if (Number.isFinite(value)) return Math.max(0, Math.round(value));
    }
  } catch {
    /* fall back */
  }
  return fallbackPageAtScroll({ scrollTop, viewportHeight, pageHeights, gap });
}

export function webtoonScrollForPage({ page, pageHeights, gap = DEFAULT_GAP }) {
  try {
    const fn = wasm.readerWebtoonScrollForPage;
    if (typeof fn === 'function') {
      const value = fn({ page, pageHeights, gap });
      if (Number.isFinite(value)) return Math.max(0, value);
    }
  } catch {
    /* fall back */
  }
  return fallbackScrollForPage({ page, pageHeights, gap });
}

export function webtoonProgress({ scrollTop, viewportHeight, totalHeight }) {
  try {
    const fn = wasm.readerWebtoonProgress;
    if (typeof fn === 'function') {
      const value = fn({ scrollTop, viewportHeight, totalHeight });
      if (Number.isFinite(value)) return Math.max(0, Math.min(1, value));
    }
  } catch {
    /* fall back */
  }
  return fallbackProgress({ scrollTop, viewportHeight, totalHeight });
}

/**
 * Create the continuous webtoon view.
 *
 * @param {{
 *   workId: number,
 *   pages: {idx: number, url?: string, width?: number|null, height?: number|null}[],
 *   pageUrl: (idx: number) => string,
 *   gap?: number,
 *   isOffline: () => boolean,
 *   getCachedPage: (idx: number) => Promise<Blob|null>,
 *   onPageChange?: (pageIdx: number, progress: number, info: {atTop: boolean, atBottom: boolean}) => void,
 *   onNeedCache?: (idx: number) => void,
 *   reducedMotion?: boolean,
 * }} options
 */
export function createWebtoonView({
  workId,
  pages = [],
  pageUrl,
  gap = DEFAULT_GAP,
  isOffline,
  getCachedPage,
  fetchPage,
  onPageChange,
  onNeedCache,
  reducedMotion = false,
}) {
  const pageCount = pages.length;
  const blobUrls = new Map();
  const loadingPages = new Set();
  const dirtyIndices = new Set();
  const cleanups = [];
  let destroyed = false;
  let needsFullMeasure = true;
  const heights = new Float64Array(pageCount);
  let total = 0;
  let currentPage = 0;
  let progress = 0;
  let atTop = true;
  let atBottom = false;
  let rafId = 0;
  let measureRaf = 0;
  let pendingScrollTop = null;
  let pendingPage = null;

  const element = el('div', {
    class: 'manga-webtoon',
    id: 'manga-webtoon',
    tabindex: '0',
    role: 'region',
    'aria-label': 'Continuous pages',
  });

  const wrappers = [];
  const images = [];
  const missing = [];

  function isOfflineNow() {
    try {
      return Boolean(isOffline && isOffline());
    } catch {
      return false;
    }
  }

  function revokeUrl(idx) {
    const url = blobUrls.get(idx);
    if (url) {
      blobUrls.delete(idx);
      try {
        URL.revokeObjectURL(url);
      } catch {
        /* ignore */
      }
    }
  }

  function markMissing(idx, message) {
    const wrapper = wrappers[idx];
    if (!wrapper || wrapper.dataset.loaded === 'true') return;
    wrapper.classList.add('is-missing');
    dirtyIndices.add(idx);
    scheduleMeasure();
    let banner = wrapper.querySelector('.manga-webtoon-missing');
    if (!banner) {
      banner = el('div', { class: 'manga-webtoon-missing', role: 'status' });
      banner.appendChild(el('p', { class: 'manga-webtoon-missing-text' }, message || `Page ${idx + 1} isn't cached offline.`));
      const retry = el('button', { class: 'btn btn--outlined btn--sm', type: 'button' }, 'Retry');
      retry.addEventListener('click', () => {
        wrapper.classList.remove('is-missing');
        if (banner) banner.remove();
        wrapper.dataset.loaded = '';
        dirtyIndices.add(idx);
        scheduleMeasure();
        loadPage(idx);
      });
      banner.appendChild(retry);
      wrapper.appendChild(banner);
    }
  }

  function applyBlob(idx, blob) {
    if (destroyed || !blob) return false;
    const img = images[idx];
    if (!img) return false;
    revokeUrl(idx);
    const url = URL.createObjectURL(blob);
    blobUrls.set(idx, url);
    img.dataset.fromCache = 'true';
    img.src = url;
    return true;
  }

  async function applyCached(idx) {
    let blob = null;
    try {
      blob = await getCachedPage(idx);
    } catch {
      blob = null;
    }
    return applyBlob(idx, blob);
  }

  async function loadPage(idx) {
    if (destroyed || idx < 0 || idx >= pageCount) return;
    const img = images[idx];
    const wrapper = wrappers[idx];
    if (!img || !wrapper) return;
    if (img.dataset.loaded === 'true' || loadingPages.has(idx)) return;
    loadingPages.add(idx);
    try {
      wrapper.classList.remove('is-missing');
      const banner = wrapper.querySelector('.manga-webtoon-missing');
      if (banner) banner.remove();
      // Always prefer the offline ledger so prefetched/previously viewed pages
      // are reused as blob URLs without issuing duplicate HTTP requests.
      const cachedOk = await applyCached(idx);
      if (cachedOk || destroyed) return;
      if (isOfflineNow()) {
        if (!destroyed && wrapper.dataset.loaded !== 'true') {
          markMissing(idx, `Page ${idx + 1} isn't cached offline.`);
        }
        return;
      }
      if (typeof fetchPage === 'function') {
        try {
          const blob = await fetchPage(idx);
          if (destroyed) return;
          // Page may have been evicted or already loaded while the fetch was in flight.
          if (img.dataset.loaded === 'true' || Math.abs(idx - currentPage) > KEEP_RADIUS) return;
          if (applyBlob(idx, blob)) return;
        } catch {
          if (!destroyed && wrapper.dataset.loaded !== 'true') {
            markMissing(idx, `Page ${idx + 1} could not be loaded.`);
          }
          return;
        }
      }
      img.dataset.source = 'network';
      img.src = pageUrl(idx);
    } finally {
      loadingPages.delete(idx);
    }
  }

  async function handleImageError(idx) {
    if (destroyed) return;
    const img = images[idx];
    if (!img) return;
    if (img.dataset.fromCache === 'true') {
      markMissing(idx, `Page ${idx + 1} isn't cached offline.`);
      return;
    }
    // Network failure: fall back to a cached blob when available.
    const ok = await applyCached(idx);
    if (!ok && !destroyed) markMissing(idx, `Page ${idx + 1} isn't cached offline.`);
  }

  function handleImageLoad(idx) {
    const img = images[idx];
    const wrapper = wrappers[idx];
    if (destroyed || !img || !wrapper) return;
    img.dataset.loaded = 'true';
    wrapper.dataset.loaded = 'true';
    wrapper.classList.remove('is-missing');
    const banner = wrapper.querySelector('.manga-webtoon-missing');
    if (banner) banner.remove();
    const nw = Number(img.naturalWidth) || 0;
    const nh = Number(img.naturalHeight) || 0;
    if (nw > 0 && nh > 0) {
      wrapper.style.aspectRatio = `${nw} / ${nh}`;
    }
    dirtyIndices.add(idx);
    scheduleMeasure();
    if (img.dataset.fromCache !== 'true' && typeof onNeedCache === 'function') {
      try {
        onNeedCache(idx);
      } catch {
        /* best effort */
      }
    }
  }

  for (let idx = 0; idx < pageCount; idx += 1) {
    const meta = pages[idx] || {};
    const width = Number(meta.width) || 0;
    const height = Number(meta.height) || 0;
    const wrapper = el('div', {
      class: 'manga-webtoon-page',
      dataset: { pageIdx: String(idx) },
    });
    if (width > 0 && height > 0) {
      wrapper.style.aspectRatio = `${width} / ${height}`;
    } else {
      wrapper.style.aspectRatio = `1 / ${1 / PLACEHOLDER_ASPECT}`;
    }
    const img = el('img', {
      class: 'manga-webtoon-img',
      alt: `Page ${idx + 1}`,
      loading: 'lazy',
      decoding: 'async',
      draggable: 'false',
    });
    img.addEventListener('load', () => handleImageLoad(idx));
    img.addEventListener('error', () => {
      handleImageError(idx);
    });
    wrapper.appendChild(img);
    element.appendChild(wrapper);
    wrappers.push(wrapper);
    images.push(img);
    missing.push(false);
  }

  function measure() {
    if (destroyed) return;
    let changed = false;
    if (needsFullMeasure) {
      needsFullMeasure = false;
      dirtyIndices.clear();
      for (let i = 0; i < pageCount; i += 1) {
        const raw = wrappers[i] ? wrappers[i].offsetHeight : 0;
        const h = raw > 0 ? raw : 0;
        if (h !== heights[i]) {
          heights[i] = h;
          changed = true;
        }
      }
    } else if (dirtyIndices.size) {
      for (const idx of dirtyIndices) {
        const raw = wrappers[idx] ? wrappers[idx].offsetHeight : 0;
        const h = raw > 0 ? raw : 0;
        if (h !== heights[idx]) {
          heights[idx] = h;
          changed = true;
        }
      }
      dirtyIndices.clear();
    } else {
      return;
    }
    if (changed || total === 0) {
      total = webtoonTotalHeight(heights, gap);
    }
    if (changed && pendingPage !== null) {
      // Keep the requested page anchored after late-loading images change the strip.
      const target = pendingPage;
      pendingPage = null;
      scrollToPage(target, { smooth: false });
    }
  }

  function emit() {
    const info = { atTop, atBottom };
    if (typeof onPageChange === 'function') {
      try {
        onPageChange(currentPage, progress, info);
      } catch {
        /* view must never break the reader */
      }
    }
  }

  function evictDistantPages(center) {
    for (let idx = 0; idx < pageCount; idx += 1) {
      if (Math.abs(idx - center) <= KEEP_RADIUS) continue;
      const img = images[idx];
      const wrapper = wrappers[idx];
      if (!img || !wrapper) continue;
      if (img.dataset.loaded === 'true' || img.getAttribute('src') || blobUrls.has(idx)) {
        img.removeAttribute('src');
        img.dataset.loaded = '';
        img.dataset.fromCache = '';
        wrapper.dataset.loaded = '';
        revokeUrl(idx);
      }
    }
  }

  function ensureWindowLoaded(center) {
    const start = Math.max(0, center - 2);
    const end = Math.min(pageCount - 1, center + 4);
    for (let idx = start; idx <= end; idx += 1) {
      const img = images[idx];
      if (img && img.dataset.loaded !== 'true' && !img.getAttribute('src')) {
        void loadPage(idx);
      }
    }
  }

  function updateFromScroll() {
    if (destroyed) return;
    if (measureRaf) {
      measureRaf = 0;
      measure();
    }
    const scrollTop = Math.max(0, element.scrollTop);
    const viewportHeight = Math.max(1, element.clientHeight);
    const maxScroll = Math.max(0, total - viewportHeight);
    const page = pageCount ? webtoonPageAtScroll({ scrollTop, viewportHeight, pageHeights: heights, gap }) : 0;
    const nextProgress = webtoonProgress({ scrollTop, viewportHeight, totalHeight: total });
    const nextAtTop = scrollTop <= 2;
    const nextAtBottom = maxScroll <= 2 || scrollTop >= maxScroll - 2;
    const pageChanged = page !== currentPage;
    const changed = pageChanged || Math.abs(nextProgress - progress) > 0.001 || nextAtTop !== atTop || nextAtBottom !== atBottom;
    currentPage = page;
    progress = nextProgress;
    atTop = nextAtTop;
    atBottom = nextAtBottom;
    if (pageChanged) {
      ensureWindowLoaded(page);
      evictDistantPages(page);
    }
    if (changed) emit();
  }

  function scheduleUpdate() {
    if (destroyed || rafId) return;
    rafId = requestAnimationFrame(() => {
      rafId = 0;
      updateFromScroll();
    });
  }

  function scheduleMeasure() {
    if (destroyed || measureRaf) return;
    measureRaf = requestAnimationFrame(() => {
      measureRaf = 0;
      measure();
      updateFromScroll();
    });
  }

  function maxScroll() {
    return Math.max(0, total - Math.max(1, element.clientHeight));
  }

  function scrollToPage(idx, { smooth = false } = {}) {
    const target = Math.max(0, Math.min(pageCount - 1, Math.floor(finite(idx, 0))));
    pendingPage = target;
    measure();
    pendingPage = null;
    const y = Math.max(0, Math.min(maxScroll(), webtoonScrollForPage({ page: target, pageHeights: heights, gap })));
    const behavior = smooth && !reducedMotion ? 'smooth' : 'auto';
    try {
      element.scrollTo({ top: y, behavior });
    } catch {
      element.scrollTop = y;
    }
    // Optimistically reflect the target so a click responds immediately even
    // before the browser dispatches the scroll event.
    const viewportHeight = Math.max(1, element.clientHeight);
    currentPage = target;
    progress = webtoonProgress({ scrollTop: y, viewportHeight, totalHeight: total });
    atTop = y <= 2;
    atBottom = maxScroll() <= 2 || y >= maxScroll() - 2;
    ensureWindowLoaded(target);
    evictDistantPages(target);
    emit();
  }

  function scrollToProgress(value) {
    const p = Math.max(0, Math.min(1, finite(value, 0)));
    const y = p * maxScroll();
    try {
      element.scrollTo({ top: y, behavior: 'auto' });
    } catch {
      element.scrollTop = y;
    }
    scheduleUpdate();
  }

  function scrollToEnd() {
    const y = maxScroll();
    try {
      element.scrollTo({ top: y, behavior: 'auto' });
    } catch {
      element.scrollTop = y;
    }
    scheduleUpdate();
  }

  function scrollByViewport(direction) {
    const delta = Math.max(120, element.clientHeight * 0.82) * direction;
    const y = Math.max(0, Math.min(maxScroll(), element.scrollTop + delta));
    try {
      element.scrollTo({ top: y, behavior: reducedMotion ? 'auto' : 'smooth' });
    } catch {
      element.scrollTop = y;
    }
  }

  function onScroll() {
    scheduleUpdate();
  }

  function onResize() {
    const page = currentPage;
    pendingPage = page;
    needsFullMeasure = true;
    scheduleMeasure();
  }

  element.addEventListener('scroll', onScroll, { passive: true });
  const ro = typeof ResizeObserver === 'function' ? new ResizeObserver(onResize) : null;
  if (ro) ro.observe(element);
  window.addEventListener('resize', onResize);
  cleanups.push(() => {
    element.removeEventListener('scroll', onScroll);
    window.removeEventListener('resize', onResize);
    if (ro) ro.disconnect();
    if (rafId) cancelAnimationFrame(rafId);
    if (measureRaf) cancelAnimationFrame(measureRaf);
  });

  function attach(parent) {
    if (parent && element.parentNode !== parent) parent.appendChild(element);
  }

  function start() {
    // Load the first screen plus a small buffer eagerly; lazy loading handles
    // the rest. Offline misses show the calm placeholder.
    for (let idx = 0; idx < Math.min(pageCount, 3); idx += 1) loadPage(idx);
    requestAnimationFrame(() => {
      if (destroyed) return;
      measure();
      const target = pendingScrollTop !== null ? pendingScrollTop : pendingPage !== null ? pendingPage : currentPage;
      pendingScrollTop = null;
      pendingPage = null;
      scrollToPage(target, { smooth: false });
    });
  }

  function setPage(idx, { smooth = false } = {}) {
    scrollToPage(idx, { smooth });
  }

  function refresh() {
    needsFullMeasure = true;
    measure();
    updateFromScroll();
  }

  function destroy() {
    if (destroyed) return;
    destroyed = true;
    for (const cleanup of cleanups) {
      try {
        cleanup();
      } catch {
        /* ignore */
      }
    }
    cleanups.length = 0;
    for (const idx of Array.from(blobUrls.keys())) revokeUrl(idx);
    if (element.parentNode) element.parentNode.removeChild(element);
  }

  return {
    element,
    attach,
    start,
    destroy,
    refresh,
    setPage,
    scrollToPage,
    scrollToProgress,
    scrollToEnd,
    scrollByViewport,
    currentPage: () => currentPage,
    progress: () => progress,
    totalHeight: () => total,
    atTop: () => atTop,
    atBottom: () => atBottom,
    isAtTop: () => element.scrollTop <= 2,
    isAtBottom: () => element.scrollTop >= maxScroll() - 2,
    pageCount,
    // test/helper hooks
    _loadPage: loadPage,
  };
}

export default createWebtoonView;
