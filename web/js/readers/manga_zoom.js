// Vundabar Fixed-Page Reader — zoom / pan controller for the OffscreenCanvas
// stage (single & dual-page modes).
//
// Keeps zoom (1x / 1.5x / 2x / 3x, clamped via `vundabar-wasm`'s
// `readerClampZoom`) and pan offsets, handles Ctrl/Cmd-wheel + plain-wheel zoom
// when zoomed, and pointer-drag panning while zoomed. At zoom 1 it never
// consumes wheel/pointer events, so the shared edge-pull surface and native
// text interactions behave normally.

import * as wasm from '../core/wasm.js';

export const ZOOM_STEPS = Object.freeze([1, 1.5, 2, 3]);
const PAGE_GAP = 8;

export function clampZoom(value) {
  try {
    const fn = wasm.readerClampZoom;
    if (typeof fn === 'function') {
      const out = fn(value, 1, 3);
      if (Number.isFinite(out)) return out;
    }
  } catch {
    /* fall through */
  }
  const n = Number(value);
  return Math.max(1, Math.min(3, Number.isFinite(n) ? n : 1));
}

/**
 * @param {{
 *   getViewport: () => {width: number, height: number},
 *   getMode: () => 'single'|'dual'|'webtoon',
 *   onRedraw: () => void,
 *   onZoomChange?: () => void,
 * }} options
 */
export function createMangaZoom({ getViewport, getMode, onRedraw, onZoomChange } = {}) {
  let zoom = 1;
  let panX = 0;
  let panY = 0;
  let wrapper = null;
  let panDrag = null;
  let destroyed = false;

  function mode() {
    try {
      return getMode ? getMode() : 'single';
    } catch {
      return 'single';
    }
  }

  function viewport() {
    try {
      const rect = getViewport ? getViewport() : null;
      if (rect && rect.width > 0 && rect.height > 0) return rect;
    } catch {
      /* ignore */
    }
    return { width: 640, height: 480 };
  }

  function redraw() {
    if (destroyed) return;
    if (typeof onRedraw === 'function') onRedraw();
  }

  function clampPan() {
    let maxX = 0;
    let maxY = 0;
    if (zoom > 1) {
      const { width, height } = viewport();
      if (mode() === 'dual') {
        const slotWidth = Math.max(1, (width - PAGE_GAP) / 2);
        maxX = (slotWidth * (zoom - 1)) / 2;
      } else if (mode() === 'single') {
        maxX = (width * (zoom - 1)) / 2;
      } else {
        maxX = 0;
      }
      maxY = (height * (zoom - 1)) / 2;
    }
    panX = Math.max(-maxX, Math.min(maxX, panX));
    panY = Math.max(-maxY, Math.min(maxY, panY));
  }

  function applyZoom(nextValue) {
    if (destroyed || mode() === 'webtoon') return;
    const clamped = clampZoom(nextValue);
    if (clamped === zoom) return;
    zoom = clamped;
    if (zoom <= 1) {
      panX = 0;
      panY = 0;
    }
    clampPan();
    if (typeof onZoomChange === 'function') {
      try {
        onZoomChange({ zoom, zoomed: zoom > 1 });
      } catch {
        /* ignore */
      }
    }
    redraw();
  }

  function zoomIn() {
    if (mode() === 'webtoon') return;
    const nextValue = ZOOM_STEPS.find((step) => step > zoom + 0.01) ?? ZOOM_STEPS[ZOOM_STEPS.length - 1];
    applyZoom(nextValue);
  }

  function zoomOut() {
    if (mode() === 'webtoon') return;
    const nextValue = [...ZOOM_STEPS].reverse().find((step) => step < zoom - 0.01) ?? 1;
    applyZoom(nextValue);
  }

  function reset() {
    zoom = 1;
    panX = 0;
    panY = 0;
    if (typeof onZoomChange === 'function') {
      try {
        onZoomChange({ zoom, zoomed: false });
      } catch {
        /* ignore */
      }
    }
  }

  // --- wheel ------------------------------------------------------------------------
  function onWheel(event) {
    if (destroyed || mode() === 'webtoon') return;
    const accel = event.ctrlKey || event.metaKey;
    if (accel) {
      event.preventDefault();
      if (event.deltaY < 0) zoomIn();
      else zoomOut();
      return;
    }
    if (zoom > 1) {
      event.preventDefault();
      if (event.deltaY < 0) zoomIn();
      else zoomOut();
    }
    // zoom === 1 and no modifier: leave the wheel to the shared edge-pull surface.
  }

  // --- pan (pointer drag while zoomed) ---------------------------------------------------
  function onPanDown(event) {
    if (destroyed || mode() === 'webtoon' || zoom <= 1) return;
    if (event.pointerType === 'mouse' && event.button !== 0) return;
    if (event.target && typeof event.target.closest === 'function' && event.target.closest('button, a, input, select, textarea')) return;
    panDrag = { id: event.pointerId, x: event.clientX, y: event.clientY, panX, panY };
    try {
      if (wrapper) wrapper.setPointerCapture(event.pointerId);
    } catch {
      /* ignore */
    }
    event.preventDefault();
  }

  function onPanMove(event) {
    if (!panDrag || event.pointerId !== panDrag.id) return;
    panX = panDrag.panX + (event.clientX - panDrag.x);
    panY = panDrag.panY + (event.clientY - panDrag.y);
    clampPan();
    redraw();
    event.preventDefault();
  }

  function onPanUp(event) {
    if (!panDrag || event.pointerId !== panDrag.id) return;
    panDrag = null;
    try {
      if (wrapper) wrapper.releasePointerCapture(event.pointerId);
    } catch {
      /* ignore */
    }
  }

  function bind(element) {
    if (!element || wrapper === element) return;
    if (wrapper) unbind();
    wrapper = element;
    wrapper.addEventListener('wheel', onWheel, { passive: false });
    wrapper.addEventListener('pointerdown', onPanDown);
    wrapper.addEventListener('pointermove', onPanMove);
    wrapper.addEventListener('pointerup', onPanUp);
    wrapper.addEventListener('pointercancel', onPanUp);
  }

  function unbind() {
    if (!wrapper) return;
    wrapper.removeEventListener('wheel', onWheel);
    wrapper.removeEventListener('pointerdown', onPanDown);
    wrapper.removeEventListener('pointermove', onPanMove);
    wrapper.removeEventListener('pointerup', onPanUp);
    wrapper.removeEventListener('pointercancel', onPanUp);
    wrapper = null;
  }

  function destroy() {
    if (destroyed) return;
    destroyed = true;
    unbind();
    panDrag = null;
  }

  return {
    get zoom() {
      return zoom;
    },
    get panX() {
      return panX;
    },
    get panY() {
      return panY;
    },
    zoomIn,
    zoomOut,
    applyZoom,
    clampPan,
    reset,
    isZoomed: () => zoom > 1,
    bind,
    unbind,
    destroy,
  };
}

export default createMangaZoom;
