// Shared DOM lifecycle helpers for the fixed-page (`manga.js`) and reflowable
// (`novel.js`) readers: throttled paged wheel turns and ResizeObserver +
// window.resize binding with rAF coalescing.

export const WHEEL_MIN_DELTA = 8;
export const WHEEL_THROTTLE_MS = 140;

/**
 * Create a throttled paged-mode `wheel` handler.
 * `canHandle(event)` returns false when wheel turns should pass through
 * (e.g. non-paged mode, zoomed, destroyed). `atBoundary(delta)` returns true
 * when scrolling past the first/last page so outer containers/edge-pull can
 * respond.
 */
export function createPagedWheelHandler({
  canHandle,
  atBoundary,
  onNext,
  onPrev,
  minDelta = WHEEL_MIN_DELTA,
  throttleMs = WHEEL_THROTTLE_MS,
} = {}) {
  let lastWheelAt = 0;
  return function onWheel(event) {
    if (event.defaultPrevented || event.ctrlKey || event.metaKey) return;
    if (typeof canHandle === 'function' && !canHandle(event)) return;
    const delta = Math.abs(event.deltaY) >= Math.abs(event.deltaX) ? event.deltaY : event.deltaX;
    if (Math.abs(delta) < minDelta) return;
    if (typeof atBoundary === 'function' && atBoundary(delta)) return;
    event.preventDefault();
    const now = Date.now();
    if (now - lastWheelAt < throttleMs) return;
    lastWheelAt = now;
    if (delta > 0) {
      if (typeof onNext === 'function') void onNext();
    } else if (typeof onPrev === 'function') {
      void onPrev();
    }
  };
}

/**
 * Bind both `ResizeObserver` (when supported and `target` is provided) and
 * `window.resize`, coalescing callbacks into a single `requestAnimationFrame`.
 * If `shouldRun()` is provided and returns false, the resize is skipped before
 * scheduling a frame. Returns a disposer function.
 */
export function bindResizeObserver(target, onFrame, { shouldRun } = {}) {
  let raf = 0;
  let observer = null;
  let disposed = false;

  const schedule = () => {
    if (disposed) return;
    if (typeof shouldRun === 'function' && !shouldRun()) return;
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      if (disposed) return;
      if (typeof onFrame === 'function') onFrame();
    });
  };

  if (typeof ResizeObserver === 'function' && target) {
    observer = new ResizeObserver(schedule);
    observer.observe(target);
  }
  window.addEventListener('resize', schedule);

  return () => {
    if (disposed) return;
    disposed = true;
    if (raf) {
      cancelAnimationFrame(raf);
      raf = 0;
    }
    if (observer) {
      try {
        observer.disconnect();
      } catch {
        /* ignore */
      }
      observer = null;
    }
    window.removeEventListener('resize', schedule);
  };
}
