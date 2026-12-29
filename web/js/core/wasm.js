// Vundabar — vundabar-wasm loader + pure-JS math fallbacks (contract §4).
// The WASM package is served same-origin at /wasm/vundabar_wasm.js. Every
// grid/reader helper works synchronously with identical pure-JS math before
// WASM is ready (or if it fails to load); theme helpers need WASM and return
// null when unavailable. No DOM access at import time.

const WASM_URL = '/wasm/vundabar_wasm.js';
const MAX_EXTENT = 10_000_000;
const MAX_PER_PAGE_FACTOR = 100_000;
const U32_MAX = 0xffffffff;
const DEFAULT_FONT_SIZE = 16;
const DEFAULT_LINE_HEIGHT = 1.5;
const DEFAULT_AVG_CHAR_WIDTH_EM = 0.5;
const DEFAULT_MIN_ZOOM = 1;
const DEFAULT_MAX_ZOOM = 5;

let mod = null;
let loadPromise = null;

/** Load + initialize the WASM package once. Resolves module or null (never rejects). */
export async function loadWasm() {
  if (mod) return mod;
  if (loadPromise) return loadPromise;
  loadPromise = (async () => {
    try {
      const imported = await import(WASM_URL);
      const init = imported && (imported.default || imported.__wbg_init);
      if (typeof init === 'function') await init();
      if (!imported || typeof imported.grid_window !== 'function') return null;
      mod = imported;
      return mod;
    } catch (err) {
      console.warn('[vundabar] WASM unavailable; using pure-JS fallbacks.', err && err.message ? err.message : err);
      return null;
    } finally {
      loadPromise = null;
    }
  })();
  return loadPromise;
}

/** Alias of loadWasm: resolves null if WASM cannot be loaded. */
export async function loadWasmSafe() {
  return loadWasm();
}

/** True once the WASM module is initialized. */
export function isWasmReady() {
  return mod !== null;
}

/* ------------------------------------------------------------------ */
/* Sanitizers (mirror the Rust helpers' policy)                        */
/* ------------------------------------------------------------------ */
function finiteNumber(value, fallback = 0) {
  const n = typeof value === 'number' ? value : Number(value);
  return Number.isFinite(n) ? n : fallback;
}

function extent(value) {
  const n = typeof value === 'number' ? value : Number(value);
  return Number.isFinite(n) && n > 0 ? Math.min(n, MAX_EXTENT) : 0;
}

function positive(value, fallback) {
  const n = typeof value === 'number' ? value : Number(value);
  return Number.isFinite(n) && n > 0 ? Math.min(n, MAX_EXTENT) : fallback;
}

function finiteNonNegative(value) {
  const n = typeof value === 'number' ? value : Number(value);
  return Number.isFinite(n) ? Math.min(Math.max(n, 0), 1e13) : 0;
}

function toU32(value) {
  const n = typeof value === 'number' ? value : Number(value);
  if (!Number.isFinite(n) || n <= 0) return 0;
  return Math.min(Math.trunc(n), U32_MAX);
}

function toPositiveInt(value, fallback = 1) {
  const n = typeof value === 'number' ? value : Number(value);
  if (!Number.isFinite(n) || n <= 0) return fallback;
  return Math.min(Math.trunc(n), U32_MAX);
}

const EMPTY_F64 = new Float64Array(0);

function toFloat64Array(pageHeights) {
  if (!pageHeights) return EMPTY_F64;
  if (pageHeights instanceof Float64Array) return pageHeights;
  try {
    return Float64Array.from(pageHeights, (item) => finiteNumber(item, 0));
  } catch {
    return EMPTY_F64;
  }
}

function clampNumber(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

/* ------------------------------------------------------------------ */
/* Theme helpers (async; null when WASM is unavailable)                */
/* ------------------------------------------------------------------ */
/** PaletteScheme object for a seed, or null when WASM is unavailable. */
export async function themeForSeed(seed) {
  const m = mod || (await loadWasm());
  if (!m) return null;
  try {
    const raw = m.theme_for_seed(toU32(seed));
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === 'object' ? parsed : null;
  } catch {
    return null;
  }
}

/** `{ dark: { '--md-sys-color-*': '#hex' }, light: {...} }` for a seed, or null. */
export async function paletteCssVars(seed) {
  const m = mod || (await loadWasm());
  if (!m) return null;
  try {
    const raw = m.palette_css_vars(toU32(seed));
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === 'object' ? parsed : null;
  } catch {
    return null;
  }
}

/* ------------------------------------------------------------------ */
/* Virtual grid math                                                   */
/* ------------------------------------------------------------------ */
/** Responsive column count clamped to 2..=6. */
export function columnsForWidth(width, minItemWidth = 180, maxColumns = 6) {
  const w = Number.isFinite(width) ? Math.min(Math.max(width, 0), MAX_EXTENT) : 0;
  const minW = Number.isFinite(minItemWidth) && minItemWidth > 0 ? Math.min(minItemWidth, MAX_EXTENT) : 1;
  const rawMax = Number.isFinite(maxColumns) ? Math.trunc(maxColumns) : 6;
  const maxCols = Math.min(6, Math.max(2, rawMax));
  if (mod) {
    try {
      const n = mod.grid_columns_for_width(w, minW, maxCols);
      if (Number.isFinite(n)) return Math.min(maxCols, Math.max(2, Math.trunc(n)));
    } catch {
      /* fall through */
    }
  }
  const fit = Math.floor(w / minW);
  return Math.min(maxCols, Math.max(2, fit));
}

/**
 * Render window for a virtualized grid. Returns
 * `{ startIndex, endIndex, topOffset, totalHeight }` (endIndex exclusive).
 */
export function computeGridWindow({
  scrollTop = 0,
  count = 0,
  columns = 1,
  itemHeight = 0,
  gap = 0,
  viewportHeight = 0,
  overscan = 2,
} = {}) {
  const cols = toPositiveInt(columns, 1);
  const itemCount = toU32(count);
  const itemH = extent(itemHeight);
  const gapPx = extent(gap);
  const viewport = extent(viewportHeight);
  const over = Math.min(64, Math.max(0, Math.trunc(finiteNumber(overscan, 2))));
  const scrollArg = typeof scrollTop === 'number' ? scrollTop : Number(scrollTop);

  if (mod) {
    try {
      const raw = mod.grid_window(scrollArg, itemCount, cols, itemH, gapPx, viewport, over);
      const parsed = JSON.parse(raw);
      if (parsed && Number.isFinite(parsed.startIndex) && Number.isFinite(parsed.endIndex)) {
        return {
          startIndex: parsed.startIndex,
          endIndex: parsed.endIndex,
          topOffset: parsed.topOffset,
          totalHeight: parsed.totalHeight,
        };
      }
    } catch {
      /* fall through */
    }
  }

  const rows = Math.ceil(itemCount / cols);
  let totalHeight = rows * itemH + Math.max(0, rows - 1) * gapPx;
  if (!Number.isFinite(totalHeight)) totalHeight = 0;
  totalHeight = Math.max(0, totalHeight);
  const stride = itemH + gapPx;
  if (rows === 0 || stride <= 0 || !Number.isFinite(stride)) {
    return { startIndex: 0, endIndex: 0, topOffset: 0, totalHeight };
  }
  const maxScroll = Math.max(0, totalHeight - viewport);
  let scroll;
  if (Number.isFinite(scrollArg)) scroll = clampNumber(scrollArg, 0, maxScroll);
  else if (scrollArg === Infinity) scroll = maxScroll;
  else scroll = 0;
  const lastRow = rows - 1;
  const firstVisibleRow = Math.min(Math.floor(scroll / stride), lastRow);
  let lastVisibleRow;
  if (viewport <= 0) {
    lastVisibleRow = firstVisibleRow;
  } else {
    const bottom = scroll + viewport;
    const raw = Math.floor(bottom / stride);
    const adjusted = raw > 0 && raw * stride >= bottom ? raw - 1 : raw;
    lastVisibleRow = Math.min(lastRow, Math.max(firstVisibleRow, Math.max(0, adjusted)));
  }
  const startRow = Math.max(0, firstVisibleRow - over);
  const endRow = Math.min(rows, lastVisibleRow + 1 + over);
  return {
    startIndex: Math.min(itemCount, startRow * cols),
    endIndex: Math.min(itemCount, endRow * cols),
    topOffset: startRow * stride,
    totalHeight,
  };
}

/**
 * Logical item index at content-space `(x, y)`, or null when outside the grid
 * / past `count`.
 */
export function indexAtPoint({ x = 0, y = 0, columns = 1, itemWidth = 0, itemHeight = 0, gap = 0, count = 0 } = {}) {
  const px = finiteNumber(x, NaN);
  const py = finiteNumber(y, NaN);
  const cols = toPositiveInt(columns, 1);
  const itemW = extent(itemWidth);
  const itemH = extent(itemHeight);
  const gapPx = extent(gap);
  const itemCount = toU32(count);
  const xArg = typeof x === 'number' ? x : Number(x);
  const yArg = typeof y === 'number' ? y : Number(y);
  if (mod) {
    try {
      const idx = mod.grid_index_at_point(xArg, yArg, cols, itemW, itemH, gapPx, itemCount);
      if (idx === undefined || idx === null) return null;
      return Number.isFinite(idx) ? idx : null;
    } catch {
      /* fall through */
    }
  }
  if (!Number.isFinite(px) || !Number.isFinite(py) || px < 0 || py < 0) return null;
  if (itemW <= 0 || itemH <= 0) return null;
  const colF = Math.floor(px / (itemW + gapPx));
  const rowF = Math.floor(py / (itemH + gapPx));
  if (!Number.isFinite(colF) || colF < 0 || colF >= cols) return null;
  if (!Number.isFinite(rowF) || rowF < 0) return null;
  const index = rowF * cols + colF;
  if (index >= itemCount) return null;
  return index;
}

/* ------------------------------------------------------------------ */
/* Reader geometry                                                     */
/* ------------------------------------------------------------------ */
function clampPage(page, pageCount) {
  const pc = toU32(pageCount);
  if (pc === 0) return 0;
  return Math.min(toU32(page), pc - 1);
}

/** Clamp a page index into `0..page_count` (empty book -> 0). */
export function readerClampPage(page, pageCount) {
  return clampPage(page, pageCount);
}

/** Column-track translateX (CSS px) for a reflowable reader page. */
export function readerPageTranslateX({ page = 0, pageCount = 0, contentWidth = 0, columnGap = 0, rtl = false } = {}) {
  const p = toU32(page);
  const pc = toU32(pageCount);
  if (mod) {
    try {
      const n = mod.reader_page_translate_x(p, pc, finiteNumber(contentWidth, 0), finiteNumber(columnGap, 0), Boolean(rtl));
      if (Number.isFinite(n)) return n === 0 ? 0 : n;
    } catch {
      /* fall through */
    }
  }
  const stride = extent(contentWidth) + extent(columnGap);
  const current = clampPage(p, pc);
  const offset = current * stride;
  const signed = rtl ? offset : -offset;
  return signed === 0 ? 0 : signed;
}

/** Dual-page spread slots `{ left, right }` (page indices or null). */
export function readerSpread({ page = 0, pageCount = 0, rtl = false, coverSingle = true } = {}) {
  const p = toU32(page);
  const pc = toU32(pageCount);
  if (mod) {
    try {
      const raw = mod.reader_spread_json(p, pc, Boolean(rtl), Boolean(coverSingle));
      const parsed = JSON.parse(raw);
      if (parsed && typeof parsed === 'object') {
        return {
          left: parsed.left === null || parsed.left === undefined ? null : parsed.left,
          right: parsed.right === null || parsed.right === undefined ? null : parsed.right,
        };
      }
    } catch {
      /* fall through */
    }
  }
  if (pc === 0) return { left: null, right: null };
  const current = clampPage(p, pc);
  let base;
  let second;
  if (coverSingle) {
    base = current === 0 ? 0 : 1 + Math.floor((current - 1) / 2) * 2;
    second = base === 0 ? null : base + 1 < pc ? base + 1 : null;
  } else {
    base = Math.floor(current / 2) * 2;
    second = base + 1 < pc ? base + 1 : null;
  }
  return rtl ? { left: second, right: base } : { left: base, right: second };
}

/** CSS contain/cover scale for a fixed page in a viewport (degenerate -> 1). */
export function readerFitScale({ mediaWidth = 0, mediaHeight = 0, viewportWidth = 0, viewportHeight = 0, cover = false } = {}) {
  if (mod) {
    try {
      const n = mod.reader_fit_scale(
        finiteNumber(mediaWidth, 0),
        finiteNumber(mediaHeight, 0),
        finiteNumber(viewportWidth, 0),
        finiteNumber(viewportHeight, 0),
        Boolean(cover),
      );
      if (Number.isFinite(n) && n > 0) return n;
    } catch {
      /* fall through */
    }
  }
  const mw = extent(mediaWidth);
  const mh = extent(mediaHeight);
  const vw = extent(viewportWidth);
  const vh = extent(viewportHeight);
  if (mw <= 0 || mh <= 0 || vw <= 0 || vh <= 0) return 1;
  const sx = vw / mw;
  const sy = vh / mh;
  const scale = cover ? Math.max(sx, sy) : Math.min(sx, sy);
  return Number.isFinite(scale) && scale > 0 ? scale : 1;
}

/** Clamp an absolute zoom factor into `[minZoom, maxZoom]` (defaults 1..5). */
export function readerClampZoom(zoom, minZoom = DEFAULT_MIN_ZOOM, maxZoom = DEFAULT_MAX_ZOOM) {
  if (mod) {
    try {
      const n = mod.reader_clamp_zoom(finiteNumber(zoom, NaN), finiteNumber(minZoom, NaN), finiteNumber(maxZoom, NaN));
      if (Number.isFinite(n)) return n;
    } catch {
      /* fall through */
    }
  }
  const min = Number.isFinite(minZoom) && minZoom > 0 ? Math.min(minZoom, MAX_EXTENT) : DEFAULT_MIN_ZOOM;
  let max = Number.isFinite(maxZoom) && maxZoom > 0 ? Math.min(maxZoom, MAX_EXTENT) : min;
  max = Math.max(max, min);
  return Number.isFinite(zoom) ? clampNumber(zoom, min, max) : min;
}

/** Pre-measurement page-count estimate for a reflowable chapter (>= 1). */
export function readerPageCountEstimate({
  totalChars = 0,
  contentWidth = 0,
  contentHeight = 0,
  fontSize = DEFAULT_FONT_SIZE,
  lineHeight = DEFAULT_LINE_HEIGHT,
  avgCharWidthEm = DEFAULT_AVG_CHAR_WIDTH_EM,
} = {}) {
  const total = toU32(totalChars);
  const rawWidth = typeof contentWidth === 'number' ? contentWidth : Number(contentWidth);
  const rawHeight = typeof contentHeight === 'number' ? contentHeight : Number(contentHeight);
  const rawFont = typeof fontSize === 'number' ? fontSize : Number(fontSize);
  const rawLine = typeof lineHeight === 'number' ? lineHeight : Number(lineHeight);
  const rawAvg = typeof avgCharWidthEm === 'number' ? avgCharWidthEm : Number(avgCharWidthEm);
  if (mod) {
    try {
      const n = mod.reader_page_count_estimate(total, rawWidth, rawHeight, rawFont, rawLine, rawAvg);
      if (Number.isFinite(n) && n >= 1) return n;
    } catch {
      /* fall through */
    }
  }
  const font = positive(rawFont, DEFAULT_FONT_SIZE);
  const line = positive(rawLine, DEFAULT_LINE_HEIGHT);
  const avg = clampNumber(positive(rawAvg, DEFAULT_AVG_CHAR_WIDTH_EM), 0.05, 4);
  const width = extent(rawWidth);
  const height = extent(rawHeight);
  let charsPerLine = Math.floor(width / (font * avg));
  if (!Number.isFinite(charsPerLine)) charsPerLine = MAX_PER_PAGE_FACTOR;
  charsPerLine = clampNumber(charsPerLine, 1, MAX_PER_PAGE_FACTOR);
  let linesPerPage = Math.floor(height / (font * line));
  if (!Number.isFinite(linesPerPage)) linesPerPage = MAX_PER_PAGE_FACTOR;
  linesPerPage = clampNumber(linesPerPage, 1, MAX_PER_PAGE_FACTOR);
  const charsPerPage = Math.max(1, charsPerLine * linesPerPage);
  if (total === 0) return 1;
  const pages = Math.ceil(total / charsPerPage);
  return Math.min(pages, U32_MAX);
}

/** Authoritative page count from a measured multi-column track width. */
export function readerPagesFromTrackWidth({ trackWidth = 0, contentWidth = 0, columnGap = 0 } = {}) {
  const tw = typeof trackWidth === 'number' ? trackWidth : Number(trackWidth);
  const rawWidth = typeof contentWidth === 'number' ? contentWidth : Number(contentWidth);
  const rawGap = typeof columnGap === 'number' ? columnGap : Number(columnGap);
  if (mod) {
    try {
      const n = mod.reader_pages_from_track_width(tw, rawWidth, rawGap);
      if (Number.isFinite(n) && n >= 1) return n;
    } catch {
      /* fall through */
    }
  }
  const width = extent(rawWidth);
  if (width <= 0 || !Number.isFinite(tw) || tw <= 0) return 1;
  const gap = extent(rawGap);
  const stride = width + gap;
  if (stride <= 0) return 1;
  const pages = Math.round((Math.min(tw, MAX_EXTENT * 1_000_000) + gap) / stride);
  if (!Number.isFinite(pages) || pages < 1) return 1;
  if (pages >= U32_MAX) return U32_MAX;
  return Math.trunc(pages);
}

/** Total height of a continuous webtoon strip. */
export function readerWebtoonTotalHeight(pageHeights = [], gap = 0) {
  const heights = toFloat64Array(pageHeights);
  const gapPx = extent(gap);
  if (mod) {
    try {
      const n = mod.reader_webtoon_total_height(heights, finiteNumber(gap, 0));
      if (Number.isFinite(n)) return n;
    } catch {
      /* fall through */
    }
  }
  let total = 0;
  for (let index = 0; index < heights.length; index += 1) {
    if (index > 0) total += gapPx;
    total += extent(heights[index]);
  }
  return Number.isFinite(total) ? total : 0;
}

/** Index of the webtoon page at the viewport's vertical centre. */
export function readerWebtoonPageAtScroll({ scrollTop = 0, viewportHeight = 0, pageHeights = [], gap = 0 } = {}) {
  const heights = toFloat64Array(pageHeights);
  const scrollArg = typeof scrollTop === 'number' ? scrollTop : Number(scrollTop);
  const viewportArg = typeof viewportHeight === 'number' ? viewportHeight : Number(viewportHeight);
  if (mod) {
    try {
      const n = mod.reader_webtoon_page_at_scroll(scrollArg, viewportArg, heights, finiteNumber(gap, 0));
      if (Number.isFinite(n)) return n;
    } catch {
      /* fall through */
    }
  }
  if (heights.length === 0) return 0;
  const gapPx = extent(gap);
  const scroll = finiteNonNegative(scrollArg);
  const viewport = extent(viewportArg);
  const focus = scroll + viewport * 0.5;
  let offset = 0;
  for (let index = 0; index < heights.length; index += 1) {
    const end = offset + extent(heights[index]);
    if (focus < end) return index;
    offset = end + gapPx;
  }
  return heights.length - 1;
}

/** Scroll offset of a webtoon page's top edge (not clamped to max scroll). */
export function readerWebtoonScrollForPage({ page = 0, pageHeights = [], gap = 0 } = {}) {
  const heights = toFloat64Array(pageHeights);
  const p = toU32(page);
  if (mod) {
    try {
      const n = mod.reader_webtoon_scroll_for_page(p, heights, finiteNumber(gap, 0));
      if (Number.isFinite(n)) return n;
    } catch {
      /* fall through */
    }
  }
  if (heights.length === 0) return 0;
  const gapPx = extent(gap);
  const index = Math.min(p, heights.length - 1);
  let offset = 0;
  for (let i = 0; i < index; i += 1) {
    offset += extent(heights[i]) + gapPx;
  }
  return Number.isFinite(offset) ? Math.max(0, offset) : 0;
}

/** Fraction (0..1) of the webtoon scrollable range travelled. */
export function readerWebtoonProgress({ scrollTop = 0, viewportHeight = 0, totalHeight = 0 } = {}) {
  const rawScroll = typeof scrollTop === 'number' ? scrollTop : Number(scrollTop);
  if (mod) {
    try {
      const n = mod.reader_webtoon_progress(rawScroll, finiteNumber(viewportHeight, 0), finiteNumber(totalHeight, 0));
      if (Number.isFinite(n)) return clampNumber(n, 0, 1);
    } catch {
      /* fall through */
    }
  }
  const total = extent(totalHeight);
  const viewport = extent(viewportHeight);
  const maxScroll = total - viewport;
  if (maxScroll <= 0) return 0;
  const scroll = finiteNonNegative(rawScroll);
  return clampNumber(scroll / maxScroll, 0, 1);
}

export default {
  loadWasm,
  loadWasmSafe,
  isWasmReady,
  themeForSeed,
  paletteCssVars,
  columnsForWidth,
  computeGridWindow,
  indexAtPoint,
  readerPageTranslateX,
  readerSpread,
  readerFitScale,
  readerClampZoom,
  readerPageCountEstimate,
  readerPagesFromTrackWidth,
  readerWebtoonTotalHeight,
  readerWebtoonPageAtScroll,
  readerWebtoonScrollForPage,
  readerWebtoonProgress,
};
