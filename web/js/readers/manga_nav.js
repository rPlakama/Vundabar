// Vundabar Fixed-Page Reader — pure navigation & spread math.
//
// Maps the page index, reading direction (LTR/RTL) and display mode
// (`single | dual | webtoon`) to visible pages, next/previous targets,
// indicator text and keyboard actions. `vundabar-wasm`'s `reader_spread`
// provides the authoritative dual-page spread placement; a pure JS fallback
// mirrors its documented semantics so the reader still works without WASM.

import { el, openDialog, openMenu, showSnackbar } from '../core/components.js';
import * as wasm from '../core/wasm.js';
import * as apiRead from '../spaces/read/api_read.js';

export const MANGA_MODES = Object.freeze(['single', 'dual', 'webtoon']);
export const DEFAULT_GAP = 8;
export const DEFAULT_RTL_LANGS = Object.freeze(['ja', 'ko', 'zh']);

function finite(value, fallback = 0) {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

/** Clamp a page index into `0..pageCount-1` (0 when empty). */
export function clampPage(page, pageCount) {
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return 0;
  const p = Math.floor(finite(page, 0));
  return Math.max(0, Math.min(count - 1, p));
}

/** Number of pages in a manifest, tolerating `page_count` vs `pages.length`. */
export function resolvePageCount(manifest) {
  if (!manifest || typeof manifest !== 'object') return 0;
  const fromPages = Array.isArray(manifest.pages) ? manifest.pages.length : 0;
  if (fromPages > 0) return fromPages;
  const declared = Math.floor(finite(manifest.page_count, 0));
  return Math.max(0, declared);
}

/** True when the reader should default to right-to-left page turns. */
export function isRtlLanguage(language) {
  const lang = String(language || '').trim().toLowerCase();
  if (!lang) return false;
  return DEFAULT_RTL_LANGS.some((prefix) => lang === prefix || lang.startsWith(`${prefix}-`) || lang.startsWith(`${prefix}_`));
}

/**
 * Resolve the `?page=` query value. `'last'` maps to the final page, numeric
 * values clamp to `0..count-1`; anything else returns `null` (use progress).
 */
export function parseInitialPage(value, pageCount) {
  if (value === undefined || value === null) return null;
  const text = String(value).trim().toLowerCase();
  if (text === '') return null;
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return 0;
  if (text === 'last' || text === 'end') return count - 1;
  if (text === 'first' || text === 'start') return 0;
  const n = Number(text);
  if (!Number.isFinite(n)) return null;
  return clampPage(n, count);
}

/** Pure JS fallback for `readerSpread` (mirrors vundabar-wasm semantics). */
export function spreadFallback({ page, pageCount, rtl = false, coverSingle = true }) {
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return { left: null, right: null };
  const current = clampPage(page, count);
  let base;
  if (coverSingle) {
    base = current === 0 ? 0 : 1 + Math.floor((current - 1) / 2) * 2;
  } else {
    base = Math.floor(current / 2) * 2;
  }
  const second = coverSingle && base === 0 ? null : base + 1 < count ? base + 1 : null;
  const first = base;
  return rtl ? { left: second, right: first } : { left: first, right: second };
}

/**
 * Dual-page spread placement for `page` (visual left/right page indices, or
 * `null` for an empty half). Uses `vundabar-wasm` when available.
 */
export function resolveSpread({ page, pageCount, rtl = false, coverSingle = true }) {
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return { left: null, right: null };
  try {
    const fn = wasm.readerSpread;
    if (typeof fn === 'function') {
      const result = fn({
        page: clampPage(page, count),
        pageCount: count,
        rtl: Boolean(rtl),
        coverSingle: coverSingle !== false,
      });
      if (result && (result.left === null || Number.isFinite(result.left)) && (result.right === null || Number.isFinite(result.right))) {
        return { left: result.left ?? null, right: result.right ?? null };
      }
    }
  } catch {
    /* fall back to pure math */
  }
  return spreadFallback({ page, pageCount: count, rtl, coverSingle });
}

function spreadFrom(spread) {
  const indices = [];
  if (spread.left !== null && spread.left !== undefined) indices.push(spread.left);
  if (spread.right !== null && spread.right !== undefined) indices.push(spread.right);
  return indices;
}

/**
 * Pages to render for a display mode.
 * @returns {{ idx: number, slot: 'full'|'left'|'right' }[]}
 */
export function visiblePages({ mode = 'single', page, pageCount, rtl = false, coverSingle = true }) {
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return [];
  const current = clampPage(page, count);
  if (mode === 'dual') {
    const spread = resolveSpread({ page: current, pageCount: count, rtl, coverSingle });
    const out = [];
    if (spread.left !== null && spread.left !== undefined) out.push({ idx: spread.left, slot: 'left' });
    if (spread.right !== null && spread.right !== undefined) out.push({ idx: spread.right, slot: 'right' });
    return out;
  }
  return [{ idx: current, slot: 'full' }];
}

/** Next page target for a paged mode, or `null` at the last page/spread. */
export function nextTarget({ mode = 'single', page, pageCount, rtl = false, coverSingle = true }) {
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return null;
  const current = clampPage(page, count);
  if (mode === 'dual') {
    const spread = resolveSpread({ page: current, pageCount: count, rtl, coverSingle });
    const indices = spreadFrom(spread);
    const last = indices.length ? Math.max(...indices) : current;
    const target = last + 1;
    return target < count ? target : null;
  }
  return current + 1 < count ? current + 1 : null;
}

/** Previous page target for a paged mode, or `null` at the first page/spread. */
export function prevTarget({ mode = 'single', page, pageCount, rtl = false, coverSingle = true }) {
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return null;
  const current = clampPage(page, count);
  if (mode === 'dual') {
    const spread = resolveSpread({ page: current, pageCount: count, rtl, coverSingle });
    const indices = spreadFrom(spread);
    const first = indices.length ? Math.min(...indices) : current;
    const target = first - 1;
    return target >= 0 ? target : null;
  }
  return current > 0 ? current - 1 : null;
}

/** True when the reader is at the first page/spread for a paged mode. */
export function atStart({ mode = 'single', page, pageCount, rtl = false, coverSingle = true }) {
  return prevTarget({ mode, page, pageCount, rtl, coverSingle }) === null;
}

/** True when the reader is at the last page/spread for a paged mode. */
export function atEnd({ mode = 'single', page, pageCount, rtl = false, coverSingle = true }) {
  return nextTarget({ mode, page, pageCount, rtl, coverSingle }) === null;
}

/**
 * Human-readable indicator text + percentage (0..100) for the current page.
 * Format is stable and parseable: `Page 1 / 3` or `Pages 2–3 / 12`.
 */
export function indicatorText({ mode = 'single', page, pageCount, rtl = false, coverSingle = true }) {
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return { text: 'Page 0 / 0', pct: 0 };
  const current = clampPage(page, count);
  if (mode === 'dual') {
    const indices = spreadFrom(resolveSpread({ page: current, pageCount: count, rtl, coverSingle }));
    if (indices.length <= 1) {
      const only = indices.length ? indices[0] : current;
      return { text: `Page ${only + 1} / ${count}`, pct: Math.round(((only + 1) / count) * 100) };
    }
    const lo = Math.min(...indices);
    const hi = Math.max(...indices);
    return {
      text: `Pages ${lo + 1}–${hi + 1} / ${count}`,
      pct: Math.round(((hi + 1) / count) * 100),
    };
  }
  return { text: `Page ${current + 1} / ${count}`, pct: Math.round(((current + 1) / count) * 100) };
}

/**
 * Map a keyboard key to a paged navigation action, inverting ArrowLeft/Right
 * for RTL reading. `[` / `]` and PageUp/PageDown are direction-agnostic.
 * @returns {'next' | 'prev' | null}
 */
export function keyAction(key, { rtl = false } = {}) {
  switch (key) {
    case ']':
    case 'PageDown':
      return 'next';
    case '[':
    case 'PageUp':
      return 'prev';
    case 'ArrowRight':
      return rtl ? 'prev' : 'next';
    case 'ArrowLeft':
      return rtl ? 'next' : 'prev';
    default:
      return null;
  }
}

/* ------------------------------------------------------------------ */
/* TOC dialog + bookmark action (fixed-page reader)                    */
/* ------------------------------------------------------------------ */

/** Resolve a fixed-page bookmark back to a page index (label "Page N" or pct). */
export function bookmarkTarget(bookmark, pageCount = 0) {
  const count = Math.max(0, Math.floor(Number(pageCount) || 0));
  if (!bookmark || count === 0) return 0;
  const match = /^Page\s+(\d+)/i.exec(String(bookmark.label || ''));
  if (match) return clampPage(Number(match[1]) - 1, count);
  const pct = Number(bookmark.pct);
  if (Number.isFinite(pct) && pct > 0) return clampPage(Math.round(pct * count) - 1, count);
  return 0;
}

/**
 * Contents dialog for fixed-page works: page list (current highlighted) plus
 * the work's bookmarks (loaded on demand; clicking jumps to the page).
 */
export function openMangaToc({ workId, pageCount = 0, currentPage = 0, onSelectPage } = {}) {
  const count = Math.max(0, Math.floor(Number(pageCount) || 0));
  const current = clampPage(currentPage, count);
  const pageList = el('div', { class: 'reader-toc-list' });
  for (let idx = 0; idx < count; idx += 1) {
    const isCurrent = idx === current;
    pageList.appendChild(
      el(
        'button',
        {
          class: `reader-toc-item${isCurrent ? ' is-current' : ''}`,
          type: 'button',
          'aria-current': isCurrent ? 'true' : undefined,
          onClick: () => {
            dialogApi.close();
            if (typeof onSelectPage === 'function') onSelectPage(idx);
          },
        },
        `Page ${idx + 1}`,
      ),
    );
  }
  if (!count) pageList.appendChild(el('p', { class: 'muted' }, 'No pages are available.'));
  const bookmarksBody = el('div', { class: 'reader-toc-bookmarks' }, el('p', { class: 'muted' }, 'Loading bookmarks…'));
  const body = el(
    'div',
    { class: 'reader-toc' },
    el('section', { class: 'reader-toc-section' }, el('h2', { class: 'reader-toc-heading' }, 'Pages'), pageList),
    el('section', { class: 'reader-toc-section' }, el('h2', { class: 'reader-toc-heading' }, 'Bookmarks'), bookmarksBody),
  );
  const dialogApi = openDialog({
    title: 'Contents',
    body,
    size: 'medium',
    actions: [{ label: 'Close', variant: 'tonal' }],
  });
  apiRead
    .getBookmarks(workId)
    .then((bookmarks) => {
      if (!dialogApi.dialog || !dialogApi.dialog.open) return;
      bookmarksBody.textContent = '';
      const list = Array.isArray(bookmarks) ? bookmarks : [];
      if (!list.length) {
        bookmarksBody.appendChild(el('p', { class: 'muted' }, 'No bookmarks yet. Use the bookmark button to save your place.'));
        return;
      }
      for (const bookmark of list) {
        const target = bookmarkTarget(bookmark, count);
        bookmarksBody.appendChild(
          el(
            'button',
            {
              class: 'reader-toc-item reader-toc-bookmark',
              type: 'button',
              onClick: () => {
                dialogApi.close();
                if (typeof onSelectPage === 'function') onSelectPage(target);
              },
            },
            el('span', { class: 'reader-toc-bookmark-label' }, bookmark.label || `Page ${target + 1}`),
            el('span', { class: 'reader-toc-bookmark-meta muted' }, `Page ${target + 1}`),
          ),
        );
      }
    })
    .catch(() => {
      if (!dialogApi.dialog || !dialogApi.dialog.open) return;
      bookmarksBody.textContent = '';
      bookmarksBody.appendChild(el('p', { class: 'muted' }, 'Bookmarks are unavailable right now.'));
    });
  return dialogApi;
}

/**
 * Save a bookmark for the current fixed page. Returns the label on success,
 * `null` on failure (the snackbar already reports the error).
 */
export async function addMangaBookmark({ workId, page = 0, pageCount = 1 } = {}) {
  const count = Math.max(1, Math.floor(Number(pageCount) || 1));
  const current = clampPage(page, count);
  const label = `Page ${current + 1}`;
  try {
    await apiRead.addBookmark(workId, {
      chapter_idx: 0,
      block_idx: 0,
      char_offset: 0,
      pct: Math.max(0, Math.min(1, (current + 1) / count)),
      label,
    });
    showSnackbar('Bookmark saved', { variant: 'success' });
    return label;
  } catch (err) {
    showSnackbar(apiRead.errorMessage(err, 'Could not save bookmark.'), { variant: 'error' });
    return null;
  }
}

/** Mode menu for the fixed-page reader: single / dual / webtoon + RTL toggle. */
export function openMangaModeMenu(anchor, { mode = 'single', rtl = false, onMode, onRtl } = {}) {
  const check = (active) => (active ? '✓ ' : '');
  openMenu(
    anchor,
    [
      { label: `${check(mode === 'single')}Single page`, icon: 'book', onSelect: () => typeof onMode === 'function' && onMode('single') },
      { label: `${check(mode === 'dual')}Dual-page spread`, icon: 'grid', onSelect: () => typeof onMode === 'function' && onMode('dual') },
      { label: `${check(mode === 'webtoon')}Continuous webtoon`, icon: 'list', onSelect: () => typeof onMode === 'function' && onMode('webtoon') },
      { label: `${check(rtl)}Right-to-left reading`, icon: 'refresh', onSelect: () => typeof onRtl === 'function' && onRtl(!rtl) },
    ],
    { align: 'end', label: 'Reader mode' },
  );
}
