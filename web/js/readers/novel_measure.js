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
export const WIDTH_PRESETS = Object.freeze({ narrow: 520, medium: 640, wide: 800 });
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
  width: 'medium',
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
  const width = Object.prototype.hasOwnProperty.call(WIDTH_PRESETS, source.width)
    ? source.width
    : DEFAULT_NOVEL_PREFS.width;
  const mode = NOVEL_MODES.includes(source.mode) ? source.mode : DEFAULT_NOVEL_PREFS.mode;
  return { preset, fontSize, lineHeight, fontFamily, width, mode };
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
 * Compute the page box geometry for the current reader viewport.
 * @returns {{ contentWidth: number, contentHeight: number, columnGap: number }}
 */
export function computeNovelGeometry({ viewportWidth, viewportHeight, prefs } = {}) {
  const width = Math.max(240, finite(viewportWidth, 640));
  const height = Math.max(240, finite(viewportHeight, 480));
  const normalized = normalizeNovelPrefs(prefs);
  const compact = width < 600;
  const padX = compact ? 18 : 40;
  const padY = compact ? 12 : 24;
  const availableWidth = Math.max(200, width - padX * 2);
  const availableHeight = Math.max(140, height - padY * 2);
  const target = WIDTH_PRESETS[normalized.width] || WIDTH_PRESETS.medium;
  const contentWidth = Math.round(Math.max(200, Math.min(availableWidth, target)));
  const contentHeight = Math.round(availableHeight);
  const columnGap = compact ? 28 : Math.round(clamp(contentWidth * 0.075, 32, 64));
  return { contentWidth, contentHeight, columnGap };
}

/**
 * Apply geometry + typography to the novel view via CSS custom properties and
 * data attributes (CSSOM only — never inline style attributes in HTML).
 */
export function applyNovelVariables(viewEl, geometry, prefs) {
  if (!viewEl) return;
  const normalized = normalizeNovelPrefs(prefs);
  const style = viewEl.style;
  style.setProperty('--novel-content-width', `${Math.round(finite(geometry?.contentWidth, 640))}px`);
  style.setProperty('--novel-content-height', `${Math.round(finite(geometry?.contentHeight, 480))}px`);
  style.setProperty('--novel-gap', `${Math.round(finite(geometry?.columnGap, 40))}px`);
  style.setProperty('--novel-font-size', `${normalized.fontSize}px`);
  style.setProperty('--novel-line-height', String(normalized.lineHeight));
  viewEl.dataset.preset = normalized.preset;
  viewEl.dataset.font = normalized.fontFamily;
  viewEl.dataset.width = normalized.width;
  viewEl.dataset.mode = normalized.mode;
}

/** Fallback page-count formula (mirrors `readerPagesFromTrackWidth`). */
export function pagesFallback({ trackWidth = 0, contentWidth = 0, columnGap = 0 } = {}) {
  const width = Math.max(0, finite(contentWidth, 0));
  const gap = Math.max(0, finite(columnGap, 0));
  const track = Math.max(0, finite(trackWidth, 0));
  if (width <= 0 || track <= 0) return 1;
  const stride = width + gap;
  if (stride <= 0) return 1;
  return Math.max(1, Math.round((track + gap) / stride));
}

/** Measure the column track's `scrollWidth` and resolve the page count. */
export function measureNovelPages({ content, contentWidth, columnGap } = {}) {
  if (!content) return 1;
  const trackWidth = Math.max(0, finite(content.scrollWidth, 0));
  try {
    const fn = wasm.readerPagesFromTrackWidth;
    if (typeof fn === 'function') {
      const pages = fn({ trackWidth, contentWidth, columnGap });
      if (Number.isFinite(pages) && pages >= 1) return Math.round(pages);
    }
  } catch {
    /* fall back */
  }
  return pagesFallback({ trackWidth, contentWidth, columnGap });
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
