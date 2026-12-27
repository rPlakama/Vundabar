// Vundabar Reflowable Novel Reader — page turn & scroll mechanics.
//
// Paged mode translates the native CSS multi-column track with CSSOM
// (`transform: translateX(...)`); the column layout itself is never
// re-computed on page turns. Scroll mode maps the scrubber to the scroll
// range. Both helpers are DOM-thin and shared by the novel engine.

import { pageTranslateX } from './novel_measure.js';

function finite(value, fallback = 0) {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

export function clamp01(value) {
  const n = finite(value, 0);
  return Math.max(0, Math.min(1, n));
}

/**
 * Translate the column track so `page` is in view.
 * LTR → negative translateX; RTL → positive. Returns the applied px value.
 */
export function applyPageTransform({
  content,
  page = 0,
  pageCount = 0,
  contentWidth = 0,
  columnGap = 0,
  pageStride = 0,
  rtl = false,
  instant = false,
} = {}) {
  if (!content) return 0;
  let x;
  if (finite(pageStride, 0) > 0) {
    const count = Math.max(0, Math.floor(finite(pageCount, 0)));
    const clamped = count > 0 ? Math.max(0, Math.min(count - 1, Math.floor(finite(page, 0)))) : 0;
    const offset = clamped * finite(pageStride, 0);
    x = rtl ? offset : -offset;
    if (x === 0) x = 0;
  } else {
    x = pageTranslateX({ page, pageCount, contentWidth, columnGap, rtl });
  }
  try {
    if (instant && content.classList) content.classList.add('is-instant');
    content.style.transform = `translate3d(${x}px, 0, 0)`;
    content.style.setProperty('--novel-translate-x', `${x}px`);
    if (instant && content.classList) {
      void content.offsetWidth;
      content.classList.remove('is-instant');
    }
  } catch {
    /* layout still valid without transform */
  }
  return x;
}

/** Remove the column-track transform (scroll mode / before measuring). */
export function clearPageTransform(content) {
  if (!content) return;
  try {
    content.style.transform = '';
    content.style.removeProperty('--novel-translate-x');
  } catch {
    /* ignore */
  }
}

/** Scroll range snapshot for the scroll-mode scroller. */
export function measureScroll({ scroller } = {}) {
  if (!scroller) {
    return { scrollTop: 0, maxScroll: 0, progress: 0, atTop: true, atBottom: true, viewportHeight: 1 };
  }
  const scrollTop = Math.max(0, finite(scroller.scrollTop, 0));
  const viewportHeight = Math.max(1, finite(scroller.clientHeight, 1));
  const scrollHeight = Math.max(0, finite(scroller.scrollHeight, 0));
  const maxScroll = Math.max(0, scrollHeight - viewportHeight);
  const progress = maxScroll <= 0 ? 0 : clamp01(scrollTop / maxScroll);
  return {
    scrollTop,
    maxScroll,
    progress,
    atTop: scrollTop <= 2,
    atBottom: maxScroll <= 2 || scrollTop >= maxScroll - 2,
    viewportHeight,
  };
}

/** Scroll the scroll-mode scroller to a 0..1 progress ratio. */
export function scrollToProgress(scroller, ratio) {
  if (!scroller) return;
  const info = measureScroll({ scroller });
  const top = clamp01(ratio) * info.maxScroll;
  try {
    scroller.scrollTo({ top, behavior: 'auto' });
  } catch {
    scroller.scrollTop = top;
  }
}

/** Scroll the scroll-mode scroller to the very bottom. */
export function scrollToBottom(scroller) {
  scrollToProgress(scroller, 1);
}

/** Scroll the scroll-mode scroller to the very top. */
export function scrollToTop(scroller) {
  scrollToProgress(scroller, 0);
}

/** Clamp a page index into `0..pageCount-1` (0 for empty). */
export function clampPage(page, pageCount) {
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return 0;
  return Math.max(0, Math.min(count - 1, Math.floor(finite(page, 0))));
}

/** Next page index or `null` at the end. */
export function nextPage({ page, pageCount } = {}) {
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return null;
  const current = clampPage(page, count);
  return current + 1 < count ? current + 1 : null;
}

/** Previous page index or `null` at the start. */
export function prevPage({ page, pageCount } = {}) {
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return null;
  const current = clampPage(page, count);
  return current > 0 ? current - 1 : null;
}

/** Scrubber value for the current mode. */
export function scrubberState({ mode, page, pageCount, scrollProgress = 0 } = {}) {
  if (mode === 'scroll') {
    return { max: 1000, value: Math.round(clamp01(scrollProgress) * 1000) };
  }
  return { max: Math.max(0, Math.floor(finite(pageCount, 1)) - 1), value: clampPage(page, pageCount) };
}

/** Convert a scrubber value into a page (paged) or progress ratio (scroll). */
export function scrubberTarget({ mode, value, pageCount = 0 } = {}) {
  if (mode === 'scroll') return clamp01(finite(value, 0) / 1000);
  return clampPage(Math.round(finite(value, 0)), pageCount);
}
