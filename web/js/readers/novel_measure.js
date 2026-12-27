// Vundabar Reflowable Novel Reader — typography preferences, layout geometry
// and content-anchored block/page mapping.
//
// The reader lays text out as a native CSS multi-column track: one column
// (`contentWidth` px) per page with `columnGap` px between pages. Geometry is
// measured once per resize/typography change; `vundabar-wasm`'s
// `readerPagesFromTrackWidth` converts the track `scrollWidth` into a page
// count. Top-level blocks of `#novel-content` are the content anchors used for
// progress, bookmarks and annotations.

import * as wasm from '../core/wasm.js';

export const NOVEL_PREFS_KEY = 'vundabar.reader.novel.prefs';

export const FONT_SIZE_RANGE = Object.freeze({ min: 14, max: 28, step: 1 });
export const LINE_HEIGHT_RANGE = Object.freeze({ min: 1.35, max: 2.0, step: 0.05 });
export const MEASURE_RANGE = Object.freeze({ min: 50, max: 80, step: 1 });
export const WIDTH_PRESETS = Object.freeze({ narrow: 54, medium: 66, wide: 78 });
export const WIDE_SPREAD_MIN_WIDTH = 920;
export const READING_PRESETS = Object.freeze([
  'default',
  'warm-paper',
  'sepia',
  'soft-sage',
  'deep-slate',
  'oled-black',
]);
export const FONT_FAMILIES = Object.freeze([
  'serif',
  'sans',
  'humanist',
  'slab',
  'mono',
  'dyslexic',
]);
export const NOVEL_MODES = Object.freeze(['paged', 'scroll']);

export const DEFAULT_NOVEL_PREFS = Object.freeze({
  preset: 'default',
  fontSize: 18,
  lineHeight: 1.6,
  fontFamily: 'serif',
  measure: 66,
  spread: 1,
  mode: 'paged',
});

function finite(value, fallback = 0) {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

function clamp(value, min, max) {
  return Math.max(min, Math.min(max, value));
}

/** Normalise arbitrary stored/partial prefs into valid bounds. */
export function normalizeNovelPrefs(raw) {
  const source = raw && typeof raw === 'object' ? raw : {};
  const preset = READING_PRESETS.includes(source.preset) ? source.preset : DEFAULT_NOVEL_PREFS.preset;
  const fontSize = clamp(
    Math.round(finite(source.fontSize, DEFAULT_NOVEL_PREFS.fontSize)),
    FONT_SIZE_RANGE.min,
    FONT_SIZE_RANGE.max,
  );
  const rawLine = finite(source.lineHeight, DEFAULT_NOVEL_PREFS.lineHeight);
  const lineHeight = clamp(Math.round(rawLine * 20) / 20, LINE_HEIGHT_RANGE.min, LINE_HEIGHT_RANGE.max);
  const fontFamily = FONT_FAMILIES.includes(source.fontFamily) ? source.fontFamily : DEFAULT_NOVEL_PREFS.fontFamily;
  const legacyMeasure = Object.prototype.hasOwnProperty.call(WIDTH_PRESETS, source.width)
    ? WIDTH_PRESETS[source.width]
    : DEFAULT_NOVEL_PREFS.measure;
  const rawMeasure = source.measure !== undefined && source.measure !== null ? finite(source.measure, legacyMeasure) : legacyMeasure;
  const measure = clamp(Math.round(rawMeasure), MEASURE_RANGE.min, MEASURE_RANGE.max);
  const spread = Number(source.spread) === 2 ? 2 : 1;
  const mode = NOVEL_MODES.includes(source.mode) ? source.mode : DEFAULT_NOVEL_PREFS.mode;
  return { preset, fontSize, lineHeight, fontFamily, measure, spread, mode };
}

/** Load persisted typography prefs (`localStorage`), falling back to defaults. */
export function loadNovelPrefs() {
  try {
    if (typeof localStorage === 'undefined') return { ...DEFAULT_NOVEL_PREFS };
    const raw = localStorage.getItem(NOVEL_PREFS_KEY);
    if (!raw) return { ...DEFAULT_NOVEL_PREFS };
    return normalizeNovelPrefs(JSON.parse(raw));
  } catch {
    return { ...DEFAULT_NOVEL_PREFS };
  }
}

/** Persist typography prefs; returns the normalised object. */
export function saveNovelPrefs(prefs) {
  const next = normalizeNovelPrefs(prefs);
  try {
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem(NOVEL_PREFS_KEY, JSON.stringify(next));
    }
  } catch {
    /* storage may be unavailable (private mode) */
  }
  return next;
}

/**
 * Compute the page box geometry for the current reader viewport, supporting
 * continuous line length (`measure` in ch) and optional 2-column spread on wide
 * viewports.
 */
export function computeNovelGeometry({ viewportWidth, viewportHeight, prefs } = {}) {
  const width = Math.max(240, finite(viewportWidth, 640));
  const height = Math.max(240, finite(viewportHeight, 480));
  const normalized = normalizeNovelPrefs(prefs);
  const compact = width < 600;
  const padX = compact ? 18 : 40;
  const padY = compact ? 16 : 28;
  const availableWidth = Math.max(200, width - padX * 2);
  const availableHeight = Math.max(140, height - padY * 2);
  const columnTarget = Math.round(normalized.measure * normalized.fontSize * 0.56);
  const columns = normalized.mode === 'paged' && normalized.spread === 2 && availableWidth >= WIDE_SPREAD_MIN_WIDTH ? 2 : 1;
  const columnGap = compact ? 28 : 48;
  let colWidth;
  let contentWidth;
  if (columns === 2) {
    const maxPerCol = Math.max(220, Math.floor((availableWidth - columnGap) / 2));
    colWidth = Math.round(Math.max(220, Math.min(maxPerCol, columnTarget)));
    contentWidth = colWidth * 2 + columnGap;
  } else {
    colWidth = Math.round(Math.max(200, Math.min(availableWidth, columnTarget)));
    contentWidth = colWidth;
  }
  const contentHeight = Math.round(availableHeight);
  const colStride = colWidth + columnGap;
  const pageStride = colStride * columns;
  return { contentWidth, contentHeight, colWidth, columnGap, columns, colStride, pageStride };
}

/**
 * Apply geometry + typography to the novel view via CSS custom properties and
 * data attributes (CSSOM only — never inline style attributes in HTML).
 */
export function applyNovelVariables(viewEl, geometry, prefs) {
  if (!viewEl) return;
  const normalized = normalizeNovelPrefs(prefs);
  const style = viewEl.style;
  const contentWidth = Math.round(finite(geometry?.contentWidth, 640));
  const colWidth = Math.round(finite(geometry?.colWidth, contentWidth));
  style.setProperty('--novel-content-width', `${contentWidth}px`);
  style.setProperty('--novel-col-width', `${colWidth}px`);
  style.setProperty('--novel-content-height', `${Math.round(finite(geometry?.contentHeight, 480))}px`);
  style.setProperty('--novel-gap', `${Math.round(finite(geometry?.columnGap, 48))}px`);
  style.setProperty('--novel-font-size', `${normalized.fontSize}px`);
  style.setProperty('--novel-line-height', String(normalized.lineHeight));
  viewEl.dataset.preset = normalized.preset;
  viewEl.dataset.font = normalized.fontFamily;
  viewEl.dataset.measure = String(normalized.measure);
  viewEl.dataset.spread = String(geometry?.columns || 1);
  viewEl.dataset.mode = normalized.mode;
}

/** Fallback page-count formula (mirrors `readerPagesFromTrackWidth`). */
export function pagesFallback({ trackWidth = 0, contentWidth = 0, colWidth = 0, columnGap = 0, columns = 1 } = {}) {
  const width = Math.max(0, finite(colWidth || contentWidth, 0));
  const gap = Math.max(0, finite(columnGap, 0));
  const track = Math.max(0, finite(trackWidth, 0));
  const cols = Math.max(1, Math.round(finite(columns, 1)));
  if (width <= 0 || track <= 0) return 1;
  const stride = width + gap;
  if (stride <= 0) return 1;
  const totalColumns = Math.max(1, Math.round((track + gap) / stride));
  return Math.max(1, Math.ceil(totalColumns / cols));
}

/** Measure the column track's `scrollWidth` and resolve the page count. */
export function measureNovelPages({ content, contentWidth, colWidth, columnGap, columns = 1 } = {}) {
  if (!content) return 1;
  const trackWidth = Math.max(0, finite(content.scrollWidth, 0));
  const cols = Math.max(1, Math.round(finite(columns, 1)));
  const unitWidth = finite(colWidth, 0) || finite(contentWidth, 0);
  if (cols === 1) {
    try {
      const fn = wasm.readerPagesFromTrackWidth;
      if (typeof fn === 'function') {
        const pages = fn({ trackWidth, contentWidth: unitWidth, columnGap });
        if (Number.isFinite(pages) && pages >= 1) return Math.round(pages);
      }
    } catch {
      /* fall back */
    }
  }
  return pagesFallback({ trackWidth, contentWidth, colWidth: unitWidth, columnGap, columns: cols });
}

/** Column-track `translateX` for `page` (WASM helper + pure fallback). */
export function pageTranslateX({ page = 0, pageCount = 0, contentWidth = 0, columnGap = 0, rtl = false } = {}) {
  try {
    const fn = wasm.readerPageTranslateX;
    if (typeof fn === 'function') {
      const value = fn({ page, pageCount, contentWidth, columnGap, rtl });
      if (Number.isFinite(value)) return value === 0 ? 0 : value;
    }
  } catch {
    /* fall back */
  }
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  const clamped = count > 0 ? clamp(Math.floor(finite(page, 0)), 0, count - 1) : 0;
  const stride = Math.max(0, finite(contentWidth, 0)) + Math.max(0, finite(columnGap, 0));
  const offset = clamped * stride;
  const signed = rtl ? offset : -offset;
  return signed === 0 ? 0 : signed;
}

/** Top-level block elements of the rendered chapter (content anchors). */
export function contentBlocks(content) {
  if (!content) return [];
  return Array.from(content.children || []);
}

function strideOf(contentWidth, columnGap) {
  return Math.max(1, finite(contentWidth, 1) + finite(columnGap, 0));
}

function clampBlockIndex(blocks, blockIdx) {
  if (!blocks.length) return 0;
  return clamp(Math.floor(finite(blockIdx, 0)), 0, blocks.length - 1);
}

/** Column-page index that contains the start of block `blockIdx`. */
export function pageForBlock({ content, blockIdx, contentWidth, columnGap, pageCount } = {}) {
  const blocks = contentBlocks(content);
  if (!blocks.length) return 0;
  const block = blocks[clampBlockIndex(blocks, blockIdx)];
  let x = 0;
  try {
    x = block.getBoundingClientRect().left - content.getBoundingClientRect().left;
  } catch {
    x = 0;
  }
  const maxPage = Math.max(0, Math.floor(finite(pageCount, 1)) - 1);
  const page = Math.floor((Math.max(0, x) + 1) / strideOf(contentWidth, columnGap));
  return clamp(page, 0, maxPage);
}

/**
 * The content anchor at the top of page `page`: the last block whose start page
 * is <= `page` (a paragraph spanning pages anchors to itself).
 */
export function firstBlockOnPage({ content, page, contentWidth, columnGap, pageCount } = {}) {
  const blocks = contentBlocks(content);
  if (!blocks.length) return 0;
  const maxPage = Math.max(0, Math.floor(finite(pageCount, 1)) - 1);
  const target = clamp(Math.floor(finite(page, 0)), 0, maxPage);
  const stride = strideOf(contentWidth, columnGap);
  let best = 0;
  let contentLeft = 0;
  try {
    contentLeft = content.getBoundingClientRect().left;
  } catch {
    contentLeft = 0;
  }
  for (let i = 0; i < blocks.length; i += 1) {
    let x = 0;
    try {
      x = blocks[i].getBoundingClientRect().left - contentLeft;
    } catch {
      x = 0;
    }
    const p = clamp(Math.floor((Math.max(0, x) + 1) / stride), 0, maxPage);
    if (p <= target) best = i;
    else break;
  }
  return best;
}

/**
 * The content anchor at the top of the scroll viewport (scroll mode): first
 * block whose bottom edge is below the viewport top.
 */
export function firstBlockAtScroll({ content, scroller } = {}) {
  const blocks = contentBlocks(content);
  if (!blocks.length) return 0;
  let scrollerTop = 0;
  let scrollTop = 0;
  try {
    scrollerTop = scroller.getBoundingClientRect().top;
    scrollTop = Math.max(0, scroller.scrollTop || 0);
  } catch {
    return 0;
  }
  for (let i = 0; i < blocks.length; i += 1) {
    let rect;
    try {
      rect = blocks[i].getBoundingClientRect();
    } catch {
      rect = null;
    }
    if (!rect) continue;
    const top = rect.top - scrollerTop + scrollTop;
    if (top + rect.height > scrollTop + 2) return i;
  }
  return blocks.length - 1;
}

/** Scroll (scroll mode) so the block's top edge sits near the viewport top. */
export function scrollToBlock({ content, scroller, blockIdx, offset = 8 } = {}) {
  const blocks = contentBlocks(content);
  if (!blocks.length || !scroller) return;
  const block = blocks[clampBlockIndex(blocks, blockIdx)];
  let top = 0;
  try {
    const blockTop = block.getBoundingClientRect().top;
    const scrollerRect = scroller.getBoundingClientRect();
    top = blockTop - scrollerRect.top + scroller.scrollTop;
  } catch {
    top = 0;
  }
  const target = Math.max(0, top - Math.max(0, offset));
  try {
    scroller.scrollTop = target;
  } catch {
    /* ignore */
  }
}

/** Short plain-text excerpt of a block (for bookmark labels). */
export function blockExcerpt({ content, blockIdx, maxChars = 60 } = {}) {
  const blocks = contentBlocks(content);
  if (!blocks.length) return '';
  const block = blocks[clampBlockIndex(blocks, blockIdx)];
  let text = '';
  try {
    text = String(block.textContent || '').replace(/\s+/g, ' ').trim();
  } catch {
    text = '';
  }
  if (text.length <= maxChars) return text;
  return `${text.slice(0, Math.max(0, maxChars - 1)).trimEnd()}…`;
}

// --- Exact DOM Range character-level anchor sampling & restoration ----------

function utf8Length(codePoint) {
  if (codePoint < 0x80) return 1;
  if (codePoint < 0x800) return 2;
  if (codePoint < 0x10000) return 3;
  return 4;
}

export function utf16UnitToUtf8Byte(text, unitOffset) {
  if (!(unitOffset > 0) || !text) return 0;
  let bytes = 0;
  let units = 0;
  for (const ch of text) {
    if (units >= unitOffset) break;
    bytes += utf8Length(ch.codePointAt(0));
    units += ch.length;
  }
  return bytes;
}

export function utf8ByteToUnit(text, byteOffset) {
  if (!(byteOffset > 0) || !text) return 0;
  let bytes = 0;
  let units = 0;
  for (const ch of text) {
    if (bytes >= byteOffset) break;
    bytes += utf8Length(ch.codePointAt(0));
    units += ch.length;
  }
  return units;
}

export function rangeBetween(node, fromUnit, toUnit) {
  if (!node || typeof document === 'undefined' || typeof document.createTreeWalker !== 'function') return null;
  const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  let consumed = 0;
  let started = false;
  let cursor = walker.nextNode();
  while (cursor) {
    const length = cursor.data.length;
    if (!started && fromUnit <= consumed + length) {
      range.setStart(cursor, Math.max(0, fromUnit - consumed));
      started = true;
    }
    if (started && toUnit <= consumed + length) {
      range.setEnd(cursor, Math.max(0, toUnit - consumed));
      return range;
    }
    consumed += length;
    cursor = walker.nextNode();
  }
  if (started) range.setEnd(node, node.childNodes.length);
  else {
    range.selectNodeContents(node);
    range.collapse(false);
  }
  return range;
}

function charRectAt(node, unit, length) {
  try {
    const end = Math.min(length, unit + 1);
    const range = rangeBetween(node, unit, end);
    if (!range) return null;
    const rects = range.getClientRects();
    for (const rect of rects) {
      if (rect.width > 0 || rect.height > 0) return rect;
    }
    const box = range.getBoundingClientRect();
    return box.width > 0 || box.height > 0 ? box : null;
  } catch {
    return null;
  }
}

function findFirstVisibleUnit(node, length, isVisible) {
  let lo = 0;
  let hi = length;
  let found = null;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    const rect = charRectAt(node, mid, length);
    if (rect && isVisible(rect)) {
      found = mid;
      hi = mid;
    } else {
      lo = mid + 1;
    }
  }
  return found;
}

function readingLineOffset(scroller) {
  const height = finite(scroller?.clientHeight, 600);
  return Math.round(clamp(height * 0.08, 12, 72));
}

/**
 * Sample the exact first visible `{ blockIdx, charOffset }` inside the active
 * reading viewport using binary search over DOM `Range` character rects.
 */
export function sampleVisibleAnchor({ mode = 'paged', viewport, scroller, content } = {}) {
  const blocks = contentBlocks(content);
  if (!blocks.length) return { blockIdx: 0, charOffset: 0 };

  if (mode === 'scroll') {
    if (!scroller || typeof scroller.getBoundingClientRect !== 'function') {
      return { blockIdx: firstBlockAtScroll({ content, scroller }), charOffset: 0 };
    }
    const scrollerRect = scroller.getBoundingClientRect();
    const targetY = scrollerRect.top + readingLineOffset(scroller);
    let lo = 0;
    let hi = blocks.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const rect = blocks[mid]?.getBoundingClientRect?.();
      if (rect && rect.bottom > targetY) hi = mid;
      else lo = mid + 1;
    }
    for (let i = Math.max(0, lo - 1); i < blocks.length; i += 1) {
      const node = blocks[i];
      const rect = node?.getBoundingClientRect?.();
      if (!rect || (!(rect.width > 0) && !(rect.height > 0)) || rect.bottom <= targetY) continue;
      if (rect.top >= targetY - 2) return { blockIdx: i, charOffset: 0 };
      const text = String(node.textContent || '');
      if (text.length > 0) {
        const unit = findFirstVisibleUnit(node, text.length, (r) => r.bottom > targetY);
        if (unit !== null) return { blockIdx: i, charOffset: utf16UnitToUtf8Byte(text, unit) };
      }
      return { blockIdx: i, charOffset: 0 };
    }
    return { blockIdx: blocks.length - 1, charOffset: 0 };
  }

  if (!viewport || typeof viewport.getBoundingClientRect !== 'function') return { blockIdx: 0, charOffset: 0 };
  const clipRect = viewport.getBoundingClientRect();
  if (!(clipRect.width > 0) || !(clipRect.height > 0)) return { blockIdx: 0, charOffset: 0 };
  const leftBound = clipRect.left + 2;
  const rightBound = clipRect.right - 2;
  const topBound = clipRect.top + 2;

  let lo = 0;
  let hi = blocks.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    const rect = blocks[mid]?.getBoundingClientRect?.();
    if (rect && rect.right > leftBound) hi = mid;
    else lo = mid + 1;
  }
  for (let i = Math.max(0, lo - 1); i < blocks.length; i += 1) {
    const node = blocks[i];
    const rect = node?.getBoundingClientRect?.();
    if (!rect || (!(rect.width > 0) && !(rect.height > 0)) || rect.right <= leftBound) continue;
    if (rect.left >= rightBound) return { blockIdx: Math.max(0, i - 1), charOffset: 0 };
    if (rect.left >= leftBound - 4 && rect.top >= topBound - 4) return { blockIdx: i, charOffset: 0 };
    const text = String(node.textContent || '');
    if (text.length > 0) {
      const unit = findFirstVisibleUnit(
        node,
        text.length,
        (r) => r.right > leftBound && r.left < rightBound && r.bottom > topBound,
      );
      if (unit !== null) return { blockIdx: i, charOffset: utf16UnitToUtf8Byte(text, unit) };
    }
    return { blockIdx: i, charOffset: 0 };
  }
  return { blockIdx: blocks.length - 1, charOffset: 0 };
}

/**
 * Resolve a saved `{ blockIdx, charOffset }` anchor back to the exact page
 * index (paged mode, transform-invariant) or `scrollTop` (scroll mode).
 */
export function locateAnchorPosition({
  mode = 'paged',
  content,
  scroller,
  blockIdx = 0,
  charOffset = 0,
  pageStride = 648,
  pageCount = 1,
} = {}) {
  const blocks = contentBlocks(content);
  if (!blocks.length) return mode === 'scroll' ? { scrollTop: 0 } : { page: 0 };
  const clampedIdx = clampBlockIndex(blocks, blockIdx);
  const node = blocks[clampedIdx];
  let rect = null;
  if (node) {
    const text = String(node.textContent || '');
    if (text.length > 0 && finite(charOffset, 0) > 0) {
      const unit = utf8ByteToUnit(text, finite(charOffset, 0));
      rect = charRectAt(node, unit, text.length);
    }
    if (!rect && typeof node.getBoundingClientRect === 'function') {
      const box = node.getBoundingClientRect();
      if (box && (box.width > 0 || box.height > 0)) rect = box;
    }
  }
  if (mode === 'scroll') {
    if (!scroller || !rect) return { scrollTop: 0 };
    const scrollerRect = scroller.getBoundingClientRect();
    const offset = readingLineOffset(scroller);
    return { scrollTop: Math.max(0, Math.round((scroller.scrollTop || 0) + (rect.top - scrollerRect.top) - offset)) };
  }
  const contentRect = content?.getBoundingClientRect?.();
  const maxPage = Math.max(0, Math.floor(finite(pageCount, 1)) - 1);
  const stride = Math.max(1, finite(pageStride, 648));
  if (!rect || !contentRect) return { page: 0 };
  const contentX = Math.max(0, rect.left - contentRect.left);
  return { page: clamp(Math.floor((contentX + 2) / stride), 0, maxPage) };
}
